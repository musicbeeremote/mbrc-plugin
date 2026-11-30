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
use crate::ffi::types::{HostCommandType, HostQueryType, MbrcResult, NotificationType};
use crate::metadata_cache::MetadataCache;
use crate::notification_queue::NotificationQueue;
use crate::nowplaying::NowPlayingCache;
use crate::providers::Providers;
use crate::server::blocked::BlockedLog;
use crate::server::broadcaster::Broadcaster;
use crate::server::registry::ConnectionRegistry;
use crate::server::{self, NetHandle, RebuildScope, notifications};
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

static STATE: Mutex<Option<Runtime>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Runtime>> {
    // A poisoned lock only means a prior panic; the state is still usable.
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Stores the initialized core. `AlreadyInitialized` if called again without an
/// intervening `shutdown`.
pub fn initialize(providers: Arc<dyn Providers>, config: Config) -> MbrcResult {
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
    *guard = Some(Runtime {
        core,
        net: None,
        notifications,
    });
    MbrcResult::Ok
}

/// Serializes the initialized core's current settings as MessagePack (named
/// maps, the on-disk settable fields; `storage_path` is skipped).
///
/// `None` if not initialized. The settings panel reads this to populate its
/// controls - Rust owns the read. MessagePack (not JSON) so the host needs no
/// JSON dependency; the on-disk `core_settings.json` stays human-readable JSON
/// separately.
pub fn read_settings_bytes() -> Option<Vec<u8>> {
    let guard = lock();
    let core = &guard.as_ref()?.core;
    let config = Config {
        party_mode_enabled: core.party_mode.is_enabled(),
        artist_images_enabled: core.cover_store.artists().is_enabled(),
        ..core.config.clone()
    };
    // Named maps so the C# contractless resolver reads by property name.
    rmp_serde::to_vec_named(&config).ok()
}

/// Switches Party Mode now and persists the choice for the next start.
///
/// Live, unlike the rest of the settings: clients are told their new
/// permissions the moment it changes, not after the host re-inits.
///
/// # Errors
/// The core is not initialized, or the setting could not be written.
pub fn set_party_mode(enabled: bool) -> Result<(), String> {
    let core = core_handle().ok_or("core not initialized")?;
    core.party_mode.set_enabled(enabled);
    write_settings_patch(&serde_json::json!({ "party_mode_enabled": enabled }))
}

/// Persists `patch` over the saved settings; the keys it names win, the rest keep their value.
///
/// # Errors
/// As [`write_settings_bytes`].
pub fn write_settings_patch(patch: &serde_json::Value) -> Result<(), String> {
    write_settings_bytes(&rmp_serde::to_vec_named(patch).map_err(|e| e.to_string())?)
}

/// Validates and persists new settings (MessagePack from the host) to
/// `core_settings.json` in the core's storage dir - Rust owns the write.
///
/// The file stays JSON on disk; only the transport is MessagePack. The host
/// re-inits to apply; artist picture downloads alone switch here, live. A **merge**:
/// the panel knows only a subset of [`Config`], so deserializing into a fresh
/// one would reset every field it omits and wipe the Rust-only settings.
///
/// # Errors
/// The payload failed to parse, failed validation, or could not be written.
pub fn write_settings_bytes(bytes: &[u8]) -> Result<(), String> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let storage = storage_path().ok_or("core not initialized")?;
    let patch: serde_json::Value =
        rmp_serde::from_slice(bytes).map_err(|e| format!("invalid settings msgpack: {e}"))?;
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut config = merge_settings(Config::load(&storage), &patch)?;
    config.validate()?;
    config.storage_path = storage.clone();
    let pretty = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    let path = std::path::Path::new(&storage).join("core_settings.json");
    crate::config::write_atomic(&path, pretty.as_bytes())
        .map_err(|e| format!("write settings: {e}"))?;
    if let Some(core) = core_handle() {
        apply_live_settings(&core, &config);
    }
    Ok(())
}

/// Applies the saved settings that take effect without a re-init.
fn apply_live_settings(core: &Core, config: &Config) {
    apply_artist_image_settings(core.cover_store.artists(), config);
}

