//! The TCP command server: a dedicated thread runs a Tokio runtime that accepts
//! connections and fans out broadcasts.
//!
//! The pure handshake/dispatch logic lives in [`session`]; the per-connection
//! IO in [`connection`].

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
pub mod registry;
pub(crate) mod request_v6;
pub mod route;
pub mod scanner;
pub mod session;
pub mod session_v6;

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
    shutdown: Arc<Notify>,
    thread: JoinHandle<()>,
}

impl NetHandle {
    /// Signals the server thread to stop and wait for it to finish.
    pub fn stop(self) {
        self.shutdown.notify_waiters();
        if self.thread.join().is_err() {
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
    let shutdown = Arc::new(Notify::new());
    let shutdown_for_thread = shutdown.clone();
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
    shutdown: Arc<Notify>,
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
            _ = shutdown.notified() => tracing::info!("networking shutdown requested"),
        }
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

/// Starts the artist picture fetcher (#116) on a thread of its own.
///
/// A plain thread rather than a blocking task: it idles for the whole session,
/// and a Tokio runtime waits for its blocking tasks when it is dropped. It holds
/// neither the core nor the cover store, only the fetch queue, and ends when
/// networking stops, which retires it, cancels a web request in progress so a
/// stalled host cannot hold up MusicBee's close, and joins the thread.
fn spawn_artist_images(core: &Arc<Core>) -> Option<std::thread::JoinHandle<()>> {
    #[cfg(windows)]
    {
        let musicbee = core.providers.clone();
        let backdrops = crate::cover::backdrops::Backdrops::beside(std::path::Path::new(
            &core.config.storage_path,
        ));
        let queue = core.cover_store.artists().queue();
        let store = Arc::downgrade(&core.cover_store);
        let tag_cache = Arc::downgrade(&core.metadata_cache);
        let weak = Arc::downgrade(core);
        let generation = queue.begin_worker();
        let client: Box<dyn mbrc_release::HttpClient + Send> =
            match crate::updates::http_client(&core.config) {
                Ok(client) => {
                    let canceller = client.canceller();
                    queue.on_retire(Box::new(move || canceller.cancel()));
                    Box::new(client)
                }
                Err(e) => {
                    tracing::warn!(error = %e, "artist pictures: web lookups unavailable");
                    Box::new(crate::cover::artist_fetch::Unavailable(e.to_string()))
                }
            };
        let spawned = std::thread::Builder::new()
            .name("mbrc-artist-images".into())
            .spawn(move || {
                let mut fetcher = crate::cover::artist_fetch::Fetcher::new(
                    client.as_ref(),
                    crate::cover::artist_fetch::Pace::polite(),
                );
                let tag_ids = crate::cover::artist_ids::TagIds::new(tag_cache);
                crate::cover::artist_fetch::run(
                    &queue,
                    &store,
                    &crate::cover::artist_fetch::Library {
                        musicbee: musicbee.as_ref(),
                        backdrops: &backdrops,
                        tagged_id: &|name| tag_ids.get(name),
                    },
                    &mut fetcher,
                    generation,
                    &|artist, hash| {
                        if let Some(core) = weak.upgrade() {
                            broadcast_artist_image(&core, artist, hash);
                        }
                    },
                );
            });
        spawned
            .inspect_err(|e| tracing::warn!(error = %e, "artist pictures: fetcher not started"))
            .ok()
    }
    #[cfg(not(windows))]
    {
        let _ = core;
        None
    }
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
            core.v6_broadcaster.broadcast(&[mbrc_wire::v6::event(
                crate::power::CHANGED_EVENT,
                status.to_json(),
            )]);
            core.providers
                .emit_event(crate::ffi::types::HostEventType::AutoShutdownChanged, &[]);
        }
    })
}

/// The V6 event telling clients every artist picture is gone: drop the
/// `image_hash` values held and ask `library_artist_images` again.
pub const ARTIST_IMAGES_CLEARED: &str = "library_artist_images_cleared";

/// Clears the artist pictures on a thread of its own, since it waits on a
/// picture being stored and deletes a file per picture; then tells V6 clients
/// and the settings panel.
pub fn clear_artist_images(core: &Arc<Core>) -> crate::ffi::types::MbrcResult {
    let clearing = core.clone();
    if core
        .workers
        .spawn("artist-clear", move || clear_artist_images_now(&clearing))
    {
        crate::ffi::types::MbrcResult::Ok
    } else {
        crate::ffi::types::MbrcResult::RuntimeError
    }
}

