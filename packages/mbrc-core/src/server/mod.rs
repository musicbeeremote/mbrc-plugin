//! The TCP command server: a dedicated thread runs a Tokio runtime that accepts
//! connections and fans out broadcasts.
//!
//! The pure handshake/dispatch logic lives in [`session`]; the per-connection
//! IO in [`connection`].

mod artist_images;
pub mod blocked;
pub mod broadcaster;
pub mod clients;
pub mod commands;
pub mod commands_v6;
pub mod connection;
pub mod list_changes;
pub mod media;
pub mod monitor;
pub mod notifications;
pub mod notifications_v6;
pub(crate) mod path_guard;
pub mod permissions;
mod reconcile;
pub mod registry;
pub(crate) mod request_v6;
pub mod route;
pub mod scanner;
pub mod session;
pub mod session_v6;
pub(crate) mod shared_handlers;

pub use artist_images::clear_artist_images;
use artist_images::spawn_artist_images;
pub(crate) use reconcile::{
    RebuildScope, rebuild, reconcile_library, refresh_covers_delta, track_artwork,
};

/// Registration metadata a handshaked connection exposes to the IO layer.
///
/// Uniform across the legacy ([`session::Session`]) and V6
/// ([`session_v6::V6Session`]) state machines, so `connection.rs` drives registry
/// admission and broadcast subscription without forking on protocol. Each main
/// subscribes to its own protocol's broadcaster, so a V6 socket never receives a
/// V4-shaped frame.
#[derive(Debug, Clone)]
pub struct RegMeta {
    /// Client-provided grouping id (per-client caps + supersession). Always present
    /// for V6 (required); optional for legacy (iOS/old Android send none).
    pub client_id: Option<String>,
    /// The client's primary broadcast connection - see the struct docs.
    pub is_main: bool,
    /// Platform / client-type label, for logging only.
    pub platform: Option<String>,
    /// Negotiated protocol version, for logging only.
    pub protocol: u8,
}

use std::net::IpAddr;
use std::sync::Arc;
use std::thread::JoinHandle;

use tokio::net::TcpListener;
use tokio::sync::Notify;

use crate::state::Core;

/// How long after networking starts the session's one update check runs. Long
/// enough that the library reconcile and cover build have the machine to
/// themselves first; short enough that a user who opens the panel to look finds
/// the answer already there.
const STARTUP_UPDATE_CHECK_DELAY: std::time::Duration = std::time::Duration::from_secs(60);

/// How long the accept loop pauses after a failed `accept`, so a persistent
/// failure cannot become a busy loop.
const ACCEPT_ERROR_BACKOFF: std::time::Duration = std::time::Duration::from_millis(200);

/// How long networking shutdown waits for the mDNS advertisement to withdraw.
/// Long enough for the goodbye packets to leave, short enough that a wedged
/// daemon cannot hold up MusicBee closing.
const MDNS_SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// Handle to a running networking stack. Call [`NetHandle::stop`] to shut it
/// down and join the server thread.
pub struct NetHandle {
    shutdown: tokio::sync::oneshot::Sender<()>,
    thread: JoinHandle<()>,
}

impl NetHandle {
    pub(crate) fn request_stop(self) -> JoinHandle<()> {
        let _ = self.shutdown.send(());
        self.thread
    }

    /// Signals the server thread to stop and wait for it to finish.
    pub fn stop(self) {
        if self.request_stop().join().is_err() {
            tracing::warn!("networking thread panicked during shutdown");
        }
    }
}

/// Starts the TCP command server (and the UDP discovery responder) on a
/// dedicated thread with its own Tokio runtime.
///
/// Blocks only until the listener is bound, so a bind failure (e.g. the port is
/// in use) is reported synchronously to the caller.
///
/// # Errors
/// The listener could not bind, or the networking thread exited before it
/// reached the bind.
pub fn start(core: Arc<Core>) -> std::io::Result<NetHandle> {
    let (shutdown, shutdown_for_thread) = tokio::sync::oneshot::channel();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<std::io::Result<()>>();

    let thread = std::thread::Builder::new()
        .name("mbrc-net".into())
        .spawn(move || run_thread(core, shutdown_for_thread, ready_tx))?;

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(NetHandle { shutdown, thread }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err(std::io::Error::other(
                "networking thread exited before binding",
            ))
        }
    }
}