/// The artist picture switch, sources and disk budget, all applied live.
fn apply_artist_image_settings(artists: &crate::cover::artists::ArtistImages, config: &Config) {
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

/// Applies the host's settings payload over `base`, field by field.
///
/// Going through `serde_json::Value` keeps this free of a hand-maintained list
/// of settable fields: whatever keys the payload carries win, everything else
/// keeps its on-disk value. Keys the core does not know are dropped (`base` is
/// re-serialized from a typed `Config`, so a stale key like the pre-`log_level`
/// `debug` bool is not resurrected). The payload must be a map.
fn merge_settings(base: Config, patch: &serde_json::Value) -> Result<Config, String> {
    let patch = patch
        .as_object()
        .ok_or("invalid settings payload: expected a map")?;
    let mut merged = serde_json::to_value(&base).map_err(|e| e.to_string())?;
    let object = merged
        .as_object_mut()
        .expect("Config serializes to a JSON object");
    for (key, value) in patch {
        object.insert(key.clone(), value.clone());
    }
    serde_json::from_value(merged).map_err(|e| format!("invalid settings payload: {e}"))
}

/// Cache health surfaced to the settings panel. Field names are the MessagePack
/// keys the host reads by (contractless resolver), so they must match the C#
/// `CoreCacheStatus` DTO.
#[derive(serde::Serialize)]
struct CacheStatus {
    /// Tracks in the cached browse list (0 if never cached).
    tracks_cached: u32,
    /// Albums with a cached, resized cover.
    covers_cached: u32,
    /// A reconcile / cache build is currently running.
    building: bool,
    /// The metadata (browse) cache is validated and serving from redb.
    metadata_ready: bool,
    /// Whether artist pictures are being downloaded (#116).
    artist_images_enabled: bool,
    /// Artists with a stored picture.
    artist_images: u32,
    /// The disk those pictures use, and may use, in bytes.
    artist_image_bytes: u64,
    artist_image_budget: u64,
    /// Artists looked up and found to have no picture, or no sure match.
    artist_images_not_found: u32,
    artist_images_ambiguous: u32,
    /// Artists whose last lookup failed, to be tried again later.
    artist_images_failed: u32,
    /// Artists waiting for the fetcher.
    artist_images_waiting: u32,
    /// The disk budget the settings accept, in MiB, for the panel's control.
    artist_images_budget_min_mb: u64,
    artist_images_budget_max_mb: u64,
}

/// Dispatches a host -> core query (request/response).
///
/// Returns the MessagePack result, or `None` when the core is not initialized
/// or the handler has no answer. The generic entry point for the C# host's
/// app-level reads; add a [`HostQueryType`] variant + arm here rather than a
/// new FFI export.
pub fn host_query(kind: HostQueryType, params: &[u8]) -> Option<Vec<u8>> {
    match kind {
        HostQueryType::CacheStatus => cache_status_bytes(),
        HostQueryType::RecentBlocked => recent_blocked_bytes(),
        HostQueryType::ListeningAddresses => listening_info_bytes(),
        HostQueryType::UpdateStatus => update_status_bytes(),
        // Answers without the core, so a panel opened before init still renders
        // a Diagnostics group instead of a blank one.
        HostQueryType::CaptureStatus => crate::diagnostics::capture::status_bytes(),
        HostQueryType::WebStatus => web_status_bytes(),
        HostQueryType::PartyModeStatus => party_mode_status_bytes(),
        HostQueryType::PowerStatus => power_status_bytes(),
        HostQueryType::RestartStatus => restart_status_bytes(),
        HostQueryType::SetupStatus => crate::setup::status_bytes(),
        HostQueryType::FirewallStatus => firewall_port(params)
            .and_then(crate::firewall::check)
            .and_then(|status| rmp_serde::to_vec_named(&status).ok()),
        HostQueryType::FixFirewall => firewall_port(params)
            .map(crate::firewall::fix)
            .and_then(|outcome| rmp_serde::to_vec_named(&outcome).ok()),
        HostQueryType::ConnectQr => connect_qr_bytes(),
    }
}

/// The port a firewall query names, when it is a valid one.
fn firewall_port(params: &[u8]) -> Option<u16> {
    let request: crate::ffi::dtos::FirewallRequest = rmp_serde::from_slice(params).ok()?;
    u16::try_from(request.port).ok().filter(|port| *port != 0)
}

/// Dispatches a host -> core command (fire-and-forget). The generic entry point
/// for the C# host's app-level actions; add a [`HostCommandType`] variant + arm.
pub fn host_command(kind: HostCommandType, params: &[u8]) -> MbrcResult {
    match kind {
        HostCommandType::RebuildMetadata => rebuild(RebuildScope::Metadata),
        HostCommandType::RebuildCovers => rebuild(RebuildScope::Covers),
        HostCommandType::ClearBlockedLog => clear_blocked(),
        // Forced: the panel's button is an instruction, not a schedule, so it
        // ignores both the enabled preference and the interval.
        HostCommandType::CheckForUpdate => {
            with_core(|core| crate::updates::service::start_check(core, true))
        }
        HostCommandType::DownloadUpdate => with_core(crate::updates::service::start_download),
        HostCommandType::SkipUpdate => {
            with_core(|core| crate::updates::service::skip_available(&core))
        }
        HostCommandType::StartCapture => match capture_request(params) {
            Ok(request) => with_core(|core| crate::diagnostics::capture::start(&core, request)),
            Err(error) => {
                tracing::warn!(error = %error, "ignoring a malformed capture request");
                MbrcResult::InvalidArgument
            }
        },
        HostCommandType::StopCapture => match capture_request(params) {
            Ok(request) => with_core(|core| crate::diagnostics::capture::stop(core, &request)),
            Err(error) => {
                tracing::warn!(error = %error, "ignoring a malformed capture request");
                MbrcResult::InvalidArgument
            }
        },
        HostCommandType::GenerateWebPairingCode => match code_role(params) {
            Some(role) => with_core(|core| {
                core.pairing.new_code_for(role);
                MbrcResult::Ok
            }),
            None => MbrcResult::InvalidArgument,
        },
        HostCommandType::SetPartyMode => switch_party_mode(params),
        HostCommandType::SetPartyRole => assign_party_role(params),
        HostCommandType::ClearPartyRefusals => with_core(|core| {
            core.party_mode.clear_refusals();
            MbrcResult::Ok
        }),
        HostCommandType::CompleteSetup => crate::setup::complete(params),
        HostCommandType::SetPowerAllowed => set_power_allowed(params),
        HostCommandType::ClearArtistImages => {
            with_core(|core| crate::server::clear_artist_images(&core))
        }
        HostCommandType::CancelAutoShutdown => with_core(|core| {
            core.power.timer.cancel(std::time::Instant::now());
            MbrcResult::Ok
        }),
        HostCommandType::RevokeWebPairings => with_core(|core| {
            core.pairing.revoke_all();
            core.party_mode.unassign_paired();
            core.power.revoke_paired();
            MbrcResult::Ok
        }),
        HostCommandType::RevokeWebPairing => {
            match rmp_serde::from_slice::<crate::ffi::dtos::PairedBrowserRef>(params) {
                Ok(named) => with_core(|core| {
                    let id = crate::web::auth::PairingId::named(named.id);
                    if core.pairing.revoke(&id) {
                        let paired = crate::server::permissions::Principal::Paired(id);
                        core.party_mode.unassign_role(&paired);
                        core.power.revoke(&paired);
                        MbrcResult::Ok
                    } else {
                        MbrcResult::InvalidArgument
                    }
                }),
                Err(error) => {
                    tracing::warn!(error = %error, "ignoring a malformed unpair request");
                    MbrcResult::InvalidArgument
                }
            }
        }
        HostCommandType::RenameWebPairing => {
            match rmp_serde::from_slice::<crate::ffi::dtos::PairedBrowserName>(params) {
                Ok(named) => with_core(|core| {
                    let id = crate::web::auth::PairingId::named(named.id);
                    if core.pairing.rename(&id, &named.label) {
                        MbrcResult::Ok
                    } else {
                        MbrcResult::InvalidArgument
                    }
                }),
                Err(error) => {
                    tracing::warn!(error = %error, "ignoring a malformed rename request");
                    MbrcResult::InvalidArgument
                }
            }
        }
        HostCommandType::CancelCapture => {
            with_core(|core| crate::diagnostics::capture::cancel(&core))
        }
    }
}

/// Decodes a capture command's params. An empty payload is a valid request with
/// nothing in it (`CancelCapture` sends one), so it is not an error.
fn capture_request(params: &[u8]) -> Result<crate::ffi::dtos::CaptureRequest, String> {
    if params.is_empty() {
        return Ok(crate::ffi::dtos::CaptureRequest::default());
    }
    rmp_serde::from_slice(params).map_err(|e| e.to_string())
}

/// Runs `action` against the initialized core, or report `NotInitialized`. The
/// lock is released before `action` runs: the update jobs it starts touch the
/// core from their own threads.
fn with_core(action: impl FnOnce(Arc<Core>) -> MbrcResult) -> MbrcResult {
    let core = {
        let guard = lock();
        match guard.as_ref() {
            Some(runtime) => runtime.core.clone(),
            None => return MbrcResult::NotInitialized,
        }
    };
    action(core)
}

/// Serializes the current cache status as MessagePack for the settings panel.
/// `None` if the core is not initialized.
fn cache_status_bytes() -> Option<Vec<u8>> {
    let core = {
        let guard = lock();
        guard.as_ref()?.core.clone()
    };
    let artists = core.cover_store.artists();
    let images = artists.summary();
    let saturate = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let status = CacheStatus {
        tracks_cached: crate::server::commands::library::cached_tracks_count(&core.metadata_cache)
            as u32,
        covers_cached: core.cover_store.cached_count() as u32,
        building: core.is_reconciling(),
        metadata_ready: core.metadata_cache.is_validated(),
        artist_images_enabled: artists.is_enabled(),
        artist_images: saturate(images.stored),
        artist_image_bytes: images.used_bytes,
        artist_image_budget: images.budget_bytes,
        artist_images_not_found: saturate(images.not_found),
        artist_images_ambiguous: saturate(images.ambiguous),
        artist_images_failed: saturate(images.errors),
        artist_images_waiting: saturate(images.waiting),
        artist_images_budget_min_mb: *crate::config::ARTIST_IMAGES_BUDGET_MB.start(),
        artist_images_budget_max_mb: *crate::config::ARTIST_IMAGES_BUDGET_MB.end(),
    };
    rmp_serde::to_vec_named(&status).ok()
}

/// Serializes the recent blocked-connection entries (newest first) as MessagePack
/// for the settings panel. `None` if the core is not initialized; an empty log
/// serializes to an empty array (not `None`).
fn recent_blocked_bytes() -> Option<Vec<u8>> {
    let core = {
        let guard = lock();
        guard.as_ref()?.core.clone()
    };
    rmp_serde::to_vec_named(&core.blocked.recent()).ok()
}

/// Serializes the addresses a client can reach the server on (candidate interface
/// IPv4s + the bound port) as MessagePack for the settings panel. `None` if the
/// core is not initialized; an interface-less host yields an empty address list.
/// The Web remote group's state for the settings panel.
/// The role a `GenerateWebPairingCode` asks for: Host for empty params.
fn code_role(params: &[u8]) -> Option<crate::server::permissions::Role> {
    if params.is_empty() {
        return Some(crate::server::permissions::Role::Host);
    }
    let choice = rmp_serde::from_slice::<crate::ffi::dtos::PartyRoleChoice>(params).ok()?;
    crate::server::permissions::Role::parse(&choice.role)
}

/// `SetPartyMode`: switches Party Mode at once and saves it for the next start.
fn switch_party_mode(params: &[u8]) -> MbrcResult {
    match rmp_serde::from_slice::<crate::ffi::dtos::PartyModeSwitch>(params) {
        Ok(switch) => match set_party_mode(switch.enabled) {
            Ok(()) => MbrcResult::Ok,
            Err(error) => {
                tracing::warn!(error = %error, "party mode switched but not saved");
                MbrcResult::RuntimeError
            }
        },
        Err(error) => {
            tracing::warn!(error = %error, "ignoring a malformed party mode switch");
            MbrcResult::InvalidArgument
        }
    }
}

/// `SetPartyRole`: decodes the assignment and applies it.
fn assign_party_role(params: &[u8]) -> MbrcResult {
    match rmp_serde::from_slice::<crate::ffi::dtos::PartyRoleAssignment>(params) {
        Ok(assignment) => with_core(|core| set_party_role(&core, &assignment)),
        Err(error) => {
            tracing::warn!(error = %error, "ignoring a malformed role assignment");
            MbrcResult::InvalidArgument
        }
    }
}

/// Gives the device a `SetPartyRole` names its role; Guest returns it to the default.
fn set_party_role(core: &Core, assignment: &crate::ffi::dtos::PartyRoleAssignment) -> MbrcResult {
    use crate::server::permissions::{Principal, Role};
    let (Some(principal), Some(role)) = (
        Principal::from_key(&assignment.key),
        Role::parse(&assignment.role),
    ) else {
        return MbrcResult::InvalidArgument;
    };
    if role == Role::Guest {
        core.party_mode.unassign_role(&principal);
    } else {
        core.party_mode.assign_role(&principal, role);
    }
    MbrcResult::Ok
}

/// A device whose identity is proven, as the settings windows list it.
struct ProvenDevice {
    principal: crate::server::permissions::Principal,
    kind: &'static str,
    label: String,
    /// Unix seconds.
    last_seen: i64,
    address: String,
}

/// The V6 apps verified by their token and the paired browsers. A browser is
/// known by its pairing, so its V6 identity is left out.
fn proven_devices(core: &Core) -> Vec<ProvenDevice> {
    use crate::server::permissions::Principal;
    core.pairing
        .paired()
        .into_iter()
        .map(|client| ProvenDevice {
            principal: Principal::Paired(client.id),
            kind: "paired",
            label: client.label,
            last_seen: client.last_seen,
            address: client.address,
        })
        .collect()
}

/// Compares the saved settings with the ones the running core started with.
fn restart_status_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    let saved = Config::load(&core.config.storage_path);
    let needed = core.config.needs_restart_for(&saved);
    rmp_serde::to_vec_named(&crate::ffi::dtos::RestartStatus { needed }).ok()
}