fn clear_artist_images_now(core: &Core) {
    let Some(dropped) = core.cover_store.clear_artist_images() else {
        tracing::warn!("artist pictures not cleared: mbrc.redb could not be written");
        return;
    };
    tracing::info!(dropped, "artist pictures cleared");
    core.v6_broadcaster.broadcast(&[mbrc_wire::v6::event(
        ARTIST_IMAGES_CLEARED,
        serde_json::json!({}),
    )]);
    core.providers
        .emit_event(crate::ffi::types::HostEventType::CacheStatusChanged, &[]);
}

/// Tells V6 clients a queued artist picture has landed.
#[cfg(windows)]
fn broadcast_artist_image(core: &Core, artist: &str, hash: &str) {
    core.v6_broadcaster.broadcast(&[mbrc_wire::v6::event(
        "library_artist_image_updated",
        artist_image_event(core.cover_store.artists(), artist, hash),
    )]);
}

/// `{artist, image_hash}`, with the picture's source and credit while it is
/// still the one stored.
#[cfg(any(windows, test))]
fn artist_image_event(
    images: &crate::cover::artists::ArtistImages,
    artist: &str,
    hash: &str,
) -> serde_json::Value {
    let picture = images.picture(artist).filter(|p| p.image_hash == hash);
    commands_v6::to_json(&ArtistImageEvent {
        artist,
        image_hash: picture.is_none().then_some(hash),
        picture,
    })
}

/// The stored picture flattens in when it is still the one announced; else only its hash.
#[cfg(any(windows, test))]
#[derive(serde::Serialize)]
struct ArtistImageEvent<'a> {
    artist: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_hash: Option<&'a str>,
    #[serde(flatten)]
    picture: Option<crate::cover::artists::Picture>,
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

/// Reconcile the library after a scan, then build the album cover cache. Shared
/// by init (background, on networking start) and a runtime `LibrarySwitched`.
///
/// What a reconcile pass refreshes. The `album_identifiers` scan (needed for
/// both the metadata fingerprint and the cover warm-up) always runs; the scope
/// selects which caches are then rebuilt.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RebuildScope {
    /// Metadata browse lists only (cheap: a few library scans, no cover work).
    Metadata,
    /// Cover cache only (expensive: per-album artwork fetch + resize).
    Covers,
    /// Both - the init reconcile and a library switch.
    Both,
}

impl RebuildScope {
    fn does_metadata(self) -> bool {
        matches!(self, Self::Metadata | Self::Both)
    }
    fn does_covers(self) -> bool {
        matches!(self, Self::Covers | Self::Both)
    }
    fn status_label(self) -> &'static str {
        match self {
            Self::Metadata => "MusicBee Remote: Refreshing library metadata.",
            Self::Covers | Self::Both => "MusicBee Remote: Caching album covers.",
        }
    }
}

/// Full reconcile (metadata + covers) for init and a library switch. Mirrors C#
/// `CoverService.InitializeCacheAsync` plus the metadata cache.
pub(crate) fn reconcile_library(core: &Core) {
    run_reconcile(core, RebuildScope::Both);
}

/// On-demand rebuild with an explicit scope (the settings panel's per-cache
/// buttons, via `HostCommandType`). The caller forces a re-fetch by clearing the
/// relevant cache first (e.g. `metadata_cache.invalidate()` for a metadata
/// rebuild); this then re-fingerprints/re-prewarms and/or re-warms/re-builds.
pub(crate) fn rebuild(core: &Core, scope: RebuildScope) {
    run_reconcile(core, scope);
}

