//! Global core lifecycle: the initialized [`Core`] and its optional running
//! networking handle, behind one mutex.
//!
//! Unlike a `OnceLock`, this supports shutdown and re-initialization (MusicBee
//! can disable then re-enable the plugin): `initialize` sets it, `shutdown`
//! clears it, and a later `initialize` succeeds again.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::Notify;

use crate::config::Config;
use crate::cover::store::CoverStore;
use crate::ffi::types::{MbrcResult, NotificationType};
use crate::metadata_cache::MetadataCache;
use crate::notification_queue::NotificationQueue;
use crate::nowplaying::NowPlayingCache;
use crate::providers::prelude::*;
use crate::server::blocked::BlockedLog;
use crate::server::broadcaster::Broadcaster;
use crate::server::registry::ConnectionRegistry;
use crate::server::{self, NetHandle, notifications};
use crate::store::Db;

/// The initialized core: the provider boundary, config, the broadcast registry,
/// and the now-playing cache. Shared (via `Arc`) with the server thread and
/// notification handling.
pub struct Core {
    pub providers: Arc<dyn Providers>,
    pub config: Config,
    /// Fan-out to legacy V4/V5 broadcast subscribers (V4-shaped frames).
    pub broadcaster: Broadcaster,
    /// Fan-out to V6 broadcast subscribers (V6 event frames). Separate client set
    /// so V4-shaped frames never reach a V6 socket and vice-versa.
    pub v6_broadcaster: Broadcaster,
    /// Pairing codes and session tokens for the web remote.
    pub pairing: Arc<crate::web::auth::Pairing>,
    pub now_playing: NowPlayingCache,
    /// The on-disk album cover cache (resize/hash/store/serve). Rooted at
    /// `config.storage_path`; the background build is kicked when networking
    /// starts (see `server::run_thread`).
    pub cover_store: Arc<CoverStore>,
    /// The library metadata cache (browse/navigation responses). Reconciled +
    /// eager-prewarmed by the same background task that builds the cover cache.
    pub metadata_cache: Arc<MetadataCache>,
    /// Single-flight guard for `reconcile_library` so the init reconcile and a
    /// `LibrarySwitched` (or two rapid switches) can't run concurrently.
    reconciling: AtomicBool,
    /// Bounds concurrent connections (per IP + per client_id) and supersedes a
    /// stale main socket on reconnect.
    pub registry: Arc<ConnectionRegistry>,
    /// The tokens that settle which installation owns a duplicated V6
    /// `client_id`. Not authentication: see `server::clients`.
    pub clients: Arc<crate::server::clients::ClientIdentities>,
    /// Recent rejected connection attempts (address filter / caps), surfaced to
    /// the settings panel. In-memory ring buffer, not persisted.
    pub blocked: BlockedLog,
    /// Tells the next start whether this session ended cleanly, and where it was.
    pub session: crate::session::SessionMarker,
    /// Background threads started on the core's behalf, joined at [`shutdown`].
    pub workers: crate::workers::Workers,
    /// Party Mode's switch and refusal log, checked before every command.
    pub party_mode: Arc<crate::server::permissions::PartyMode>,
    /// The auto-shutdown timer and the devices allowed to power off (#108).
    pub power: Arc<crate::power::Power>,
    /// This installation's id and name for the V6 handshake.
    pub server: crate::server_identity::ServerIdentity,
    conn_counter: AtomicU64,
    /// Wakes the background library Scanner to run a delta sooner. A library
    /// change notification (`FileAddedToLibrary`) is a debounced nudge on this,
    /// not a full cache clear (see `server::scanner`).
    pub scanner_nudge: Arc<Notify>,
    /// Library changes MusicBee reported, waiting for the Scanner's next pass.
    pub library_events: crate::server::scanner::LibraryEvents,
    /// Asks the Scanner to fill the tag cache until nothing is missing.
    pub tag_backfill: Notify,
    /// Wakes the player poll at once, for a mode change MusicBee announced.
    pub poll_now: Notify,
    /// A now-playing list change waiting for its burst to settle.
    pub list_change: crate::server::list_changes::PendingListChange,
    /// The play state last broadcast. Kept apart from the cache, which the
    /// player poll also writes, so a change the poll saw first is still sent.
    pub play_state_sent: std::sync::Mutex<Option<crate::protocol::messages::PlayState>>,
    /// Set when the core is being torn down, and read by the long blocking work
    /// so it can stop between items.
    ///
    /// Without it, teardown waits for whatever is running: the cover build is a
    /// `spawn_blocking` task, and dropping a Tokio runtime waits for blocking
    /// tasks to finish. A first-run build of a large library is minutes of that,
    /// and MusicBee's own exit is what waits - closing MusicBee shortly after a
    /// fresh install would hang until every cover was cached.
    stopping: Arc<AtomicBool>,
}