fn run_thread(
    core: Arc<Core>,
    stop: tokio::sync::oneshot::Receiver<()>,
    ready: std::sync::mpsc::Sender<std::io::Result<()>>,
) {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };

    let artist_images = runtime.block_on(async move {
        let bind_ip = resolve_bind_address(&core.config.bind_address);

        let listener = match TcpListener::bind((bind_ip, core.config.port)).await {
            Ok(listener) => {
                let _ = ready.send(Ok(()));
                listener
            }
            Err(e) => {
                let _ = ready.send(Err(e));
                return None;
            }
        };
        tracing::info!(
            %bind_ip,
            port = core.config.port,
            "command server listening"
        );

        let shutdown = Arc::new(Notify::new());
        let discovery = spawn_discovery(&core, bind_ip, &shutdown);
        let mdns = spawn_mdns(&core, bind_ip, &shutdown);
        let monitor = tokio::spawn(monitor::run(core.clone(), shutdown.clone()));
        let scanner = tokio::spawn(scanner::run(core.clone(), shutdown.clone()));
        let list_changes = tokio::spawn(list_changes::run(core.clone(), shutdown.clone()));
        let media = tokio::spawn(media::run(core.clone(), shutdown.clone()));
        seed_now_playing(&core);
        spawn_library_reconcile(&core);
        spawn_staging_sweep(&core);
        spawn_startup_update_check(&core);
        let artist_images = spawn_artist_images(&core);
        let auto_shutdown = spawn_auto_shutdown(&core);

        tokio::select! {
            _ = accept_loop(listener, core.clone()) => {}
            _ = stop => tracing::info!("networking shutdown requested"),
        }
        shutdown.notify_waiters();
        // First, so a MusicBee call in flight finishes while mDNS withdraws.
        core.cover_store.artists().queue().retire();
        if let Some(discovery) = discovery {
            discovery.abort();
        }
        withdraw_mdns(mdns).await;
        monitor.abort();
        scanner.abort();
        list_changes.abort();
        media.abort();
        auto_shutdown.abort();
        let handing_back = core.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let player = crate::power::HostPlayback(handing_back.providers.as_ref());
            handing_back.power.timer.hand_back(&player);
        })
        .await;
        artist_images
    });
    // The host unloads mbrc_core.dll once networking stops, so no thread of
    // ours may still be running in it.
    if let Some(worker) = artist_images
        && worker.join().is_err()
    {
        tracing::warn!("artist picture fetcher panicked");
    }
}

/// The address to bind, falling back to every interface on an unusable setting.
///
/// A plugin that silently never listens is the worst of the available failures,
/// so a malformed `bind_address` warns rather than refusing to start.
fn resolve_bind_address(bind_address: &str) -> IpAddr {
    match bind_address.parse() {
        Ok(ip) => ip,
        Err(_) => {
            tracing::warn!(
                bind_address,
                "invalid bind_address; falling back to 0.0.0.0"
            );
            IpAddr::from([0, 0, 0, 0])
        }
    }
}

/// Spawns the UDP multicast discovery responder, unless bound to loopback.
///
/// Advertising to the LAN makes no sense for a listener nothing off-box can
/// reach, and skipping it keeps the responder from binding INADDR_ANY and
/// raising the Windows Firewall prompt during tests.
fn spawn_discovery(
    core: &Arc<Core>,
    bind_ip: IpAddr,
    shutdown: &Arc<Notify>,
) -> Option<tokio::task::JoinHandle<()>> {
    if bind_ip.is_loopback() {
        tracing::debug!("discovery responder skipped (bound to loopback)");
        return None;
    }
    Some(tokio::spawn(crate::discovery::run(
        core.config.port,
        shutdown.clone(),
    )))
}

/// Spawns the mDNS advertisement (#160), additive to the discovery responder.
///
/// Skipped for a loopback listener on the same reasoning as
/// [`spawn_discovery`], and skipped outright when the user has turned it off.
fn spawn_mdns(
    core: &Arc<Core>,
    bind_ip: IpAddr,
    shutdown: &Arc<Notify>,
) -> Option<tokio::task::JoinHandle<()>> {
    if bind_ip.is_loopback() || !core.config.mdns_enabled {
        tracing::debug!(
            enabled = core.config.mdns_enabled,
            "mDNS advertisement skipped"
        );
        return None;
    }
    Some(tokio::spawn(crate::mdns::run(
        core.config.port,
        core.server.id.clone(),
        shutdown.clone(),
    )))
}

/// Seeds the now-playing cache once, off the async workers.
///
/// The first downloaded-lyrics fetch can block for seconds inside MusicBee, so
/// paying it here keeps the first client's `init` off that path.
fn seed_now_playing(core: &Arc<Core>) {
    let core = core.clone();
    tokio::task::spawn_blocking(move || core.now_playing.refresh_all());
}

