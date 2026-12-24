//! The library metadata cache: a redb-backed store for browse/navigation query
//! responses, so the core stops re-crossing the FFI (and making MusicBee
//! re-scan the whole library) for data it already holds.
//!
//! Population (see the plan):
//! - Flat browse lists (genres/artists/albums/tracks) are EAGER: the full list
//!   is fetched once (at init / after a library change) and cached whole; pages
//!   are served by slicing locally.
//! - Hierarchical navs (genre_artists/artist_albums/album_tracks) are LAZY:
//!   cached per name key on first request.
//!
//! A `validated` gate guards correctness at startup and around a library switch:
//! until the fingerprint is reconciled, reads and writes are no-ops so handlers
//! serve straight through to the provider (correct, just uncached). Persistence
//! is best-effort (see [`crate::store::Db`]); a disabled `Db` makes every method
//! a no-op and the cache transparently falls back to the provider.

mod album_years;
mod browse;
mod change_log;
mod filter;
pub(crate) mod folders;
mod nav;
mod parse;
mod sort;
mod stamps;
mod tag_rows;
mod tags;
mod track_index;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use redb::{Durability, ReadableTable};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::library_changes::ChangeLog;
use crate::store::{ALBUM_STAMPS, Db, METADATA_CACHE, TRACK_PATHS, TRACK_SORT, TRACK_TAGS};

pub use album_years::{AlbumYears, album_key};
use browse::GenreRows;
use filter::SearchRow;
pub use filter::{TrackFilter, relevance};
pub use nav::{NAV_ALBUM_TRACKS, NAV_ARTIST_ALBUMS, NAV_GENRE_ARTISTS};
pub(crate) use parse::{parse_duration_ms, parse_rating, parse_year};
use sort::SortCounts;
pub use sort::{SortField, collate};
pub use stamps::{fingerprint, ordered_fingerprint};
pub use tag_rows::TagRows;
pub use tags::CachedTags;

/// Drops what was derived from the cached tags when a write to them returns,
/// so a reader cannot rebuild it from rows the write has not committed yet.
///
/// The tag rows are not among them: they are read from the host, and an edit
/// patches its own row rather than costing every track's again.
struct TagsMoved<'a>(&'a MetadataCache);

impl Drop for TagsMoved<'_> {
    fn drop(&mut self) {
        self.0.invalidate_folder_orders();
        *self.0.genre_rows.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.0.search_rows.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// As [`TagsMoved`], for a change to which tracks there are: the tag rows go
/// too, and a read already under way is not kept.
struct IndexMoved<'a>(&'a MetadataCache);

impl Drop for IndexMoved<'_> {
    fn drop(&mut self) {
        *self.0.folders.lock().unwrap_or_else(|e| e.into_inner()) = None;
        drop(TagsMoved(self.0));
        let mut rows = self.0.tag_rows.lock().unwrap_or_else(|e| e.into_inner());
        self.0.tags_generation.fetch_add(1, Ordering::AcqRel);
        *rows = None;
    }
}

pub struct MetadataCache {
    db: Db,
    validated: AtomicBool,
    changes: ChangeLog,
    /// Every track's `(genre, artist)`, kept once the tags are complete and
    /// dropped by any write to them, so genre browse decodes no tag rows.
    folders: Mutex<Option<Arc<folders::Index>>>,
    genre_rows: Mutex<Option<Arc<GenreRows>>>,
    /// Every indexed track's search names, kept once read and dropped by any
    /// write to the tags or the index, so a search decodes no tag rows.
    search_rows: Mutex<Option<Arc<Vec<SearchRow>>>>,
    /// Each stored order's row count, which counting would otherwise walk the
    /// whole order for on every sorted page; see [`SortCounts`].
    sort_counts: Mutex<SortCounts>,
    /// The tag-editing fields of every track, kept once read.
    tag_rows: Mutex<Option<Arc<TagRows>>>,
    /// Held while the tag rows are read, so a second reader waits for the
    /// first rather than reading every track again.
    tag_rows_read: Mutex<()>,
    /// Moved by every change to the tag rows, so rows read across one are
    /// not kept.
    tags_generation: AtomicU64,
    /// Moved by every drop of the nav lists, so a drill-down fetched across
    /// one is not kept.
    nav_generation: AtomicU64,
    /// The non-music categories, held in memory only and never written here.
    media: crate::media::MediaLibrary,
    /// The network servers the host's lists use, for the client path guard.
    known_servers: crate::server::path_guard::KnownServers,
}