/// One `album_identifiers` scan feeds the metadata fingerprint and the cover
/// warm-up; the scope then selects which caches are rebuilt. Single-flight so
/// init, a library switch, and a manual rebuild can't run concurrently against
/// the shared caches. Skipped when no storage path is set (test `Config`s).
fn run_reconcile(core: &Core, scope: RebuildScope) {
    use crate::cover::{cover_identifier, store::AlbumIdentity};

    if core.config.storage_path.is_empty() {
        return;
    }
    let Some(reconcile) = core.begin_reconcile() else {
        tracing::debug!("library reconcile already in progress; skipping");
        return;
    };

    // Best-effort: a failed status update never aborts the build.
    let set_status = |message: String| {
        if let Err(e) = core.providers.set_background_task_message(&message) {
            tracing::debug!(error = %e, "reconcile: status message failed");
        }
    };

    notify_reconcile(core, scope, true);
    set_status(scope.status_label().to_string());

    let started = std::time::Instant::now();
    match core.providers.album_identifiers() {
        Ok(identifiers) => {
            let identities: Vec<AlbumIdentity> = identifiers
                .iter()
                .map(|a| AlbumIdentity {
                    // Identity lives in one place: the core hashes artist+album.
                    key: cover_identifier(&a.artist, &a.album),
                    path: a.path.clone(),
                    modified: a.modified,
                })
                .collect();

            if scope.does_metadata() {
                reconcile_metadata(core, &identifiers);
            }

            // Covers are the expensive half nobody waits for on the way out.
            if core.is_stopping() {
                tracing::info!("core is stopping; skipping the cover cache build");
                return;
            }

            if scope.does_covers() {
                // A manual rebuild is what a user reaches for after adding art.
                if scope == RebuildScope::Covers {
                    core.cover_store.forget_missing_art();
                }
                build_cover_cache(core, &identities, started);
            }
        }
        Err(e) => tracing::warn!(error = %e, "reconcile: album enumeration failed"),
    }

    set_status(if scope.does_covers() {
        format!(
            "MusicBee Remote: Done. {} album covers are now cached.",
            core.cover_store.cached_count()
        )
    } else {
        "MusicBee Remote: Done. Library metadata refreshed.".to_string()
    });
    // Dropped before the finish notification, so a panel refreshing on that
    // event sees a cache that is no longer building.
    drop(reconcile);
    notify_reconcile(core, scope, false);
}

/// Re-fingerprints the library, rebuilds the browse lists if it moved, and
/// lists the library into the index and the change log.
///
/// The browse lists are also rebuilt when missing, which is the cold-start
/// case. The listing runs on every start: nothing reported what changed while
/// the plugin was not running.
fn reconcile_metadata(core: &Core, identifiers: &[crate::protocol::messages::AlbumIdentifier]) {
    let albums: Vec<(String, i64)> = identifiers
        .iter()
        .map(|a| {
            (
                crate::metadata_cache::album_key(&a.artist, &a.artist, &a.album),
                a.modified,
            )
        })
        .collect();
    let fingerprint =
        crate::metadata_cache::fingerprint(albums.iter().map(|(k, m)| (k.as_str(), *m)));
    let changed = core.metadata_cache.reconcile(&albums, fingerprint);
    let needs_rebuild = changed || !commands::library::browse_lists_cached(&core.metadata_cache);
    let head = core.metadata_cache.changes().head();

    let counts = needs_rebuild.then(|| {
        commands::library::prewarm_browse_lists(&core.metadata_cache, core.providers.as_ref())
    });
    let tracks =
        commands::library::build_track_index(&core.metadata_cache, core.providers.as_ref());
    core.tag_backfill.notify_one();
    if core.metadata_cache.changes().head() != head {
        crate::state::broadcast_library_changed(core);
    }

    tracing::info!(
        albums = identifiers.len(),
        fingerprint,
        library_changed = changed,
        rebuilt = needs_rebuild,
        counts = ?counts,
        tracks,
        rss_mib = crate::logging::rss_mib(),
        "library metadata reconciled"
    );
}

/// Warms the cover store against the current albums, then fetches what is missing.
///
/// `started` is the whole reconcile's clock, so the log can separate preparation
/// from the fetch that dominates a cold build.
fn build_cover_cache(
    core: &Core,
    identities: &[crate::cover::store::AlbumIdentity],
    started: std::time::Instant,
) {
    let album_count = identities.len();
    core.cover_store.warm_up(identities);
    tracing::info!(
        albums = album_count,
        prep_ms = started.elapsed().as_millis(),
        "cover cache: preparation complete"
    );

    let build_started = std::time::Instant::now();
    let stats = fetch_missing_covers(core);

    tracing::info!(
        albums = album_count,
        cached = core.cover_store.cached_count(),
        attempted = stats.attempted,
        stored = stats.stored,
        no_art = stats.no_art,
        failed = stats.failed,
        fetch_ms = stats.fetch_ms,
        read_ms = stats.read_ms,
        store_ms = stats.store_ms,
        slowest_ms = stats.slowest_ms,
        slowest_path = %stats.slowest_path,
        read_in_core = stats.read_in_core,
        fell_back = stats.fell_back,
        stopped = stats.stopped,
        build_ms = build_started.elapsed().as_millis(),
        total_ms = started.elapsed().as_millis(),
        "cover cache build complete"
    );
}

