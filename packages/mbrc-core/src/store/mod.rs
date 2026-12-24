//! The embedded key-value stores (`redb`) behind the core's durable state.
//!
//! `<storage>/mbrc.redb` ([`Db`]) holds the caches: the album-cover index, the
//! library metadata cache, artist pictures and the change log. Everything in it
//! can be rebuilt, so an unopenable file degrades to a no-op and an unreadable
//! one is deleted and recreated.
//!
//! `<storage>/mbrc-security.redb` ([`security::SecurityDb`]) holds what cannot
//! be rebuilt: pairings, client identities, power grants and Party Mode roles.
//! It is never deleted by the core, so a cache reset unpairs nobody.
//!
//! Unit/integration tests build a `Config` with an empty storage path, which
//! disables both.

pub mod security;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use redb::{
    Builder, Database, DatabaseError, Durability, Key, ReadOnlyTable, ReadTransaction,
    ReadableDatabase, ReadableTable, TableDefinition, Value, WriteTransaction,
};

/// Opens `table` to read, or `None` when nothing was ever written to it.
///
/// A table is created by its first write, so a fresh store reads as empty
/// rather than as an error.
pub(crate) fn open_if_present<K: Key + 'static, V: Value + 'static>(
    txn: &ReadTransaction,
    table: TableDefinition<K, V>,
) -> Result<Option<ReadOnlyTable<K, V>>, redb::Error> {
    match txn.open_table(table) {
        Ok(t) => Ok(Some(t)),
        Err(redb::TableError::TableDoesNotExist(_)) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// redb page-cache ceiling. The core is a 32-bit (i686) process, so we pin a
/// small deterministic cap rather than let redb's default grow opportunistically
/// into the ~2 GB address space. redb 4.x reads pages off disk through this
/// cache (no mmap), and our access is O(page), so the working set stays far
/// under this - it is a ceiling, not a reservation.
const CACHE_SIZE: usize = 64 * 1024 * 1024;

/// How long an open waits for a file this process still holds: a core
/// restarting for new settings while a thread of the old one finishes.
const ALREADY_OPEN_WAIT: Duration = Duration::from_secs(3);
const ALREADY_OPEN_RETRY: Duration = Duration::from_millis(100);

/// The cache file's name in the storage directory.
pub const CACHE_FILE: &str = "mbrc.redb";

/// `<storage_path>/<name>`, creating the directory; `None` for an empty path.
///
/// The directory is created first, so a portable install pointed at a path that
/// does not exist yet gets working storage instead of silent degradation.
fn file_in(storage_path: &str, name: &str) -> Option<std::path::PathBuf> {
    if storage_path.is_empty() {
        return None;
    }
    if let Err(e) = std::fs::create_dir_all(storage_path) {
        tracing::warn!(error = %e, path = storage_path, "could not create storage dir");
    }
    Some(Path::new(storage_path).join(name))
}

/// Opens or creates `path`, waiting up to `wait` for a handle this process
/// still holds to close.
fn open_file(path: &Path, wait: Duration) -> Result<Database, DatabaseError> {
    let deadline = Instant::now() + wait;
    let mut opened = create_db(path);
    while matches!(opened, Err(DatabaseError::DatabaseAlreadyOpen)) && Instant::now() < deadline {
        std::thread::sleep(ALREADY_OPEN_RETRY);
        opened = create_db(path);
    }
    opened
}

/// Opens or creates the database with the [`CACHE_SIZE`] page-cache cap applied.
fn create_db(path: &Path) -> Result<Database, DatabaseError> {
    Builder::new().set_cache_size(CACHE_SIZE).create(path)
}

/// Whether redb cannot read the file at all, the only case worth deleting it.
///
/// A file that is not a redb database at all arrives as an I/O error of kind
/// `InvalidData`; a permission or sharing error is about the disk, not the file.
fn is_unreadable(e: &DatabaseError) -> bool {
    match e {
        DatabaseError::UpgradeRequired(_)
        | DatabaseError::RepairAborted
        | DatabaseError::Storage(redb::StorageError::Corrupted(_)) => true,
        DatabaseError::Storage(redb::StorageError::Io(io)) => matches!(
            io.kind(),
            std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof
        ),
        _ => false,
    }
}

/// album_key -> content_hash (the resized cover's SHA1). Replaces the `covers`
/// map in the old `state.json`.
pub const COVER_COVERS: TableDefinition<&str, &str> = TableDefinition::new("cover_covers");
/// Albums found to have no artwork: album_key -> when (unix seconds), so they
/// are not fetched again every build. Owned by `cover::store`.
pub const COVER_NO_ART: TableDefinition<&str, i64> = TableDefinition::new("cover_no_art");
/// Covers kept for one item rather than an album, owned by `cover::store`.
///
/// `"track:{src}"` or `"podcast:{id}"` -> (content hash, the source's modified
/// time, when it was read), times in unix seconds. An empty hash records that
/// the item had no artwork then. The album build never touches it.
pub const COVER_ITEMS: TableDefinition<&str, (&str, i64, i64)> =
    TableDefinition::new("item_covers");
/// Cover-cache scalars keyed by name. `"last_check"` -> unix seconds (the former
/// `state.json` `paths` field - a legacy naming quirk, dropped now that the value
/// is its own row).
pub const COVER_META: TableDefinition<&str, i64> = TableDefinition::new("cover_meta");
/// Artist pictures (#116): artist key -> content hash, owned by
/// `cover::artists`. The files are the album covers' content-addressed ones.
pub const ARTIST_IMAGE: TableDefinition<&str, &str> = TableDefinition::new("artist_image");
/// What the artist picture fetcher learned per artist key: (MusicBrainz id,
/// source, status, retry after in unix seconds, consecutive errors).
///
/// Owned by `cover::artists`, which decides when a miss is asked again.
pub const ARTIST_LOOKUP: TableDefinition<&str, (&str, &str, &str, i64, u32)> =
    TableDefinition::new("artist_lookup");
/// Who to credit for a stored artist picture, by artist key: a MessagePack
/// `cover::artists::Credit`. Only pictures whose license asks for credit have a row.
pub const ARTIST_CREDIT: TableDefinition<&str, &[u8]> = TableDefinition::new("artist_credit");
/// Core-wide scalars: migration markers and the library fingerprint. Values are
/// opaque bytes (a 1-byte marker, a u64 LE, ...).
pub const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");
/// Library metadata cache: a canonical query key -> the rmp-serialized response.
pub const METADATA_CACHE: TableDefinition<&str, &[u8]> = TableDefinition::new("metadata_cache");

/// Ordinal track path index: `u32` position (browse order) ->
/// path.
///
/// A redb range over this key IS the O(page) browse pagination - no
/// full-library list ever materializes. Rewritten wholesale by the Scanner on
/// add/delete/ reorder; the tag cache below survives because it is keyed by
/// path, not order.
pub const TRACK_PATHS: TableDefinition<u32, &str> = TableDefinition::new("track_paths");
/// Path-keyed track tag cache: path -> rmp-serialized `Track`
/// (the 7 browse fields).
///
/// Keyed by the raw path (exact, order-independent) rather than a hash - redb
/// takes variable-length keys, so hashing buys only a smaller key and a
/// collision risk we don't need. A page's misses are filled lazily via one FFI
/// batch and written here.
pub const TRACK_TAGS: TableDefinition<&str, &[u8]> = TableDefinition::new("track_tags");

/// Sorted browse orders: `(sort field, position) -> path`.
///
/// One table rather than one per field: a redb range over `(field, a)..(field, b)`
/// is the same O(page) read the ordinal index gives, and descending is the same
/// range walked backwards, so a field needs only the one ascending order stored.
///
/// Built from cached tags, so it is only as complete as [`TRACK_TAGS`]; the
/// browse path falls back to [`TRACK_PATHS`] until it has been built.
pub const TRACK_SORT: TableDefinition<(&str, u32), &str> = TableDefinition::new("track_sort");

/// Per-album modification stamps: `album key -> newest file mtime`.
///
/// The library fingerprint folds these same pairs into one number, which can
/// only say that something moved. Kept apart, they say *which* album moved, so
/// a rating written to one record invalidates that record's tags rather than
/// every row in [`TRACK_TAGS`].
pub const ALBUM_STAMPS: TableDefinition<&str, i64> = TableDefinition::new("album_stamps");

/// [`COVER_META`] key holding the last cache-check time (unix seconds).
pub const LAST_CHECK: &str = "last_check";
/// [`COVER_META`] key holding the pixel size the covers were built at.
///
/// A cover is kept while its source file is unchanged, which a change to the
/// cache size is not - so without this the whole cache would stay at the size
/// it was first built at, whatever the constant later said.
pub const COVER_SIZE: &str = "cover_size";
/// [`META`] key holding the cached-tag schema version (u32 LE).
pub const TAGS_SCHEMA: &str = "tags_schema";
/// [`META`] key holding the version of the cached nav lists (u32 LE).
pub const NAV_LISTS_SCHEMA: &str = "nav_lists_schema";
/// [`META`] key holding the last library fingerprint (u64 LE).
pub const LIBRARY_FINGERPRINT: &str = "library_fingerprint";
/// [`META`] key holding the tracks-cache sync watermark (unix seconds, i64 LE) -
/// the `updated_since` the Scanner passes to `LibrarySyncDelta` each pass.
pub const TRACKS_SYNCED_AT: &str = "tracks_synced_at";
/// [`META`] marker key recording that the one-time `state.json` import ran.
const COVER_STATE_MIGRATED: &str = "cover_state_migrated";

/// The legacy on-disk cover state (`cache/state.json`), read once to import into
/// redb. `paths` is the old `LastCheck` field (a `[DataMember(Name="paths")]`
/// quirk from the shipped C# plugin).
#[derive(serde::Deserialize)]
struct LegacyState {
    #[serde(default)]
    covers: HashMap<String, String>,
    #[serde(default, rename = "paths")]
    last_check: i64,
}

/// A shared handle to the core's redb database.
///
/// Clones share the same file via `Arc`. `None` means persistence is disabled
/// (no storage path, or the file could not be opened) and every operation is a
/// best-effort no-op.
#[derive(Clone)]
pub struct Db(Option<Arc<Database>>);

impl Db {
    /// Opens (or creates) `<storage_path>/mbrc.redb`. An empty path disables
    /// persistence.
    ///
    /// Only a file redb cannot read (corrupt, an old format, a failed repair) is
    /// deleted and recreated, since everything in it can be rebuilt. A file still
    /// open in this process is waited for, then left alone; any other failure
    /// degrades to `Db(None)` (logged, never fatal).
    pub fn open(storage_path: &str) -> Self {
        Self::open_waiting(storage_path, ALREADY_OPEN_WAIT)
    }

    fn open_waiting(storage_path: &str, wait: Duration) -> Self {
        let Some(path) = file_in(storage_path, CACHE_FILE) else {
            return Db(None);
        };
        match open_file(&path, wait) {
            Ok(db) => Db(Some(Arc::new(db))),
            Err(e) if is_unreadable(&e) => {
                tracing::warn!(error = %e, "mbrc.redb unreadable; recreating fresh");
                let _ = std::fs::remove_file(&path);
                match create_db(&path) {
                    Ok(db) => Db(Some(Arc::new(db))),
                    Err(e) => {
                        tracing::error!(error = %e, "mbrc.redb unusable; persistence disabled");
                        Db(None)
                    }
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "mbrc.redb could not be opened; persistence disabled, file kept");
                Db(None)
            }
        }
    }

    /// Wraps an already open database.
    fn from_database(db: Database) -> Self {
        Db(Some(Arc::new(db)))
    }

    /// A disabled store (persistence off). For tests that need a `CoverStore`
    /// without touching disk beyond the covers dir.
    pub fn disabled() -> Self {
        Db(None)
    }

    /// Whether persistence is active (a database is open).
    pub fn is_active(&self) -> bool {
        self.0.is_some()
    }

    /// Runs a read transaction, returning the closure's value, or `None` when
    /// persistence is off or any redb step fails (treated as a cache miss).
    pub fn read<T>(&self, f: impl FnOnce(&ReadTransaction) -> Result<T, redb::Error>) -> Option<T> {
        let db = self.0.as_deref()?;
        match db.begin_read() {
            Ok(txn) => match f(&txn) {
                Ok(value) => Some(value),
                Err(e) => {
                    tracing::debug!(error = %e, "redb read failed");
                    None
                }
            },
            Err(e) => {
                tracing::debug!(error = %e, "redb begin_read failed");
                None
            }
        }
    }

    /// Runs a write transaction at the given durability and commit it. A no-op
    /// when persistence is off; any failure is logged and swallowed (the cache
    /// stays rebuildable). redb 4.x offers only `None`/`Immediate` durability;
    /// these caches must survive a restart, so callers pass `Immediate`.
    pub fn write(
        &self,
        durability: Durability,
        f: impl FnOnce(&WriteTransaction) -> Result<(), redb::Error>,
    ) {
        self.try_write(durability, f);
    }

    /// [`Self::write`], saying whether the transaction committed; true when
    /// persistence is off, since there is nothing on disk to disagree with.
    pub fn try_write(
        &self,
        durability: Durability,
        f: impl FnOnce(&WriteTransaction) -> Result<(), redb::Error>,
    ) -> bool {
        let Some(db) = self.0.as_deref() else {
            return true;
        };
        let mut txn = match db.begin_write() {
            Ok(txn) => txn,
            Err(e) => {
                tracing::warn!(error = %e, "redb begin_write failed");
                return false;
            }
        };
        // Only fails if a persistent savepoint was modified in this txn (never
        // here), so the result is safe to ignore.
        let _ = txn.set_durability(durability);
        let result = f(&txn).and_then(|()| txn.commit().map_err(redb::Error::from));
        if let Err(e) = &result {
            tracing::warn!(error = %e, "redb write failed");
        }
        result.is_ok()
    }

    /// One-time import of the shipped plugin's `cache/state.json` into redb, so
    /// an existing built cover cache survives the upgrade (no from-scratch
    /// rebuild). Guarded by a marker in [`META`] - runs at most once ever, even
    /// if the covers dir is later cleared. Best-effort; any failure logs and
    /// leaves the cache to rebuild.
    pub fn migrate_cover_state(&self, storage_path: &str) {
        if !self.is_active() || self.has_marker(COVER_STATE_MIGRATED) {
            return;
        }
        let state_path = Path::new(storage_path).join("cache").join("state.json");
        let Ok(text) = std::fs::read_to_string(&state_path) else {
            // Nothing to migrate (fresh install / already renamed). Mark done so
            // we don't stat the file every launch.
            self.set_marker(COVER_STATE_MIGRATED);
            return;
        };
        let Ok(state) = serde_json::from_str::<LegacyState>(&text) else {
            tracing::warn!("legacy state.json unparseable; skipping cover-state migration");
            self.set_marker(COVER_STATE_MIGRATED);
            return;
        };

        let count = state.covers.len();
        self.write(Durability::Immediate, |txn| {
            {
                let mut covers = txn.open_table(COVER_COVERS)?;
                for (key, hash) in &state.covers {
                    covers.insert(key.as_str(), hash.as_str())?;
                }
            }
            {
                let mut meta = txn.open_table(COVER_META)?;
                meta.insert(LAST_CHECK, state.last_check)?;
            }
            {
                let mut m = txn.open_table(META)?;
                m.insert(COVER_STATE_MIGRATED, [1u8].as_slice())?;
            }
            Ok(())
        });
        // Rename so a manual redb delete doesn't re-import stale rows on top of a
        // fresh library (the marker also guards this, belt and braces).
        let _ = std::fs::rename(&state_path, state_path.with_extension("json.migrated"));
        tracing::info!(covers = count, "migrated cover state.json -> mbrc.redb");
    }

    /// Whether a 1-byte marker key is present in [`META`].
    fn has_marker(&self, key: &str) -> bool {
        self.read(|txn| {
            let Some(table) = crate::store::open_if_present(txn, META)? else {
                return Ok(false);
            };
            Ok(table.get(key)?.is_some())
        })
        .unwrap_or(false)
    }

    /// Sets a 1-byte marker key in [`META`].
    fn set_marker(&self, key: &str) {
        self.write(Durability::Immediate, |txn| {
            let mut m = txn.open_table(META)?;
            m.insert(key, [1u8].as_slice())?;
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> crate::test_dir::TestDir {
        crate::test_dir::TestDir::new(&format!("store-{name}"))
    }

    #[test]
    fn redb4_track_sort_index_survives_upgrade_and_rollback() {
        use redb4::ReadableDatabase as _;

        let dir = temp_dir("redb4-index");
        let path = dir.join(CACHE_FILE);
        let index = redb4::TableDefinition::<(&str, u32), &str>::new("track_sort");
        {
            let db = redb4::Database::create(&path).unwrap();
            let tx = db.begin_write().unwrap();
            tx.open_table(index)
                .unwrap()
                .insert(("title", 0), "a.mp3")
                .unwrap();
            tx.commit().unwrap();
        }
        {
            let db = Db::open(dir.to_str().unwrap());
            db.write(Durability::Immediate, |tx| {
                let mut table = tx.open_table(TRACK_SORT)?;
                assert_eq!(table.get(("title", 0))?.unwrap().value(), "a.mp3");
                table.insert(("title", 1), "b.mp3")?;
                Ok(())
            });
        }
        let db = redb4::Database::open(path).unwrap();
        let tx = db.begin_read().unwrap();
        let table = tx.open_table(index).unwrap();
        assert_eq!(table.get(("title", 1)).unwrap().unwrap().value(), "b.mp3");
    }

    #[test]
    fn disabled_db_is_a_noop() {
        let db = Db::disabled();
        assert!(!db.is_active());
        // Reads miss, writes are swallowed, no panic.
        assert!(db.read(|_txn| Ok(())).is_none());
        db.write(Durability::Immediate, |_txn| Ok(()));
        db.migrate_cover_state("");
    }

    #[test]
    fn open_creates_file_and_roundtrips_a_table() {
        let dir = temp_dir("open");
        let db = Db::open(dir.to_str().unwrap());
        assert!(db.is_active());
        assert!(dir.join("mbrc.redb").exists());

        db.write(Durability::Immediate, |txn| {
            let mut t = txn.open_table(COVER_COVERS)?;
            t.insert("k", "hash")?;
            Ok(())
        });
        let got = db.read(|txn| {
            let t = txn.open_table(COVER_COVERS)?;
            Ok(t.get("k")?.map(|g| g.value().to_string()))
        });
        assert_eq!(got, Some(Some("hash".to_string())));
    }

    fn insert_marker(db: &Db) {
        db.write(Durability::Immediate, |txn| {
            txn.open_table(COVER_COVERS)?.insert("k", "hash")?;
            Ok(())
        });
    }

    fn has_marker(db: &Db) -> bool {
        db.read(|txn| Ok(txn.open_table(COVER_COVERS)?.get("k")?.is_some())) == Some(true)
    }

    #[test]
    fn a_file_still_open_is_kept_not_recreated() {
        let dir = temp_dir("already-open");
        let first = Db::open(dir.to_str().unwrap());
        insert_marker(&first);

        let second = Db::open_waiting(dir.to_str().unwrap(), Duration::from_millis(200));
        assert!(!second.is_active(), "the held file cannot be opened twice");
        drop(first);

        let reopened = Db::open(dir.to_str().unwrap());
        assert!(has_marker(&reopened), "the pairings and caches survived");
    }

    #[test]
    fn a_file_released_while_waiting_is_opened() {
        let dir = temp_dir("released");
        let first = Db::open(dir.to_str().unwrap());
        insert_marker(&first);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(first);
        });

        let second = Db::open_waiting(dir.to_str().unwrap(), Duration::from_secs(3));
        releaser.join().unwrap();
        assert!(has_marker(&second));
    }

    #[test]
    fn an_unreadable_file_is_recreated() {
        let dir = temp_dir("garbage");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mbrc.redb"), b"not a redb file at all").unwrap();
        let db = Db::open(dir.to_str().unwrap());
        assert!(db.is_active());
        assert!(!has_marker(&db));
    }

    #[test]
    fn open_creates_missing_storage_dir() {
        // A nested path that does not exist yet must be created rather than
        // degrade to persistence-disabled (#123).
        let base = temp_dir("missing-parent");
        let nested = base.join("deep").join("not-there");
        assert!(!nested.exists());

        let db = Db::open(nested.to_str().unwrap());
        assert!(db.is_active(), "persistence should be enabled");
        assert!(nested.join("mbrc.redb").exists());
    }

    #[test]
    fn migrate_imports_state_json_once() {
        let dir = temp_dir("migrate");
        let cache = dir.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(
            cache.join("state.json"),
            r#"{"covers":{"alb1":"deadbeef"},"paths":1234}"#,
        )
        .unwrap();

        let db = Db::open(dir.to_str().unwrap());
        db.migrate_cover_state(dir.to_str().unwrap());

        // Covers + last_check imported.
        let hash = db.read(|txn| {
            let t = txn.open_table(COVER_COVERS)?;
            Ok(t.get("alb1")?.map(|g| g.value().to_string()))
        });
        assert_eq!(hash, Some(Some("deadbeef".to_string())));
        let last = db.read(|txn| {
            let t = txn.open_table(COVER_META)?;
            Ok(t.get(LAST_CHECK)?.map(|g| g.value()))
        });
        assert_eq!(last, Some(Some(1234)));

        // state.json renamed, marker set - a second run is a no-op even if the
        // file reappears.
        assert!(!cache.join("state.json").exists());
        assert!(cache.join("state.json.migrated").exists());
        std::fs::write(cache.join("state.json"), r#"{"covers":{"alb2":"beef"}}"#).unwrap();
        db.migrate_cover_state(dir.to_str().unwrap());
        let alb2 = db.read(|txn| {
            let t = txn.open_table(COVER_COVERS)?;
            Ok(t.get("alb2")?.map(|g| g.value().to_string()))
        });
        assert_eq!(alb2, Some(None), "second migration must not re-import");
    }
}