impl Core {
    pub fn new(providers: Arc<dyn Providers>, config: Config) -> Self {
        let now_playing = NowPlayingCache::new(providers.clone());
        let db = Db::open(&config.storage_path);
        db.migrate_cover_state(&config.storage_path);
        let cover_store = Arc::new(CoverStore::new(db.clone(), config.storage_path.clone()));
        apply_artist_image_settings(cover_store.artists(), &config);
        let metadata_cache = Arc::new(MetadataCache::new(db.clone()));
        let registry = Arc::new(ConnectionRegistry::new(
            config.max_conns_per_client,
            config.max_conns_per_ip,
        ));
        let security = crate::store::security::SecurityDb::open(&config.storage_path, &db);
        let clients = Arc::new(crate::server::clients::ClientIdentities::new(
            security.clone(),
        ));
        // Reads back the browsers paired in an earlier run, so a phone is paired
        // once rather than once per launch.
        let pairing = crate::web::auth::Pairing::default();
        pairing.open(security.clone());
        let party_mode = Arc::new(crate::server::permissions::PartyMode::default());
        party_mode.open(security.clone());
        party_mode.set_enabled(config.party_mode_enabled);
        let power = Arc::new(crate::power::Power::default());
        power.grants.open(security);
        let session = crate::session::SessionMarker::open(&config.storage_path);
        let server = crate::server_identity::ServerIdentity::load(&config.storage_path);
        Self {
            providers,
            config,
            broadcaster: Broadcaster::default(),
            v6_broadcaster: Broadcaster::default(),
            pairing: Arc::new(pairing),
            now_playing,
            cover_store,
            metadata_cache,
            reconciling: AtomicBool::new(false),
            registry,
            clients,
            blocked: BlockedLog::default(),
            party_mode,
            power,
            server,
            session,
            workers: crate::workers::Workers::default(),
            conn_counter: AtomicU64::new(0),
            scanner_nudge: Arc::new(Notify::new()),
            library_events: Default::default(),
            tag_backfill: Notify::new(),
            poll_now: Notify::new(),
            list_change: Default::default(),
            play_state_sent: std::sync::Mutex::new(None),
            stopping: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Tells the long-running background work to stop at its next checkpoint.
    ///
    /// Set by both teardown paths, because the host uses both: `PluginHost` calls
    /// `mbrc_stop_networking` and only then `mbrc_shutdown`, so setting this in
    /// the latter alone means it is set after the wait it exists to prevent.
    pub fn begin_stopping(&self) {
        self.stopping.store(true, Ordering::Release);
    }

    /// Clears it again, because stopping networking is not always leaving.
    ///
    /// Saving a new port stops and restarts networking on the same core, and a
    /// flag left set there would silently disable the cover build for the rest
    /// of the session. Cleared as networking starts, which is also what kicks
    /// the reconcile that reads it.
    pub fn clear_stopping(&self) {
        self.stopping.store(false, Ordering::Release);
    }

    /// Whether teardown has started. Checked between items by work that would
    /// otherwise hold MusicBee's shutdown - see the `stopping` flag.
    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    /// A fresh per-connection id (used as the broadcast-registry key).
    pub fn next_conn_id(&self) -> u64 {
        self.conn_counter.fetch_add(1, Ordering::Relaxed)
    }

    /// Acquires the single-flight reconcile right, or `None` if one is already in
    /// progress.
    ///
    /// A guard rather than a pair of calls: the work it spans is long, and the
    /// cost of not releasing it is silent and permanent - no rebuild would run
    /// again for the session, a library switch would be ignored, and the panel
    /// would sit on "Rebuilding cache..." forever. Dropping is the one thing
    /// that happens on every path out, including a panic.
    pub fn begin_reconcile(&self) -> Option<ReconcileGuard<'_>> {
        if self.reconciling.swap(true, Ordering::AcqRel) {
            None
        } else {
            Some(ReconcileGuard(self))
        }
    }

    /// Whether a library reconcile / cache build is currently running. Surfaced
    /// to the settings panel's cache-status line.
    pub fn is_reconciling(&self) -> bool {
        self.reconciling.load(Ordering::Acquire)
    }
}

/// Holds the single-flight reconcile right for as long as it is alive; see
/// [`Core::begin_reconcile`].
pub struct ReconcileGuard<'a>(&'a Core);