fn power_status_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    rmp_serde::to_vec_named(&power_status(&core)).ok()
}

fn power_status(core: &Core) -> crate::ffi::dtos::PowerPanelStatus {
    let mut devices: Vec<crate::ffi::dtos::PowerDevice> = proven_devices(core)
        .into_iter()
        .map(|d| crate::ffi::dtos::PowerDevice {
            key: d.principal.key().unwrap_or_default(),
            allowed: core.power.grants.allows(&d.principal),
            kind: d.kind.to_owned(),
            label: d.label,
            last_seen: d.last_seen,
            address: d.address,
        })
        .collect();
    devices.sort_by_key(|d| std::cmp::Reverse(d.last_seen));
    let status = core.power.timer.status(std::time::Instant::now());
    crate::ffi::dtos::PowerPanelStatus {
        devices,
        timer_active: status.action.is_some(),
        action: status
            .action
            .map(|a| a.as_str().to_owned())
            .unwrap_or_default(),
        remaining_ms: i64::try_from(status.remaining.as_millis()).unwrap_or(i64::MAX),
        final_countdown: status.final_countdown,
    }
}

/// Ticks or unticks a device; untick also cancels a timer it set.
fn set_power_allowed(params: &[u8]) -> MbrcResult {
    use crate::server::permissions::Principal;
    let Ok(permission) = rmp_serde::from_slice::<crate::ffi::dtos::PowerPermission>(params) else {
        tracing::warn!("ignoring a malformed power permission");
        return MbrcResult::InvalidArgument;
    };
    let Some(principal) = Principal::from_key(&permission.key) else {
        return MbrcResult::InvalidArgument;
    };
    with_core(|core| {
        if !permission.allowed {
            core.power.revoke(&principal);
            MbrcResult::Ok
        } else if core
            .power
            .grants
            .grant(&principal, crate::cover::store::now_unix_secs())
        {
            MbrcResult::Ok
        } else {
            MbrcResult::InvalidArgument
        }
    })
}