/// Where one album's artwork is, for a cover build to read itself (#232).
///
/// Falls back to fetching the bytes when MusicBee knows of no location or the
/// host is too old to answer the question.
fn locate_artwork(
    providers: &dyn crate::providers::Providers,
    path: &str,
) -> crate::cover::store::Lookup {
    use crate::cover::{source::Source, store::Lookup};
    providers
        .artwork_location(path)
        .ok()
        .and_then(|at| Source::locate(path, at.location, &at.url))
        .map_or_else(
            || Lookup::Done(fetch_artwork(providers, path)),
            Lookup::Read,
        )
}

/// One album's artwork for a cover build: what MusicBee holds, nothing, or a
/// failed fetch, which unlike "nothing" is asked again next build.
fn fetch_artwork(
    providers: &dyn crate::providers::Providers,
    path: &str,
) -> crate::cover::store::Artwork {
    use crate::cover::store::Artwork;
    match providers.artwork_raw(path) {
        Ok(raw) if raw.is_empty() => Artwork::Missing,
        Ok(raw) => Artwork::Found(raw),
        Err(error) => {
            tracing::debug!(path, %error, "cover build: artwork fetch failed");
            Artwork::Unavailable
        }
    }
}

/// One track's artwork outside a cover build: read in the core from where
/// MusicBee says it is, and asked of MusicBee only when that read fails.
pub(crate) fn track_artwork(
    providers: &dyn crate::providers::Providers,
    path: &str,
) -> crate::cover::store::Artwork {
    use crate::cover::store::{Artwork, Lookup};
    match locate_artwork(providers, path) {
        Lookup::Done(artwork) => artwork,
        Lookup::Read(source) => source
            .read()
            .map_or_else(|_| fetch_artwork(providers, path), Artwork::Found),
    }
}

/// Fetches the artwork the cover store is missing, logging progress to the session.
fn fetch_missing_covers(core: &Core) -> crate::cover::store::BuildStats {
    let stats = core.cover_store.build_located(
        |path| locate_artwork(core.providers.as_ref(), path),
        |path| fetch_artwork(core.providers.as_ref(), path),
        core.config.log_level.is_trace(),
        &|| core.is_stopping(),
        &|at| note_cover_progress(core, at),
    );
    core.session.note("running");
    stats
}

/// Tells V4 and V6 clients whether a cover build is running.
fn broadcast_cover_building(core: &Core, building: bool) {
    core.broadcaster.broadcast(&[notifications::frame(
        "librarycovercachebuildstatus",
        serde_json::json!(building),
    )]);
    core.v6_broadcaster.broadcast(&[mbrc_wire::v6::event(
        "cover_cache_changed",
        serde_json::json!({ "building": building }),
    )]);
}

/// Records where a cover build has got to, for the next start to report if
/// this session dies before it finishes.
fn note_cover_progress(core: &Core, at: &crate::cover::store::BuildProgress<'_>) {
    core.session.note(&format!(
        "building the cover cache: album {} of {}, {}",
        at.done, at.total, at.path
    ));
}

/// Tells the host UI, and network clients when covers are in scope, that a
/// reconcile has started or finished.
///
/// The settings panel's cache line always refreshes; the
/// `librarycovercachebuildstatus` broadcast is cover-specific, so a
/// metadata-only pass produces no client traffic.
fn notify_reconcile(core: &Core, scope: RebuildScope, building: bool) {
    core.providers
        .emit_event(crate::ffi::types::HostEventType::CacheStatusChanged, &[]);
    if scope.does_covers() {
        broadcast_cover_building(core, building);
    }
}