impl MetadataCache {
    pub fn new(db: Db) -> Self {
        Self {
            changes: ChangeLog::new(db.clone()),
            db,
            validated: AtomicBool::new(false),
            folders: Mutex::new(None),
            genre_rows: Mutex::new(None),
            search_rows: Mutex::new(None),
            sort_counts: Mutex::new(SortCounts::default()),
            tag_rows: Mutex::new(None),
            tag_rows_read: Mutex::new(()),
            tags_generation: AtomicU64::new(0),
            nav_generation: AtomicU64::new(0),
            media: crate::media::MediaLibrary::default(),
            known_servers: crate::server::path_guard::KnownServers::default(),
        }
    }

    /// The network servers the host's lists use, kept for the client path guard.
    pub(crate) fn known_servers(&self) -> &crate::server::path_guard::KnownServers {
        &self.known_servers
    }

    /// The non-music categories' listings.
    pub fn media(&self) -> &crate::media::MediaLibrary {
        &self.media
    }

    /// Whether the cache has been reconciled against the current library and is
    /// live for reads/writes.
    pub fn is_validated(&self) -> bool {
        self.validated.load(Ordering::Acquire)
    }

    fn set_validated(&self, value: bool) {
        let _moved = IndexMoved(self);
        self.validated.store(value, Ordering::Release);
    }

    /// Reads a cached response by key, deserialized to `T`. `None` when the cache
    /// is disabled or not yet validated, on a miss, or on a decode error - the
    /// caller then falls back to the provider.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        if !self.is_validated() {
            return None;
        }
        let bytes = self.db.read(|txn| {
            let Some(table) = crate::store::open_if_present(txn, METADATA_CACHE)? else {
                return Ok(None);
            };
            Ok(table.get(key)?.map(|g| g.value().to_vec()))
        })??;
        rmp_serde::from_slice(&bytes).ok()
    }

    /// Whether `key` is present, without deserializing its value. `false` when
    /// the cache is disabled, not yet validated, or the key is absent. Used to
    /// decide whether an eager list still needs building without paying to
    /// decode a (potentially large) cached list.
    pub fn contains(&self, key: &str) -> bool {
        if !self.is_validated() {
            return false;
        }
        self.db
            .read(|txn| {
                let Some(table) = crate::store::open_if_present(txn, METADATA_CACHE)? else {
                    return Ok(false);
                };
                Ok(table.get(key)?.is_some())
            })
            .unwrap_or(false)
    }

    /// Caches a response under `key`. No-op when disabled or not validated.
    pub fn put<T: Serialize>(&self, key: &str, value: &T) {
        if !self.is_validated() {
            return;
        }
        let Ok(bytes) = rmp_serde::to_vec_named(value) else {
            return;
        };
        self.db.write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(METADATA_CACHE)?;
            table.insert(key, bytes.as_slice())?;
            Ok(())
        });
    }

    /// Drops every cached entry: the generic blob cache plus the track ordinal
    /// index and path-keyed tag cache. Does not touch the `validated` flag.
    ///
    /// Keeps `META`, and with it the sync watermark, and keeps the change log:
    /// a rebuild of the same library must not read to a syncing client as the
    /// library having changed. A switch to another library also calls
    /// [`forget_library`](Self::forget_library).
    pub fn clear(&self) {
        let _moved = IndexMoved(self);
        self.db.write(Durability::Immediate, |txn| {
            // `delete_table` returns false if it never existed - harmless.
            txn.delete_table(METADATA_CACHE)?;
            txn.delete_table(TRACK_PATHS)?;
            txn.delete_table(TRACK_TAGS)?;
            txn.delete_table(TRACK_SORT)?;
            txn.delete_table(ALBUM_STAMPS)?;
            Ok(())
        });
        self.forget_sort_counts();
    }

    /// Runtime library switch: gate reads off and clear the table. The follow-up
    /// [`reconcile`](Self::reconcile) re-validates once the new library is
    /// fingerprinted.
    pub fn invalidate(&self) {
        self.set_validated(false);
        self.clear();
    }
}