/// Reconciles the library in the background: one scan, then the metadata cache,
/// then the album cover cache.
///
/// Off the async workers because the scan, the browse fetches and the artwork
/// fetches are all blocking MusicBee calls.
fn spawn_library_reconcile(core: &Arc<Core>) {
    let core = core.clone();
    tokio::task::spawn_blocking(move || reconcile_library(&core));
}

/// Sweeps the staging directory of an update that has already been applied.
///
/// The helper cannot remove it, since it runs from inside it, so it falls to the
/// next start - which this is. Not gated on the update preference: the residue
/// exists either way, and is a few megabytes per release if nobody clears it.
fn spawn_staging_sweep(core: &Arc<Core>) {
    let storage = core.config.storage_path.clone();
    tokio::task::spawn_blocking(move || crate::updates::sweep_applied_staging(&storage));
}

/// Spawns this session's one update check, when the user has asked for them.
///
/// Delayed by [`STARTUP_UPDATE_CHECK_DELAY`] so it does not compete with the
/// reconcile and cover build, which are what MusicBee was opened for. Skipped
/// entirely when the preference is off, so a staged update stays the panel's
/// headline rather than being overwritten with "checking is disabled".
fn spawn_startup_update_check(core: &Arc<Core>) {
    if !core.config.update_check_enabled {
        return;
    }
    let core = core.clone();
    tokio::spawn(async move {
        tokio::time::sleep(STARTUP_UPDATE_CHECK_DELAY).await;
        crate::updates::service::start_check(core, false);
    });
}

/// Fires the auto-shutdown timer (#108) and tells V6 clients each change.
fn spawn_auto_shutdown(core: &Arc<Core>) -> tokio::task::JoinHandle<()> {
    let core = core.clone();
    tokio::spawn(async move {
        loop {
            let timer = &core.power.timer;
            let set_or_cancelled = match timer.next_wake(std::time::Instant::now()) {
                Some(at) => tokio::select! {
                    () = timer.changed() => true,
                    () = tokio::time::sleep_until(tokio::time::Instant::from_std(at)) => false,
                },
                None => {
                    timer.changed().await;
                    true
                }
            };
            let ticking = core.clone();
            let tick = tokio::task::spawn_blocking(move || {
                let player = crate::power::HostPlayback(ticking.providers.as_ref());
                let tick = ticking.power.timer.tick(std::time::Instant::now(), &player);
                if let Some(action) = tick.fired {
                    tracing::info!(action = action.as_str(), "auto-shutdown fired");
                    if let Err(error) = crate::power::execute(action, ticking.providers.as_ref()) {
                        tracing::warn!(action = action.as_str(), %error, "auto-shutdown failed");
                    }
                }
                tick
            })
            .await
            .unwrap_or_default();
            if !set_or_cancelled && !tick.changed {
                continue;
            }
            let status = timer.status(std::time::Instant::now());
            core.v6_broadcaster.broadcast(&[
                crate::server::commands_v6::Event::AutoShutdownChanged.frame(status.to_json()),
            ]);
            core.providers
                .emit_event(crate::ffi::types::HostEventType::AutoShutdownChanged, &[]);
        }
    })
}

/// Waits for the mDNS advertisement to withdraw, rather than aborting it.
///
/// Its goodbye packets are what get this host out of every browser on the LAN,
/// and the point of sending them is that they arrive. Bounded by
/// [`MDNS_SHUTDOWN_GRACE`]: a task that will not finish must not be able to hold
/// up MusicBee's shutdown.
async fn withdraw_mdns(mdns: Option<tokio::task::JoinHandle<()>>) {
    let Some(mdns) = mdns else {
        return;
    };
    if tokio::time::timeout(MDNS_SHUTDOWN_GRACE, mdns)
        .await
        .is_err()
    {
        tracing::warn!("mDNS did not withdraw in time");
    }
}

/// RAII release of a reserved per-IP connection slot. Dropping it (normal end
/// OR a panic unwinding the connection task) returns the slot to the registry,
/// so a panicking connection can't slowly exhaust an IP's cap.
struct IpSlotGuard {
    core: Arc<Core>,
    ip: IpAddr,
}

impl Drop for IpSlotGuard {
    fn drop(&mut self) {
        self.core.registry.release_ip(self.ip);
    }
}