impl Drop for ReconcileGuard<'_> {
    fn drop(&mut self) {
        self.0.reconciling.store(false, Ordering::Release);
    }
}

struct Runtime {
    core: Arc<Core>,
    net: Option<NetHandle>,
    notifications: NotificationQueue,
}

static LIFECYCLE: Mutex<Option<Arc<Core>>> = Mutex::new(None);
static STATE: Mutex<Option<Runtime>> = Mutex::new(None);

fn begin_transition() -> Option<MutexGuard<'static, Option<Arc<Core>>>> {
    LIFECYCLE
        .try_lock()
        .ok()
        .filter(|pending| pending.is_none())
}

fn lock() -> MutexGuard<'static, Option<Runtime>> {
    // A poisoned lock only means a prior panic; the state is still usable.
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Stores the initialized core. `AlreadyInitialized` if called again without an
/// intervening `shutdown`.
pub fn initialize(providers: Arc<dyn Providers>, config: Config) -> MbrcResult {
    let Some(_transition) = begin_transition() else {
        return MbrcResult::RuntimeError;
    };
    let mut guard = lock();
    if guard.is_some() {
        return MbrcResult::AlreadyInitialized;
    }
    let core = Arc::new(Core::new(providers, config));
    // Weak, so a notification still running after shutdown cannot keep the core open.
    let worker_core = Arc::downgrade(&core);
    let started = NotificationQueue::start(move |kind, path| {
        if let Some(core) = worker_core.upgrade()
            && !core.is_stopping()
        {
            dispatch_notification(&core, kind, path.as_deref());
        }
    });
    let notifications = match started {
        Ok(queue) => queue,
        Err(error) => {
            tracing::error!(%error, "could not start the notification worker");
            return MbrcResult::RuntimeError;
        }
    };
    crate::logging::resume_rotation();
    *guard = Some(Runtime {
        core,
        net: None,
        notifications,
    });
    MbrcResult::Ok
}

/// The artist picture switch, sources and disk budget, all applied live.
pub(crate) fn apply_artist_image_settings(
    artists: &crate::cover::artists::ArtistImages,
    config: &Config,
) {
    artists.set_sources(crate::cover::artists::Sources {
        musicbee: config.artist_images_musicbee,
        backdrops: config.artist_images_backdrops,
        web: config.artist_images_web,
    });
    artists.set_budget(config.artist_images_budget_mb.saturating_mul(1024 * 1024));
    artists.set_enabled(config.artist_images_enabled);
}