#[cfg(test)]
mod test_support {
    use super::*;

    pub(super) fn temp_cache(name: &str) -> crate::test_dir::InTestDir<MetadataCache> {
        let dir = crate::test_dir::TestDir::new(&format!("meta-{name}"));
        let db = Db::open(dir.to_str().unwrap());
        dir.holding(MetadataCache::new(db))
    }

    /// A cache holding five tracks and the tags for two of them.
    pub(super) fn indexed_cache(name: &str) -> crate::test_dir::InTestDir<MetadataCache> {
        let cache = temp_cache(name);
        cache.reconcile(&[], 1);
        let paths: Vec<String> = (0..5).map(|i| format!("/m/{i}.mp3")).collect();
        cache.replace_track_index(&paths);
        cache
    }

    pub(super) fn tagged(src: &str) -> CachedTags {
        CachedTags {
            src: src.into(),
            title: "t".into(),
            ..Default::default()
        }
    }

    pub(super) fn track(src: &str, title: &str, year: i32) -> CachedTags {
        CachedTags {
            src: src.into(),
            title: title.into(),
            artist: "Artist".into(),
            album_artist: "Artist".into(),
            album: "Album".into(),
            year: (year > 0).then_some(year),
            ..CachedTags::default()
        }
    }

    pub(super) fn sorted_cache(
        name: &str,
        tracks: &[CachedTags],
    ) -> crate::test_dir::InTestDir<MetadataCache> {
        let cache = temp_cache(name);
        cache.reconcile(&[], 1);
        cache.replace_track_index(
            &tracks
                .iter()
                .map(|t| t.src.clone())
                .collect::<Vec<String>>(),
        );
        cache.put_track_tags(tracks);
        cache.rebuild_sort_orders();
        cache
    }

    pub(super) fn dated(src: &str, year: i32, original_year: i32) -> CachedTags {
        CachedTags {
            original_year: (original_year > 0).then_some(original_year),
            ..track(src, src, year)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    #[test]
    fn no_ops_until_validated_then_round_trips() {
        let cache = temp_cache("gate");
        // Not validated: put is a no-op, get misses.
        cache.put("k", &vec![1u32, 2, 3]);
        assert_eq!(cache.get::<Vec<u32>>("k"), None);

        // First reconcile validates (nothing stored -> "changed").
        assert!(cache.reconcile(&[], 42));
        cache.put("k", &vec![1u32, 2, 3]);
        assert_eq!(cache.get::<Vec<u32>>("k"), Some(vec![1, 2, 3]));

        // Invalidate gates reads off and clears.
        cache.invalidate();
        assert!(!cache.is_validated());
        assert_eq!(cache.get::<Vec<u32>>("k"), None);
    }

    #[test]
    fn contains_tracks_presence_without_decode() {
        let cache = temp_cache("contains");
        // Not validated yet: everything reads absent.
        assert!(!cache.contains("k"));
        cache.reconcile(&[], 1);
        assert!(!cache.contains("k"), "absent key");
        cache.put("k", &vec![1u32, 2, 3]);
        assert!(cache.contains("k"), "present after put");
        // A library change clears the table, so presence drops.
        cache.reconcile(&[], 2);
        assert!(!cache.contains("k"), "cleared on fingerprint change");
    }

    #[test]
    fn disabled_db_transparently_falls_back() {
        // With no persistence, reconcile still validates but reads always miss
        // (so callers hit the provider). No panic.
        let cache = MetadataCache::new(Db::disabled());
        cache.reconcile(&[], 1);
        cache.put("k", &1u32);
        assert_eq!(cache.get::<u32>("k"), None);
    }
}
