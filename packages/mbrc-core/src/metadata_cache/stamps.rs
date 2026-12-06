//! The album stamps and the library fingerprint, and the reconcile that
//! diffs them against the current library to drop only what moved.

use std::collections::{HashMap, HashSet};

use redb::{Durability, ReadableTable, ReadableTableMetadata};

use super::album_years::KEY_ALBUM_YEARS;
use super::nav::NAV_LISTS_VERSION;
use super::{CachedTags, MetadataCache, album_key};
use crate::store::{
    ALBUM_STAMPS, LIBRARY_FINGERPRINT, META, METADATA_CACHE, TRACK_SORT, TRACK_TAGS,
};

impl MetadataCache {
    /// Reconciles the stored library against the current one.
    ///
    /// The fingerprint says whether anything moved; the per-album stamps say
    /// which albums did, so only their tag rows are dropped. A rating written
    /// to one record must not cost the other fifteen thousand, which then take
    /// a full backfill to read again.
    ///
    /// Returns whether the library moved, which the browse lists rebuild on.
    pub fn reconcile(&self, albums: &[(String, i64)], fingerprint: u64) -> bool {
        let restaled = self.tag_record_changed_shape();
        if restaled {
            self.clear();
            self.store_tags_schema();
        }

        let moved = restaled || self.stored_fingerprint() != Some(fingerprint);
        if moved {
            if !restaled {
                self.drop_moved_albums(albums);
            }
            self.store_fingerprint(fingerprint);
        }
        if moved || !self.has_album_stamps() {
            self.store_album_stamps(albums);
        }
        if moved || self.stored_nav_lists_version() != Some(NAV_LISTS_VERSION) {
            self.drop_nav_lists();
        }
        self.set_validated(true);
        moved
    }

    /// Drops the cached tags of every album whose stamp moved or vanished.
    ///
    /// With no stamps stored there is nothing to compare against - a cache
    /// written before stamps existed - so the whole of it is dropped once,
    /// which is the behaviour this replaces.
    fn drop_moved_albums(&self, albums: &[(String, i64)]) {
        let stored = self.stored_album_stamps();
        if stored.is_empty() {
            self.clear();
            return;
        }

        let current: HashMap<&str, i64> = albums
            .iter()
            .map(|(key, modified)| (key.as_str(), *modified))
            .collect();
        let mut stale: Vec<&str> = stored
            .iter()
            .filter(|(key, was)| current.get(key.as_str()) != Some(was))
            .map(|(key, _)| key.as_str())
            .collect();
        stale.extend(
            albums
                .iter()
                .filter(|(key, _)| !stored.contains_key(key))
                .map(|(key, _)| key.as_str()),
        );
        if stale.is_empty() {
            return;
        }

        let stale: HashSet<&str> = stale.into_iter().collect();
        self.drop_tags_of(&stale);
    }

    /// Removes the tag rows belonging to the named albums, and any order built
    /// from them: a sort order missing the rows it indexed would page a reader
    /// through tracks the cache can no longer describe.
    fn drop_tags_of(&self, albums: &HashSet<&str>) {
        let doomed: Vec<String> = self
            .db
            .read(|txn| {
                let table = match txn.open_table(TRACK_TAGS) {
                    Ok(t) => t,
                    Err(_) => return Ok(Vec::new()),
                };
                let mut doomed = Vec::new();
                for row in table.iter()? {
                    let (path, bytes) = row?;
                    let Ok(tags) = rmp_serde::from_slice::<CachedTags>(bytes.value()) else {
                        continue;
                    };
                    let key = album_key(&tags.album_artist, &tags.artist, &tags.album);
                    if albums.contains(key.as_str()) {
                        doomed.push(path.value().to_string());
                    }
                }
                Ok(doomed)
            })
            .unwrap_or_default();

        if doomed.is_empty() {
            return;
        }
        self.db.write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(TRACK_TAGS)?;
            for path in &doomed {
                table.remove(path.as_str())?;
            }
            txn.delete_table(TRACK_SORT)?;
            let mut derived = txn.open_table(METADATA_CACHE)?;
            derived.remove(KEY_ALBUM_YEARS)?;
            Ok(())
        });
        self.forget_sort_counts();
    }

    fn stored_album_stamps(&self) -> HashMap<String, i64> {
        self.db
            .read(|txn| {
                let table = match txn.open_table(ALBUM_STAMPS) {
                    Ok(t) => t,
                    Err(_) => return Ok(HashMap::new()),
                };
                let mut stamps = HashMap::new();
                for row in table.iter()? {
                    let (key, modified) = row?;
                    stamps.insert(key.value().to_string(), modified.value());
                }
                Ok(stamps)
            })
            .unwrap_or_default()
    }

    /// Records what a later change is diffed against.
    ///
    /// Written whenever they are missing, not only when something moved: a
    /// cache that keeps starting up unchanged would never record any, and the
    /// first real change would find nothing to compare and drop the library.
    fn store_album_stamps(&self, albums: &[(String, i64)]) {
        self.db.write(Durability::Immediate, |txn| {
            txn.delete_table(ALBUM_STAMPS)?;
            let mut table = txn.open_table(ALBUM_STAMPS)?;
            for (key, modified) in albums {
                table.insert(key.as_str(), *modified)?;
            }
            Ok(())
        });
    }

    fn has_album_stamps(&self) -> bool {
        self.db
            .read(|txn| match txn.open_table(ALBUM_STAMPS) {
                Ok(table) => Ok(table.len().unwrap_or(0) > 0),
                Err(_) => Ok(false),
            })
            .unwrap_or(false)
    }

    fn stored_fingerprint(&self) -> Option<u64> {
        self.db.read(|txn| {
            let Some(table) = crate::store::open_if_present(txn, META)? else {
                return Ok(None);
            };
            Ok(table
                .get(LIBRARY_FINGERPRINT)?
                .and_then(|g| <[u8; 8]>::try_from(g.value()).ok().map(u64::from_le_bytes)))
        })?
    }

    fn store_fingerprint(&self, fp: u64) {
        self.db.write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(META)?;
            table.insert(LIBRARY_FINGERPRINT, fp.to_le_bytes().as_slice())?;
            Ok(())
        });
    }
}