/// Hands the staged update to the elevated helper.
///
/// The version the host reports is the one the staged bundle has to beat: a
/// signature proves a bundle is ours, not that it is newer than what is running,
/// and every release is public. `None` when the core is not initialized.
pub fn apply_staged_update() -> Option<crate::ffi::types::UpdateLaunch> {
    let core = {
        let guard = lock();
        guard.as_ref()?.core.clone()
    };
    let storage = core.config.storage_path.clone();
    if storage.is_empty() {
        return None;
    }
    // Safe to substitute: both are stamped from the same `Directory.Build.props`.
    let current = core.providers.plugin_version().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "the host could not report its version; using the core's");
        crate::updates::CORE_VERSION.to_owned()
    });
    Some(crate::updates::elevate::launch(&storage, &current))
}

/// The initialized core, or `None` before init / after shutdown.
///
/// For background work that outlives the call that started it and needs the core
/// itself rather than just a yes/no - the capture watchdog restoring the log
/// level, for instance. Cloning the `Arc` out under the lock keeps the caller
/// from holding the global mutex while it works.
pub fn core_handle() -> Option<Arc<Core>> {
    lock().as_ref().map(|state| state.core.clone())
}

/// Whether a core is currently initialized.
///
/// For background work that outlives the call that started it: the C# callback
/// delegates are released at `mbrc_shutdown`, so a long-running job must not
/// reach back into the host after one. This narrows that window rather than
/// closing it - a shutdown between the check and the call is still possible -
/// but it takes a stalled download that finishes minutes after MusicBee exited
/// out of the picture entirely.
pub fn is_initialized() -> bool {
    lock().is_some()
}

/// The storage directory MusicBee handed the core at init, or `None` before
/// then. The one place that answer lives, so nothing has to be told it twice.
pub fn storage_path() -> Option<String> {
    lock()
        .as_ref()
        .map(|state| state.core.config.storage_path.clone())
}

/// Queues a MusicBee notification for [`dispatch_notification`] and returns.
///
/// MusicBee waits on its own thread until this returns, so the host queries a
/// notification triggers run on the queue's worker instead; see
/// [`crate::notification_queue`].
pub fn handle_notification(ntype: NotificationType, path: Option<String>) -> MbrcResult {
    let guard = lock();
    let Some(runtime) = guard.as_ref() else {
        return MbrcResult::NotInitialized;
    };
    if ntype == NotificationType::TrackChanged {
        runtime.core.now_playing.invalidate_track();
    }
    runtime.notifications.push(ntype, path);
    MbrcResult::Ok
}

/// Dispatches one notification against a specific `core`.
///
/// Split out of [`handle_notification`] so the cache maintenance and the V4/V6
/// fan-out are testable without the global runtime.
pub fn dispatch_notification(core: &Arc<Core>, ntype: NotificationType, path: Option<&str>) {
    match ntype {
        NotificationType::LibrarySwitched => {
            // Gate reads off + clear immediately so nothing stale is served in
            // the gap; the reconcile re-fingerprints, re-prewarms, re-validates.
            core.metadata_cache.known_servers().forget();
            core.metadata_cache.invalidate();
            core.metadata_cache.forget_library();
            core.metadata_cache.media().forget();
            broadcast_library_changed(core);
            let reconcile_core = core.clone();
            core.workers.spawn("reconcile", move || {
                server::reconcile_library(&reconcile_core);
            });
            return;
        }
        // Queued, not applied: the Scanner debounces these, so a big import or
        // a bulk edit collapses to one pass, which then broadcasts.
        NotificationType::FileAddedToLibrary | NotificationType::FileDeleted => {
            if ntype == NotificationType::FileDeleted {
                core.metadata_cache.known_servers().forget();
            }
            core.library_events.membership_changed(path);
            core.scanner_nudge.notify_one();
            return;
        }
        NotificationType::TagsChanged => {
            core.library_events.tags_changed(path);
            core.scanner_nudge.notify_one();
            return;
        }
        NotificationType::RatingChanged => {
            core.library_events.rating_changed(path);
            core.scanner_nudge.notify_one();
            return;
        }
        NotificationType::InboxChanged => {
            core.metadata_cache.known_servers().forget();
            core.metadata_cache
                .media()
                .request_relist(&[crate::media::MediaSource::Inbox]);
            return;
        }
        NotificationType::NowPlayingListChanged => {
            core.now_playing.bump_list_version();
            core.list_change.mark();
            return;
        }
        // The poll stays the one source of these events; this only brings it forward.
        NotificationType::ShuffleChanged
        | NotificationType::RepeatChanged
        | NotificationType::StopAfterCurrentChanged => core.poll_now.notify_one(),
        _ => {}
    }

    let (v4_frames, v6_frames) = notifications::on_notification(core, ntype);
    core.broadcaster.broadcast(&v4_frames);
    core.v6_broadcaster.broadcast(&v6_frames);
}