/// Incremental album-cover refresh, run from the Scanner's nudge path.
///
/// Unlike [`run_reconcile`] this does no metadata work and stays quiet: it
/// broadcasts `librarycovercachebuildstatus` only when the cover set actually
/// changed, so a nudge that touched no artwork produces no client traffic.
///
/// The caller must already hold the reconcile single-flight guard (the Scanner
/// does), so this cannot race an init, a library switch, or a manual rebuild.
pub(crate) fn refresh_covers_delta(core: &Arc<Core>, changed: &[String]) {
    use crate::cover::{cover_identifier, store::AlbumIdentity};

    let identities: Vec<AlbumIdentity> = match core.providers.album_identifiers() {
        Ok(identifiers) => identifiers
            .into_iter()
            .map(|a| AlbumIdentity {
                key: cover_identifier(&a.artist, &a.album),
                path: a.path,
                modified: a.modified,
            })
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "cover delta: album enumeration failed");
            return;
        }
    };

    let before = core.cover_store.cached_count();
    core.cover_store.warm_up(&identities);
    let kept = core.cover_store.cached_count();
    let dropped = before.saturating_sub(kept) + core.cover_store.forget_tracks(changed);

    let stats = fetch_missing_covers(core);

    let changed = cover_set_changed(dropped, stats.stored);
    tracing::debug!(
        albums = identities.len(),
        dropped,
        stored = stats.stored,
        cached = core.cover_store.cached_count(),
        changed,
        "cover delta complete"
    );
    if changed {
        // A single `false` frame means "cover cache updated, refetch the grid" -
        // the same signal the init/switch build sends on completion.
        broadcast_cover_building(core, false);
    }
}