/// A deterministic, order-independent fingerprint of the library's album
/// identities (their keys + modification times), used to detect a library
/// change across restarts and switches.
///
/// MUST stay deterministic across processes: inline FNV-1a, never
/// `DefaultHasher`/`RandomState` (their SipHash key is randomized per run, so a
/// stored fingerprint would never match on the next launch).
pub fn fingerprint<'a>(albums: impl IntoIterator<Item = (&'a str, i64)>) -> u64 {
    let mut acc: u64 = 0;
    let mut count: u64 = 0;
    for (key, modified) in albums {
        // XOR the key hash with the mod time, sum with wrapping add so album
        // order does not matter.
        acc = acc.wrapping_add(fnv1a_64(key.as_bytes()) ^ (modified as u64));
        count = count.wrapping_add(1);
    }
    // Mix in the count so adding + removing albums whose terms happen to cancel
    // still changes the fingerprint.
    acc ^ count.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// A deterministic fingerprint of an ordered list of paths, for the `version` a
/// client echoes back when it mutates that list.
///
/// Order-SENSITIVE, unlike [`fingerprint`]: moving a track without changing the
/// set is exactly the edit this has to notice, so each path is folded into the
/// running hash rather than summed into it.
pub fn ordered_fingerprint<S: AsRef<str>>(paths: &[S]) -> u64 {
    let mut acc: u64 = 0;
    for path in paths {
        acc = fnv1a_64(path.as_ref().as_bytes()) ^ acc.rotate_left(7);
    }
    acc ^ (paths.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_cache::test_support::*;

    #[test]
    fn reconcile_clears_only_on_fingerprint_change() {
        let cache = temp_cache("recon");
        assert!(
            cache.reconcile(&[], 1),
            "first fingerprint counts as a change"
        );
        cache.put("k", &7u32);
        assert!(!cache.reconcile(&[], 1), "same fingerprint: cache kept");
        assert_eq!(cache.get::<u32>("k"), Some(7));
        assert!(cache.reconcile(&[], 2), "new fingerprint: change");
        assert_eq!(cache.get::<u32>("k"), None, "cache cleared on change");
    }

    #[test]
    fn fingerprint_deterministic_order_independent_and_sensitive() {
        let a = [("alb1", 100i64), ("alb2", 200)];
        let shuffled = [("alb2", 200i64), ("alb1", 100)];
        assert_eq!(
            fingerprint(a.iter().copied()),
            fingerprint(shuffled.iter().copied()),
            "order must not matter"
        );
        let retagged = [("alb1", 101i64), ("alb2", 200)];
        assert_ne!(
            fingerprint(a.iter().copied()),
            fingerprint(retagged.iter().copied()),
            "a changed mod-time must change the fingerprint"
        );
        let removed = [("alb1", 100i64)];
        assert_ne!(
            fingerprint(a.iter().copied()),
            fingerprint(removed.iter().copied()),
            "add/remove must change the fingerprint"
        );
    }

    /// Builds a cache holding one track of each named album, tagged and indexed.
    fn cache_with_albums(
        name: &str,
        albums: &[(&str, i64)],
    ) -> crate::test_dir::InTestDir<MetadataCache> {
        let cache = temp_cache(name);
        let stamps: Vec<(String, i64)> = albums
            .iter()
            .map(|(album, modified)| (album_key("Artist", "Artist", album), *modified))
            .collect();
        cache.reconcile(
            &stamps,
            fingerprint(stamps.iter().map(|(k, m)| (k.as_str(), *m))),
        );

        let tracks: Vec<CachedTags> = albums
            .iter()
            .map(|(album, _)| CachedTags {
                src: format!("C:/{album}.mp3"),
                artist: "Artist".into(),
                album_artist: "Artist".into(),
                album: (*album).into(),
                title: (*album).into(),
                ..CachedTags::default()
            })
            .collect();
        cache.replace_track_index(
            &tracks
                .iter()
                .map(|t| t.src.clone())
                .collect::<Vec<String>>(),
        );
        cache.put_track_tags(&tracks);
        cache
    }

    /// One record's mtime moves whenever a rating or a play count is written to
    /// it. Reading the whole library again for that is a half-hour backfill, so
    /// the album that moved is the only one that loses its tags.
    #[test]
    fn only_the_album_that_moved_loses_its_tags() {
        let cache = cache_with_albums("stamps", &[("one", 100), ("two", 200)]);
        assert!(cache.untagged_paths(10).is_empty(), "both albums tagged");

        let moved: Vec<(String, i64)> = vec![
            (album_key("Artist", "Artist", "one"), 100),
            (album_key("Artist", "Artist", "two"), 999),
        ];
        assert!(cache.reconcile(
            &moved,
            fingerprint(moved.iter().map(|(k, m)| (k.as_str(), *m)))
        ));

        assert_eq!(
            cache.untagged_paths(10),
            vec!["C:/two.mp3".to_string()],
            "only the moved album is refetched"
        );
    }

    #[test]
    fn an_album_that_is_gone_takes_its_rows_with_it() {
        let cache = cache_with_albums("stamps-gone", &[("one", 100), ("two", 200)]);
        let left: Vec<(String, i64)> = vec![(album_key("Artist", "Artist", "one"), 100)];
        cache.reconcile(
            &left,
            fingerprint(left.iter().map(|(k, m)| (k.as_str(), *m))),
        );

        // The ordinal index still lists both, so the dropped row shows up as one
        // needing tags rather than as a row nothing can describe.
        assert_eq!(cache.untagged_paths(10), vec!["C:/two.mp3".to_string()]);
    }

    /// Stamps have to be recorded on an ordinary start, not only on a change.
    ///
    /// A cache carried over from before stamps existed matches its fingerprint
    /// every time it starts, so a version that wrote them only when something
    /// moved never wrote any - and the first real change found nothing to diff
    /// and dropped the whole library.
    #[test]
    fn a_quiet_start_still_records_what_a_later_change_is_diffed_against() {
        let cache = cache_with_albums("stamps-quiet", &[("one", 100), ("two", 200)]);
        let albums: Vec<(String, i64)> = vec![
            (album_key("Artist", "Artist", "one"), 100),
            (album_key("Artist", "Artist", "two"), 200),
        ];
        let same = fingerprint(albums.iter().map(|(k, m)| (k.as_str(), *m)));

        // The state an upgraded cache is in: a fingerprint, and no stamps.
        cache.db.write(Durability::Immediate, |txn| {
            txn.delete_table(ALBUM_STAMPS)?;
            Ok(())
        });
        cache.store_fingerprint(same);

        assert!(
            !cache.reconcile(&albums, same),
            "a quiet start changes nothing"
        );

        // Now one record is rated, which moves its file and so its stamp.
        let moved: Vec<(String, i64)> = vec![
            (album_key("Artist", "Artist", "one"), 100),
            (album_key("Artist", "Artist", "two"), 999),
        ];
        assert!(cache.reconcile(
            &moved,
            fingerprint(moved.iter().map(|(k, m)| (k.as_str(), *m)))
        ));

        assert_eq!(
            cache.untagged_paths(10),
            vec!["C:/two.mp3".to_string()],
            "the album that moved, not the whole library"
        );
    }

    /// A cache written before stamps existed has nothing to compare against, so
    /// it is dropped once rather than trusted.
    #[test]
    fn a_cache_with_no_stamps_is_dropped_once() {
        let cache = temp_cache("stamps-cold");
        cache.reconcile(&[], 1);
        cache.put("k", &7u32);

        let albums = vec![(album_key("Artist", "Artist", "one"), 100)];
        assert!(cache.reconcile(&albums, 2));
        assert_eq!(cache.get::<u32>("k"), None, "dropped with nothing to diff");

        cache.put("k", &7u32);
        let same = albums.clone();
        assert!(cache.reconcile(&same, 3), "fingerprint moved");
        assert_eq!(cache.get::<u32>("k"), Some(7), "stamps agree, cache kept");
    }
}