/// Tells V6 subscribers the server is going away, so a client can tell a
/// deliberate shutdown from a network drop and not reconnect into a closing
/// MusicBee.
///
/// Best-effort by nature: it is queued on each connection's writer just before
/// networking is torn down, so it goes out with whatever time the shutdown
/// sequence leaves. V4 has no frame for this and is left alone.
fn broadcast_server_shutdown(core: &Core) {
    core.v6_broadcaster.broadcast(&[
        crate::server::commands_v6::Event::ServerShutdown.frame(serde_json::json!({}))
    ]);
}

/// Fans out the V6 `library_changed` marker; the client re-queries what it needs.
///
/// Carries the change log's head when it has one, so a syncing client can tell
/// whether its copy is already current. V6-only: V4 has no equivalent
/// broadcast, where a library change is cache maintenance and nothing more.
pub(crate) fn broadcast_library_changed(core: &Core) {
    let data = match core.metadata_cache.changes().head() {
        Some(head) => serde_json::json!({ "head": head.token() }),
        None => serde_json::json!({}),
    };
    core.v6_broadcaster
        .broadcast(&[crate::server::commands_v6::Event::LibraryChanged.frame(data)]);
}

/// Tells the background work to wind down, without stopping anything yet.
///
/// For a host that knows it is about to tear down but has its own work to do
/// first - an uninstall closes a window and takes a menu entry out before it
/// disposes anything. Those are milliseconds, and this hands them to the cover
/// build as notice, so by the time the join comes it has usually already
/// stopped. Idempotent, and safe to call when nothing is running.
pub fn begin_stopping() -> MbrcResult {
    match lock().as_ref() {
        Some(runtime) => {
            runtime.core.begin_stopping();
            MbrcResult::Ok
        }
        None => MbrcResult::NotInitialized,
    }
}

/// How long [`shutdown`] waits for background work, which checks
/// [`Core::is_stopping`] and normally ends well within it.
const WORKERS_JOIN_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Stops networking (if running), waits for the core's background threads and
/// drops the core, allowing a later re-init.
///
/// The runtime is taken out first, so the teardown waits below never hold the
/// state lock a MusicBee notification needs to return.
pub fn shutdown() -> MbrcResult {
    let Ok(mut draining) = LIFECYCLE.try_lock() else {
        return MbrcResult::RuntimeError;
    };
    let runtime = lock().take();
    if let Some(runtime) = runtime {
        let core = draining.insert(runtime.core);
        core.begin_stopping();
        crate::logging::drain_rotation(&core.workers);
        core.workers
            .track("notifications", runtime.notifications.stop());
        if let Some(net) = runtime.net {
            broadcast_server_shutdown(core);
            core.workers.track("network", net.request_stop());
        }
    }
    let Some(core) = draining.as_ref() else {
        return MbrcResult::NotInitialized;
    };
    let still_running = core.workers.join(WORKERS_JOIN_WAIT);
    if !still_running.is_empty() {
        tracing::warn!(?still_running, "background work still running at shutdown");
        return MbrcResult::RuntimeError;
    }
    crate::diagnostics::capture::stop_watchdogs();
    core.session.close();
    *draining = None;
    MbrcResult::Ok
}