fn party_mode_status_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    rmp_serde::to_vec_named(&party_mode_status(&core)).ok()
}

/// Everything the panel's Party Mode group renders.
fn party_mode_status(core: &Core) -> crate::ffi::dtos::PartyModeStatus {
    use crate::ffi::dtos::{PartyDevice, PartyModeStatus, PartyRefusal};
    use crate::server::permissions::Principal;

    let gate = &core.party_mode;
    let device =
        |principal: Principal, kind: &str, label: String, seen: (i64, String)| PartyDevice {
            key: principal.key().unwrap_or_default(),
            kind: kind.to_owned(),
            label,
            last_seen: seen.0,
            address: seen.1,
            role: gate.role_of(&principal).as_str().to_owned(),
            weaker_trust: matches!(principal, Principal::LegacyDevice(_)),
        };
    let short = |id: &str| id.chars().take(8).collect::<String>();

    let mut devices: Vec<PartyDevice> = proven_devices(core)
        .into_iter()
        .map(|d| device(d.principal, d.kind, d.label, (d.last_seen, d.address)))
        .collect();
    devices.extend(gate.legacy_devices().into_iter().map(|(id, seen)| {
        let label = format!("Android {}", short(&id));
        let from = seen.from.map(|a| a.to_string()).unwrap_or_default();
        device(
            Principal::LegacyDevice(id),
            "android",
            label,
            (seen.at, from),
        )
    }));
    // Whoever is here now comes first, whatever kind of client it is.
    devices.sort_by_key(|d| std::cmp::Reverse(d.last_seen));

    let refusals = gate
        .recent_refusals()
        .into_iter()
        .map(|refusal| PartyRefusal {
            unix_ms: refusal.unix_ms,
            client: refusal.client,
            op: refusal.op,
            capability: refusal
                .capability
                .map(|c| c.as_str().to_owned())
                .unwrap_or_default(),
            message: refusal.message,
        })
        .collect();

    PartyModeStatus {
        enabled: gate.is_enabled(),
        pairing_code: core.pairing.current_code().unwrap_or_default(),
        pairing_code_expires_in: core.pairing.code_expires_in(),
        pairing_code_role: core
            .pairing
            .current_code_role()
            .map(|role| role.as_str().to_owned())
            .unwrap_or_default(),
        pairing_code_voided: core.pairing.code_voided(),
        devices,
        refusals,
    }
}