/// Whether the cached cover set changed, so clients should refetch the grid.
///
/// Either half moves on its own: a pure deletion drops without storing, and a
/// new album with artwork stores without dropping.
fn cover_set_changed(dropped: usize, stored: usize) -> bool {
    dropped > 0 || stored > 0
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
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let core = core.clone();
                if !core.config.is_client_allowed(peer.ip()) {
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
mod cover_delta_tests {
    use super::*;
    use crate::config::Config;
    use crate::protocol::messages::AlbumIdentifier;
    use crate::providers::MockProviders;
    use tokio::sync::mpsc;

    /// Builds a `Core` on a fresh temp storage dir with a mock host that returns
    /// `albums` for the album scan and one canned JPEG for every artwork fetch.
    fn temp_core(
        name: &str,
        albums: Vec<AlbumIdentifier>,
    ) -> crate::test_dir::InTestDir<Arc<Core>> {
        let dir = crate::test_dir::TestDir::new(&format!("cover-delta-{name}"));
        let mock = MockProviders {
            track_paths: albums.iter().map(|a| a.path.clone()).collect(),
            album_identifiers: albums,
            artwork_raw: crate::cover::test_jpeg_bytes(300, 300),
            ..MockProviders::default()
        };
        let config = Config {
            storage_path: dir.to_string_lossy().into_owned(),
            ..Config::default()
        };
        dir.holding(Arc::new(Core::new(Arc::new(mock), config)))
    }

    fn album(artist: &str, name: &str, path: &str, modified: i64) -> AlbumIdentifier {
        AlbumIdentifier {
            artist: artist.into(),
            album: name.into(),
            path: path.into(),
            modified,
        }
    }

    /// The stamps are keyed the way the cached tags are keyed, so an album that
    /// moves can find its own rows. Keyed by the cover store's hash instead,
    /// nothing ever matched and the stamps dropped nothing at all.
    #[test]
    fn a_moved_album_drops_its_own_tags_and_leaves_the_rest() {
        use crate::metadata_cache::CachedTags;

        let mut core = temp_core(
            "stamps",
            vec![
                album("Artist", "One", "/one.mp3", 100),
                album("Artist", "Two", "/two.mp3", 200),
            ],
        );
        let tags = |path: &str, album: &str| CachedTags {
            src: path.into(),
            album_artist: "Artist".into(),
            artist: "Artist".into(),
            album: album.into(),
            ..Default::default()
        };

        let identifiers = core.providers.album_identifiers().unwrap();
        reconcile_metadata(&core, &identifiers);
        core.metadata_cache
            .put_track_tags(&[tags("/one.mp3", "One"), tags("/two.mp3", "Two")]);

        let mut moved = identifiers.clone();
        moved[0].modified = 999;
        let mock = MockProviders {
            track_paths: moved.iter().map(|a| a.path.clone()).collect(),
            album_identifiers: moved.clone(),
            ..MockProviders::default()
        };
        Arc::get_mut(&mut core).unwrap().providers = Arc::new(mock);
        reconcile_metadata(&core, &moved);

        assert!(
            core.metadata_cache.track_tags("/one.mp3").is_none(),
            "the album that moved loses its tags"
        );
        assert!(
            core.metadata_cache.track_tags("/two.mp3").is_some(),
            "the album that did not move keeps them"
        );
    }

    #[test]
    fn clearing_artist_pictures_tells_v6_clients_to_drop_their_hashes() {
        let core = temp_core("artist-clear", Vec::new());
        let hash = core
            .cover_store
            .artists()
            .store(
                "Gadiel",
                &crate::cover::test_jpeg_bytes(64, 64),
                "",
                crate::cover::artists::Source::MusicBee,
            )
            .unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        core.v6_broadcaster.register(1, tx);

        clear_artist_images_now(&core);

        assert!(core.cover_store.read_cover_bytes(&hash).is_none());
        let frame = rx.try_recv().expect("a clear is announced");
        assert!(frame.contains(ARTIST_IMAGES_CLEARED), "{frame}");
    }

    /// The nudge-path cover delta broadcasts `librarycovercachebuildstatus` only
    /// when the cached cover set actually changed: once for the initial build,
    /// then silence on a re-run that touched nothing (issue #91's requirement -
    /// no idle-nudge spam to connected clients).
    #[test]
    fn broadcasts_on_change_and_stays_silent_otherwise() {
        let core = temp_core("gate", vec![album("Artist", "Album", "/a.mp3", 0)]);
        let (tx, mut rx) = mpsc::unbounded_channel();
        core.broadcaster.register(1, tx);

        // First pass builds the album's cover -> grid changed -> one status frame.
        refresh_covers_delta(&core, &[]);
        let frame = rx.try_recv().expect("a built cover must broadcast");
        assert!(frame.contains("librarycovercachebuildstatus"), "{frame}");
        assert!(rx.try_recv().is_err(), "exactly one frame for one change");

        // Second pass: same unmodified album -> nothing dropped, nothing built.
        refresh_covers_delta(&core, &[]);
        assert!(
            rx.try_recv().is_err(),
            "an unchanged cover delta must not broadcast"
        );
    }

    /// MusicBee can change a track's artwork without its file's modified time,
    /// so a track the delta names is fetched again on its word alone.
    #[test]
    fn a_track_musicbee_says_changed_has_its_album_cover_fetched_again() {
        let core = temp_core("named", vec![album("Artist", "Album", "/a.mp3", 0)]);
        refresh_covers_delta(&core, &[]);
        let (tx, mut rx) = mpsc::unbounded_channel();
        core.broadcaster.register(1, tx);

        refresh_covers_delta(&core, &["/a.mp3".to_owned()]);

        let frame = rx.try_recv().expect("the named album is rebuilt");
        assert!(frame.contains("librarycovercachebuildstatus"), "{frame}");
        let key = crate::cover::cover_identifier("Artist", "Album");
        assert!(core.cover_store.hash_for(&key).is_some());
    }

    #[test]
    fn a_landed_picture_is_announced_with_its_source_and_credit() {
        let store = crate::cover::test_cover_store("artist-image-event");
        let images = store.artists();
        let credit = crate::cover::artists::Credit {
            author: "Ann".into(),
            page_url: "https://commons.wikimedia.org/wiki/File:E.jpg".into(),
            ..Default::default()
        };
        let hash = images
            .store(
                "Eluveitie",
                &crate::cover::test_jpeg_bytes(64, 64),
                "",
                crate::cover::artists::Source::Commons(credit.clone()),
            )
            .unwrap();

        let event = artist_image_event(images, "eluveitie feat. Anna Murphy", &hash);
        assert_eq!(event["artist"], "eluveitie feat. Anna Murphy");
        assert_eq!(event["image_hash"], hash.as_str());
        assert_eq!(event["image_source"], "wikidata");
        assert_eq!(event["image_credit"]["author"], "Ann");

        let stale = artist_image_event(images, "Eluveitie", "older-hash");
        assert_eq!(
            stale,
            serde_json::json!({ "artist": "Eluveitie", "image_hash": "older-hash" })
        );
    }
}

#[cfg(test)]
mod slow_host_tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::config::Config;
    use crate::providers::MockProviders;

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
