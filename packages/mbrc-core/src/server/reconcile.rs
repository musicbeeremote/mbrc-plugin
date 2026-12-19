//! The library reconcile and the album cover cache built after it: a scan on
//! networking start or a library switch, and the delta a track change asks for.

use crate::timestamp::UnixSecs;
use std::sync::Arc;

use super::{commands, notifications};
use crate::state::Core;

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
                    modified: UnixSecs::new(a.modified),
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
    core.v6_broadcaster
        .broadcast(&[crate::server::commands_v6::Event::CoverCacheChanged
            .frame(serde_json::json!({ "building": building }))]);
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
                modified: UnixSecs::new(a.modified),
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

#[cfg(test)]
mod cover_delta_tests {
    use super::*;
    use crate::config::Config;
    use crate::protocol::messages::AlbumIdentifier;
    use crate::providers::MockProviders;
    use crate::server::artist_images::{artist_image_event, clear_artist_images_now};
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
        assert!(frame.contains("library_artist_images_cleared"), "{frame}");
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