/// Starts the TCP server + discovery responder.
pub fn start_networking() -> MbrcResult {
    let Some(_transition) = begin_transition() else {
        return MbrcResult::RuntimeError;
    };
    let mut guard = lock();
    let Some(runtime) = guard.as_mut() else {
        return MbrcResult::NotInitialized;
    };
    if runtime.net.is_some() {
        return MbrcResult::AlreadyRunning;
    }
    // A previous stop (a port change, say) left this set; the work it gates is
    // started by the call below.
    runtime.core.clear_stopping();
    match server::start(runtime.core.clone()) {
        Ok(net) => {
            runtime.net = Some(net);
            MbrcResult::Ok
        }
        Err(e) => {
            tracing::error!(error = %e, "failed to start networking");
            MbrcResult::RuntimeError
        }
    }
}

/// Stops the TCP server + discovery responder (leaves the core initialized).
pub fn stop_networking() -> MbrcResult {
    let Some(_transition) = begin_transition() else {
        return MbrcResult::RuntimeError;
    };
    let mut guard = lock();
    let Some(runtime) = guard.as_mut() else {
        return MbrcResult::NotInitialized;
    };
    match runtime.net.take() {
        Some(net) => {
            // Before the join inside `stop`: this is the call the host makes
            // first, so it is the one that has to release the long blocking work.
            let core = runtime.core.clone();
            core.begin_stopping();
            drop(guard);
            broadcast_server_shutdown(&core);
            net.stop();
            MbrcResult::Ok
        }
        None => MbrcResult::NotRunning,
    }
}

/// A core over `providers`, storing under a fresh temp folder named `name`.
#[cfg(test)]
pub(crate) fn test_core(
    providers: Arc<dyn Providers>,
    name: &str,
) -> crate::test_dir::InTestDir<Arc<Core>> {
    let dir = crate::test_dir::TestDir::new(name);
    let config = Config {
        storage_path: dir.to_string_lossy().into_owned(),
        ..Config::for_test(0)
    };
    dir.holding(Arc::new(Core::new(providers, config)))
}