fn web_status_bytes() -> Option<Vec<u8>> {
    let guard = lock();
    let core = &guard.as_ref()?.core;
    let paired: Vec<crate::ffi::dtos::PairedBrowser> = core
        .pairing
        .paired()
        .into_iter()
        .map(|client| crate::ffi::dtos::PairedBrowser {
            id: client.id.into_string(),
            label: client.label,
            paired_at: client.paired_at,
            last_seen: client.last_seen,
        })
        .collect();
    let status = crate::ffi::dtos::WebStatus {
        enabled: core.config.web_enabled,
        auth_required: core.config.web_auth_required,
        pairing_code: core.pairing.current_code().unwrap_or_default(),
        pairing_code_expires_in: core.pairing.code_expires_in(),
        paired_count: paired.len() as i32,
        paired,
    };
    rmp_serde::to_vec_named(&status).ok()
}

fn listening_info_bytes() -> Option<Vec<u8>> {
    let port = {
        let guard = lock();
        guard.as_ref()?.core.config.port
    };
    let addresses = crate::discovery::usable_ipv4_ifaces()
        .into_iter()
        .map(|(ip, _mask)| ip.to_string())
        .collect();
    let info = crate::ffi::dtos::ListeningInfo { port, addresses };
    rmp_serde::to_vec_named(&info).ok()
}

/// Serializes the connect QR for the current addresses. `None` if the core is
/// not initialized.
fn connect_qr_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    let candidates = crate::discovery::usable_ipv4_ifaces()
        .into_iter()
        .map(|(ip, _mask)| ip);
    let qr = crate::connect_link::connect_qr(
        candidates,
        core.config.port,
        core.server.id.as_deref(),
        &core.server.name,
    );
    rmp_serde::to_vec_named(&qr).ok()
}

/// Serializes where the update flow stands as MessagePack for the settings panel.
/// `None` if the core is not initialized; every other state is a real answer,
/// including "nothing has been checked yet".
fn update_status_bytes() -> Option<Vec<u8>> {
    let core = {
        let guard = lock();
        guard.as_ref()?.core.clone()
    };
    crate::updates::service::status_bytes(&core)
}

/// Clears the in-memory blocked-connection log (the panel's "Clear" button).
fn clear_blocked() -> MbrcResult {
    let guard = lock();
    match guard.as_ref() {
        Some(runtime) => {
            runtime.core.blocked.clear();
            MbrcResult::Ok
        }
        None => MbrcResult::NotInitialized,
    }
}

/// Kicks a background rebuild of the requested cache (the settings panel's per-
/// cache buttons). A metadata rebuild first invalidates the metadata cache so the
/// reconcile re-fetches the browse lists (an unchanged fingerprint would
/// otherwise skip the re-fetch); a cover rebuild is incremental (re-fetches
/// missing/changed art). Spawns the work on a plain thread - it does blocking FFI
/// and is single-flight guarded, so a rebuild while one runs is a harmless no-op.
fn rebuild(scope: RebuildScope) -> MbrcResult {
    let core = {
        let guard = lock();
        match guard.as_ref() {
            Some(runtime) => runtime.core.clone(),
            None => return MbrcResult::NotInitialized,
        }
    };
    if scope == RebuildScope::Metadata {
        core.metadata_cache.invalidate();
    }
    let rebuild_core = core.clone();
    if core
        .workers
        .spawn("rebuild", move || server::rebuild(&rebuild_core, scope))
    {
        MbrcResult::Ok
    } else {
        MbrcResult::RuntimeError
    }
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
    let Some(runtime) = lock().take() else {
        return MbrcResult::NotInitialized;
    };
    runtime.core.begin_stopping();
    runtime.notifications.stop();
    if let Some(net) = runtime.net {
        broadcast_server_shutdown(&runtime.core);
        net.stop();
    }
    let still_running = runtime.core.workers.join(WORKERS_JOIN_WAIT);
    if !still_running.is_empty() {
        tracing::warn!(?still_running, "background work still running at shutdown");
    }
    crate::diagnostics::capture::stop_watchdogs();
    runtime.core.session.close();
    MbrcResult::Ok
}