async fn accept_loop(listener: TcpListener, core: Arc<Core>) {
    let filter = crate::config::ClientFilter::for_listener(&core.config);
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let core = core.clone();
                if !filter.allows(peer.ip()) {
                    tracing::debug!(%peer, "rejecting client: address not allowed");
                    core.blocked.record(
                        peer.ip(),
                        peer.port(),
                        blocked::BlockReason::AddressNotAllowed,
                    );
                    tokio::spawn(reject_client(stream));
                    continue;
                }
                // Per-IP connection cap (loopback exempt). Reserve the slot here
                // so it pairs with the release after the connection ends.
                match core.registry.admit_ip(peer.ip()) {
                    registry::IpAdmit::Admitted => {}
                    registry::IpAdmit::Evicted(victim) => {
                        tracing::debug!(
                            %peer,
                            victim,
                            "per-IP cap reached; evicted an idle connection to admit this one"
                        );
                    }
                    // WARN: this is where the user's app stops working, and the
                    // default INFO level would have shown them nothing.
                    registry::IpAdmit::Rejected => {
                        tracing::warn!(
                            %peer,
                            "rejecting client: per-IP connection cap reached, nothing idle to evict"
                        );
                        core.blocked
                            .record(peer.ip(), peer.port(), blocked::BlockReason::PerIpCap);
                        tokio::spawn(reject_client(stream));
                        continue;
                    }
                }
                tokio::spawn(async move {
                    let _slot = IpSlotGuard {
                        core: core.clone(),
                        ip: peer.ip(),
                    };
                    if let Err(e) = connection::run(stream, peer, core.clone()).await {
                        tracing::debug!(%peer, error = %e, "connection ended with error");
                    }
                });
            }
            Err(e) => {
                tracing::warn!(error = %e, "accept failed");
                tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
            }
        }
    }
}

/// Sends the `notallowed` frame to a filtered-out client and closes, mirroring C#
/// `SocketServer.RejectConnection`.
///
/// The frame is what makes the app show "not allowed" rather than appearing to
/// drop the connection silently.
async fn reject_client(mut stream: tokio::net::TcpStream) {
    use tokio::io::AsyncWriteExt;
    let frame = mbrc_wire::frame_line(&notifications::frame("notallowed", serde_json::json!("")));
    let _ = stream.write_all(frame.as_bytes()).await;
    let _ = stream.shutdown().await;
}

#[cfg(test)]
mod slow_host_tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::config::Config;
    use crate::providers::MockProviders;

    #[test]
    fn stop_before_network_poll_is_retained() {
        let (shutdown, mut receiver) = tokio::sync::oneshot::channel();
        let thread = std::thread::spawn(|| {});
        NetHandle { shutdown, thread }.stop();
        assert_eq!(receiver.try_recv(), Ok(()));
    }

    fn v6_connection(port: u16, client_id: &str) -> (TcpStream, BufReader<TcpStream>) {
        let mut writer = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let reader = writer.try_clone().unwrap();
        reader
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut reader = BufReader::new(reader);
        let handshake = serde_json::json!({
            "id": 0, "kind": "request", "op": "handshake",
            "data": { "protocol_version": 6, "client_id": client_id,
                      "client_type": "cli", "no_broadcast": true }
        });
        writeln!(writer, "{handshake}").unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        (writer, reader)
    }

    /// A request waiting on a slow host call holds its connection, not a runtime
    /// worker. Once there are more such requests than workers, a ping on another
    /// connection used to wait for the host too.
    #[test]
    fn requests_stuck_on_the_host_do_not_stall_other_connections() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mock = MockProviders {
            output_devices_stall: Some(Duration::from_secs(3)),
            ..Default::default()
        };
        let core = Arc::new(Core::new(Arc::new(mock), Config::for_test(port)));
        let net = start(core).unwrap();

        let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
        let mut stuck = Vec::new();
        for i in 0..workers + 2 {
            let (mut w, r) = v6_connection(port, &format!("stuck-{i}"));
            writeln!(
                w,
                r#"{{"id":1,"kind":"request","op":"player_output","data":{{}}}}"#
            )
            .unwrap();
            stuck.push((w, r));
        }
        std::thread::sleep(Duration::from_millis(300));

        let started = Instant::now();
        let (mut w, mut r) = v6_connection(port, "free");
        writeln!(w, r#"{{"id":1,"kind":"request","op":"ping","data":{{}}}}"#).unwrap();
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        let waited = started.elapsed();

        assert!(line.contains(r#""id":1"#), "{line}");
        assert!(
            waited < Duration::from_millis(1500),
            "a ping waited {waited:?}"
        );
        net.stop();
    }
}