/// The broadcast frames waiting on `rx` that carry `event`.
#[cfg(test)]
pub(crate) fn drain_events(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    event: &str,
) -> Vec<String> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|frame| frame.contains(event))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::NullProviders;

    fn core_with_storage(name: &str) -> crate::test_dir::InTestDir<Arc<Core>> {
        let dir = crate::test_dir::TestDir::new(&format!("state-{name}"));
        let config = Config {
            storage_path: dir.to_string_lossy().into_owned(),
            ..Config::for_test(0)
        };
        let core = Arc::new(Core::new(Arc::new(NullProviders), config));
        core.metadata_cache.reconcile(&[], 1);
        dir.holding(core)
    }

    fn next_event(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> serde_json::Value {
        serde_json::from_str(rx.try_recv().expect("an event").trim()).unwrap()
    }

    /// MusicBee announces these; the poll that broadcasts them runs at once
    /// instead of up to a second later.
    #[test]
    fn a_mode_notification_wakes_the_player_poll() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        for ntype in [
            NotificationType::ShuffleChanged,
            NotificationType::RepeatChanged,
            NotificationType::StopAfterCurrentChanged,
        ] {
            let core = Arc::new(Core::new(Arc::new(NullProviders), Config::for_test(0)));
            dispatch_notification(&core, ntype, None);
            let woken = rt.block_on(async {
                let wait = std::time::Duration::from_millis(20);
                tokio::time::timeout(wait, core.poll_now.notified())
                    .await
                    .is_ok()
            });
            assert!(woken, "{ntype:?} did not wake the poll");
        }
    }

    fn frames(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> Vec<String> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    /// MusicBee reports a stream stopping twice, both times as stopped.
    #[test]
    fn a_repeated_play_state_is_broadcast_once() {
        let core = Arc::new(Core::new(Arc::new(NullProviders), Config::for_test(0)));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        core.broadcaster.register(1, tx);

        dispatch_notification(&core, NotificationType::PlayStateChanged, None);
        dispatch_notification(&core, NotificationType::PlayStateChanged, None);

        assert_eq!(frames(&mut rx).len(), 1);
    }

    /// The player poll writes the cache too, so a change it saw before the
    /// notification arrived must still reach clients.
    #[test]
    fn a_play_state_the_poll_saw_first_is_still_broadcast() {
        use crate::protocol::messages::{PlayState, PlayerState};
        let playing = PlayerState {
            play_state: PlayState::Playing,
            ..Default::default()
        };
        let providers = crate::providers::MockProviders {
            player_state: playing.clone(),
            ..Default::default()
        };
        let core = Arc::new(Core::new(Arc::new(providers), Config::for_test(0)));
        *core.play_state_sent.lock().unwrap() = Some(PlayState::Stopped);
        core.now_playing.set_player(playing);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        core.broadcaster.register(1, tx);

        dispatch_notification(&core, NotificationType::PlayStateChanged, None);

        assert_eq!(frames(&mut rx).len(), 1);
    }

    fn playing_tico() -> Arc<Core> {
        let providers = crate::providers::MockProviders {
            track_info: crate::protocol::messages::TrackInfo {
                artist: "Tico".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        Arc::new(Core::new(Arc::new(providers), Config::for_test(0)))
    }

    #[test]
    fn playing_a_track_fetches_no_artist_picture() {
        let core = playing_tico();
        core.cover_store.artists().set_enabled(true);

        dispatch_notification(&core, NotificationType::TrackChanged, None);

        assert_eq!(core.cover_store.artists().next_queued(), None);
    }

    #[test]
    fn library_changed_carries_the_change_log_head() {
        let core = core_with_storage("changed-head");
        core.metadata_cache
            .record_changes(Some(&["/a.mp3".to_string()]), &[]);
        let head = core.metadata_cache.changes().head().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        core.v6_broadcaster.register(1, tx);

        broadcast_library_changed(&core);
        let ev = next_event(&mut rx);
        assert_eq!(ev["event"], "library_changed");
        assert_eq!(ev["data"], serde_json::json!({ "head": head.token() }));
    }

    /// A switch to another library must not let a syncing client carry on from
    /// a cursor into the previous one.
    #[test]
    fn a_library_switch_forgets_the_change_log() {
        let core = core_with_storage("switch");
        core.metadata_cache
            .record_changes(Some(&["/a.mp3".to_string()]), &[]);
        let before = core.metadata_cache.changes().head().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        core.v6_broadcaster.register(1, tx);

        dispatch_notification(&core, NotificationType::LibrarySwitched, None);
        // The spawned reconcile may already have started the next epoch.
        let after = core.metadata_cache.changes().head();
        assert!(
            after.as_ref().is_none_or(|h| h.epoch != before.epoch),
            "{after:?}"
        );
        assert_eq!(next_event(&mut rx)["data"], serde_json::json!({}));
    }

    #[test]
    fn stopping_is_set_for_teardown_and_cleared_for_a_restart() {
        let core = Core::new(Arc::new(NullProviders), Config::default());
        assert!(!core.is_stopping());

        core.begin_stopping();
        assert!(core.is_stopping());
        core.begin_stopping(); // idempotent: the host may say so more than once
        assert!(core.is_stopping());

        // Saving a port restarts networking on the same core; a flag that
        // survived that would silently stop every later cover build.
        core.clear_stopping();
        assert!(!core.is_stopping());
    }
}