/// Starts the TCP server + discovery responder.
pub fn start_networking() -> MbrcResult {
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
    let mut guard = lock();
    let Some(runtime) = guard.as_mut() else {
        return MbrcResult::NotInitialized;
    };
    match runtime.net.take() {
        Some(net) => {
            // Before the join inside `stop`: this is the call the host makes
            // first, so it is the one that has to release the long blocking work.
            runtime.core.begin_stopping();
            broadcast_server_shutdown(&runtime.core);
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
    fn saving_settings_switches_artist_pictures_without_a_reload() {
        let core = playing_tico();
        let images = core.cover_store.artists();
        let on = Config {
            artist_images_enabled: true,
            ..Config::for_test(0)
        };
        apply_live_settings(&core, &on);
        assert!(images.is_enabled());
        assert_eq!(
            images.next_queued(),
            None,
            "the playing artist is not asked for"
        );

        images.request("Someone");
        apply_live_settings(&core, &Config::for_test(0));
        assert!(!images.is_enabled());
        assert_eq!(
            images.next_queued(),
            None,
            "turning it off drops what waits"
        );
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
    fn settings_and_host_queries_round_trip_through_state() {
        let dir = crate::test_dir::TestDir::new("settings-state-test");

        let config = Config {
            port: 4321,
            storage_path: dir.to_string_lossy().into_owned(),
            ..Config::default()
        };

        let _ = shutdown(); // ensure a clean slate (this is the only STATE test)
        assert_eq!(initialize(Arc::new(NullProviders), config), MbrcResult::Ok);

        a_read_reflects_the_in_memory_config();
        a_valid_write_persists_as_json(&dir);
        an_invalid_port_is_refused();
        a_panel_payload_leaves_unknown_fields_alone(&dir);
        an_empty_blocked_log_queries_as_an_empty_array();
        listening_addresses_reports_the_port_the_core_is_bound_to();
        party_mode_switches_live_and_is_remembered(&dir);
        the_restart_status_compares_the_saved_settings_with_the_running_ones();
        the_party_mode_panel_round_trips_through_host_calls();
        the_power_list_round_trips_through_host_calls();

        shutdown_releases_the_core_after_queued_notifications();
    }

    /// A reload opens the same `mbrc.redb`, so nothing may still hold the old core.
    fn shutdown_releases_the_core_after_queued_notifications() {
        let core = Arc::downgrade(&lock().as_ref().expect("initialized").core);
        for kind in [
            NotificationType::TrackChanged,
            NotificationType::PlayStateChanged,
        ] {
            assert_eq!(handle_notification(kind, None), MbrcResult::Ok);
        }
        assert_eq!(shutdown(), MbrcResult::Ok);
        assert!(core.upgrade().is_none(), "the old core is still alive");
        assert_eq!(
            handle_notification(NotificationType::TrackChanged, None),
            MbrcResult::NotInitialized
        );
    }

    fn a_read_reflects_the_in_memory_config() {
        let bytes = read_settings_bytes().expect("read settings");
        let echoed: Config = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(echoed.port, 4321);
        assert_eq!(
            echoed.storage_path, "",
            "storage_path is skipped, not exposed"
        );
    }

    /// MessagePack in, JSON on disk.
    fn a_valid_write_persists_as_json(dir: &std::path::Path) {
        let update = Config {
            port: 5555,
            filter_mode: crate::config::FilterMode::Specific,
            allowed_addresses: vec!["10.0.0.0/8".to_string()],
            ..Config::default()
        };
        write_settings_bytes(&rmp_serde::to_vec_named(&update).unwrap()).expect("write settings");
        let on_disk = std::fs::read_to_string(dir.join("core_settings.json")).unwrap();
        assert!(on_disk.contains("5555"));
        assert!(on_disk.contains("10.0.0.0/8"));
    }

    fn an_invalid_port_is_refused() {
        let bad = rmp_serde::to_vec_named(&Config {
            port: 0,
            ..Config::default()
        })
        .unwrap();
        assert!(write_settings_bytes(&bad).is_err());
    }

    /// The C# `CoreSettings` DTO carries 8 of [`Config`]'s fields, so saving from
    /// the panel must leave every field it does not know about alone.
    fn a_panel_payload_leaves_unknown_fields_alone(dir: &std::path::Path) {
        std::fs::write(
            dir.join("core_settings.json"),
            r#"{"port":3000,"bind_address":"127.0.0.1","tcp_keepalive_secs":99}"#,
        )
        .unwrap();
        let panel = serde_json::json!({
            "port": 6001,
            "filter_mode": "all",
            "base_ip": "",
            "last_octet_max": 254,
            "allowed_addresses": [],
            "search_source": 1,
            "update_firewall": false,
            "log_level": "debug",
        });
        write_settings_bytes(&rmp_serde::to_vec_named(&panel).unwrap()).expect("panel write");
        let saved: Config =
            serde_json::from_str(&std::fs::read_to_string(dir.join("core_settings.json")).unwrap())
                .unwrap();
        assert_eq!(saved.port, 6001, "the panel's own edit lands");
        assert_eq!(saved.log_level, crate::config::LogLevel::Debug);
        assert_eq!(saved.bind_address, "127.0.0.1", "not reset to the default");
        assert_eq!(saved.tcp_keepalive_secs, 99, "not reset to the default");
    }

    /// The switch applies at once, reads back through the settings the panel
    /// sees, and is on disk for the next start.
    fn party_mode_switches_live_and_is_remembered(dir: &std::path::Path) {
        set_party_mode(true).expect("switch on");
        assert!(core_handle().unwrap().party_mode.is_enabled());
        let read: Config = rmp_serde::from_slice(&read_settings_bytes().unwrap()).unwrap();
        assert!(read.party_mode_enabled);
        let on_disk: Config =
            serde_json::from_str(&std::fs::read_to_string(dir.join("core_settings.json")).unwrap())
                .unwrap();
        assert!(on_disk.party_mode_enabled);
        set_party_mode(false).expect("switch off");
    }

    fn the_restart_status_compares_the_saved_settings_with_the_running_ones() {
        let restart_needed = || -> bool {
            let status: crate::ffi::dtos::RestartStatus =
                rmp_serde::from_slice(&host_query(HostQueryType::RestartStatus, &[]).unwrap())
                    .unwrap();
            status.needed
        };
        let running = core_handle().unwrap().config.clone();
        let write = |config: &Config| {
            write_settings_bytes(&rmp_serde::to_vec_named(config).unwrap()).expect("write");
        };
        write(&running);
        assert!(!restart_needed(), "the running settings, saved");
        write(&Config {
            log_level: crate::config::LogLevel::Trace,
            ..running.clone()
        });
        assert!(!restart_needed(), "the log level applies live");
        write(&Config {
            bind_address: "127.0.0.1".into(),
            ..running.clone()
        });
        assert!(restart_needed(), "the address is bound at start");
        write(&running);
    }

    fn party_status() -> crate::ffi::dtos::PartyModeStatus {
        rmp_serde::from_slice(&host_query(HostQueryType::PartyModeStatus, &[]).unwrap()).unwrap()
    }

    fn msgpack(value: serde_json::Value) -> Vec<u8> {
        rmp_serde::to_vec_named(&value).unwrap()
    }

    fn power_status() -> crate::ffi::dtos::PowerPanelStatus {
        rmp_serde::from_slice(&host_query(HostQueryType::PowerStatus, &[]).unwrap()).unwrap()
    }

    /// Ticking a paired browser lets it shut down; unticking or Cancel stops it.
    fn the_power_list_round_trips_through_host_calls() {
        use crate::server::permissions::Principal;
        let core = core_handle().unwrap();
        let code = core.pairing.new_code();
        let lan = std::net::IpAddr::from([192, 168, 1, 30]);
        let token = core
            .pairing
            .redeem(&code, "Laptop", lan)
            .expect("redeem")
            .token
            .reveal()
            .to_owned();
        let browser = Principal::Paired(core.pairing.paired_id(&token, Some(lan)).unwrap());
        let key = browser.key().unwrap();
        let allow = |allowed: bool| {
            host_command(
                HostCommandType::SetPowerAllowed,
                &msgpack(serde_json::json!({ "key": key, "allowed": allowed })),
            )
        };
        let listed = |status: &crate::ffi::dtos::PowerPanelStatus| {
            status
                .devices
                .iter()
                .find(|d| d.key == key)
                .map(|d| d.allowed)
        };
        assert_eq!(listed(&power_status()), Some(false), "listed, not allowed");

        assert_eq!(allow(true), MbrcResult::Ok);
        assert_eq!(listed(&power_status()), Some(true));
        let shutdown = serde_json::json!({ "action": "shutdown", "minutes": 30 });
        let set = core
            .power
            .handle(&browser, "system_set_auto_shutdown", &shutdown, &|| Ok(()));
        assert!(set.unwrap().is_ok());
        assert_eq!(power_status().action, "shutdown");
        assert_eq!(
            host_command(HostCommandType::CancelAutoShutdown, &[]),
            MbrcResult::Ok
        );
        assert!(!power_status().timer_active);

        core.power
            .handle(&browser, "system_set_auto_shutdown", &shutdown, &|| Ok(()));
        assert_eq!(allow(false), MbrcResult::Ok);
        assert!(
            !power_status().timer_active,
            "unticking drops the timer it set"
        );
        assert_eq!(listed(&power_status()), Some(false));
        let legacy = msgpack(
            serde_json::json!({ "key": Principal::LegacyDevice("x".into()).key(), "allowed": true }),
        );
        assert_eq!(
            host_command(HostCommandType::SetPowerAllowed, &legacy),
            MbrcResult::InvalidArgument
        );
    }

    /// Every Party Mode control the panel has, driven through the FFI entry points.
    fn the_party_mode_panel_round_trips_through_host_calls() {
        let code_for = |role: &str| {
            host_command(
                HostCommandType::GenerateWebPairingCode,
                &msgpack(serde_json::json!({ "role": role })),
            )
        };
        assert_eq!(code_for("dj"), MbrcResult::Ok);
        let status = party_status();
        assert_eq!(status.pairing_code_role, "dj");
        assert!(!status.pairing_code.is_empty());
        assert_eq!(code_for("admin"), MbrcResult::InvalidArgument);
        assert_eq!(
            host_command(HostCommandType::GenerateWebPairingCode, &[]),
            MbrcResult::Ok
        );
        assert_eq!(
            party_status().pairing_code_role,
            "host",
            "empty params mean Host"
        );

        let set_role = |key: &str, role: &str| {
            host_command(
                HostCommandType::SetPartyRole,
                &msgpack(serde_json::json!({ "key": key, "role": role })),
            )
        };
        assert_eq!(set_role("v4:phone", "dj"), MbrcResult::Ok);
        let phone = party_status()
            .devices
            .into_iter()
            .find(|d| d.key == "v4:phone")
            .expect("a promoted Android device is listed");
        assert_eq!(
            (phone.kind.as_str(), phone.role.as_str()),
            ("android", "dj")
        );
        assert!(phone.weaker_trust);
        assert_eq!(set_role("v4:phone", "guest"), MbrcResult::Ok);
        assert!(party_status().devices.iter().all(|d| d.key != "v4:phone"));
        assert_eq!(set_role("nobody", "dj"), MbrcResult::InvalidArgument);

        let clients = &core_handle().unwrap().clients;
        clients.identify(
            "a-browser",
            None,
            &crate::server::clients::Introduction {
                client_type: "web",
                ..Default::default()
            },
        );
        clients.identify(
            "a-phone",
            None,
            &crate::server::clients::Introduction {
                client_type: "android",
                ..Default::default()
            },
        );
        assert!(
            party_status().devices.is_empty(),
            "a role rests on a pairing, so an unpaired client has no row to give one to"
        );
        let seen: Vec<i64> = party_status().devices.iter().map(|d| d.last_seen).collect();
        assert!(
            seen.windows(2).all(|w| w[0] >= w[1]),
            "most recently seen first: {seen:?}"
        );

        let switch = |enabled: bool| {
            host_command(
                HostCommandType::SetPartyMode,
                &msgpack(serde_json::json!({ "enabled": enabled })),
            )
        };
        assert_eq!(switch(true), MbrcResult::Ok);
        assert!(party_status().enabled);
        assert_eq!(switch(false), MbrcResult::Ok);
        assert_eq!(
            host_command(HostCommandType::ClearPartyRefusals, &[]),
            MbrcResult::Ok
        );
    }

    /// `Some` holding an empty array, never `None`. Filling the log needs the
    /// accept loop, so the non-empty path lives in the `blocked` unit tests and
    /// this pins the dispatch arms.
    fn an_empty_blocked_log_queries_as_an_empty_array() {
        let blocked = host_query(HostQueryType::RecentBlocked, &[]).expect("recent-blocked query");
        let entries: Vec<crate::ffi::dtos::BlockedConnection> =
            rmp_serde::from_slice(&blocked).unwrap();
        assert!(entries.is_empty());
        assert_eq!(
            host_command(HostCommandType::ClearBlockedLog, &[]),
            MbrcResult::Ok
        );
    }

    /// The bound port, not the one just written: a settings write does not
    /// hot-reload. The address list is interface-dependent, so only the port is
    /// pinned here.
    fn listening_addresses_reports_the_port_the_core_is_bound_to() {
        let listening =
            host_query(HostQueryType::ListeningAddresses, &[]).expect("listening query");
        let info: crate::ffi::dtos::ListeningInfo = rmp_serde::from_slice(&listening).unwrap();
        assert_eq!(info.port, 4321);
    }

    #[test]
    fn merge_applies_only_the_keys_the_payload_carries() {
        let base = Config {
            port: 3000,
            tcp_keepalive_secs: 99,
            allowed_addresses: vec!["10.0.0.1".to_string()],
            ..Config::default()
        };
        let merged = merge_settings(
            base,
            &serde_json::json!({"port": 7000, "allowed_addresses": ["10.0.0.2"]}),
        )
        .unwrap();
        assert_eq!(merged.port, 7000);
        assert_eq!(merged.allowed_addresses, vec!["10.0.0.2"]); // lists replace
        assert_eq!(merged.tcp_keepalive_secs, 99); // absent key untouched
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

    #[test]
    fn merge_rejects_a_non_map_payload_and_bad_field_types() {
        assert!(merge_settings(Config::default(), &serde_json::json!([1, 2])).is_err());
        assert!(
            merge_settings(
                Config::default(),
                &serde_json::json!({"port": "not a number"})
            )
            .is_err()
        );
    }

    #[test]
    fn merge_drops_keys_the_core_does_not_know() {
        // `debug` is the stale pre-`log_level` key: unknown on both sides.
        let merged = merge_settings(
            Config::default(),
            &serde_json::json!({"debug": true, "port": 4000}),
        )
        .unwrap();
        assert_eq!(merged.port, 4000);
        let json = serde_json::to_string(&merged).unwrap();
        assert!(!json.contains("debug"));
    }
}
