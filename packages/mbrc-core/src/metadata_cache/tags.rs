//! The per-track tag rows: [`CachedTags`], read and written by path in
//! `TRACK_TAGS`, and the schema version a stored row was written under.

use crate::timestamp::UnixSecs;
use redb::{Durability, ReadableTable};
use serde::{Deserialize, Serialize};

use super::{MetadataCache, TagsMoved, parse_duration_ms, parse_year};
use crate::protocol::messages::{Track, TrackTags};
use crate::store::{META, TAGS_SCHEMA, TRACK_PATHS, TRACK_TAGS, TRACKS_SYNCED_AT};

/// The tags this cache keeps per track.
///
/// Not the wire `Track`: that one is serialized onto V4 frames, where its shape
/// is frozen. This record is the cache's own, and carries the typed fields the
/// V6 track schema and the sort orders need.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CachedTags {
    pub src: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub album_artist: String,
    pub track_no: i32,
    pub disc_no: i32,
    pub genre: String,
    pub legacy_genre: Option<String>,
    /// The individual artists, NUL separated, as [`TrackTags::multi_artist`].
    pub multi_artist: String,
    /// The individual composers, NUL separated.
    pub multi_composer: String,
    /// `None` when the tag carried no year, which sorts before every real one.
    pub year: Option<i32>,
    /// The first release's year, `None` when untagged, as [`Self::year`].
    pub original_year: Option<i32>,
    pub rating: Option<crate::providers::TrackRating>,
    /// ISO-8601 UTC, converted host-side; empty when unknown.
    pub date_added: String,
    /// Above zero; `None` when the tag carried no duration.
    ///
    /// Stored parsed rather than as the host's `m:ss` string, so a row can
    /// answer the canonical track without a format round trip.
    pub duration_ms: Option<i64>,
}

/// Bumped when [`CachedTags`] gains a field or a field changes type.
///
/// A record that has grown makes every stored row stale in a way no library
/// fingerprint would notice: the library did not change, the shape it is read
/// into did.
const TAGS_SCHEMA_VERSION: u32 = 9;

impl From<&TrackTags> for CachedTags {
    fn from(tags: &TrackTags) -> Self {
        let genre = crate::multi_value::preferred_genres(&tags.genre, &tags.genres);
        Self {
            src: tags.src.clone(),
            artist: tags.artist.clone(),
            title: tags.title.clone(),
            album: tags.album.clone(),
            album_artist: tags.album_artist.clone(),
            track_no: tags.track_no,
            disc_no: tags.disc_no,
            genre: genre.to_owned(),
            legacy_genre: (genre != tags.genre).then(|| tags.genre.clone()),
            multi_artist: tags.multi_artist.clone(),
            multi_composer: tags.multi_composer.clone(),
            year: parse_year(&tags.year),
            original_year: parse_year(&tags.original_year),
            rating: crate::providers::TrackRating::from_tag(&tags.rating),
            date_added: tags.date_added.clone(),
            duration_ms: parse_duration_ms(&tags.duration),
        }
    }
}

impl CachedTags {
    /// The year the record first came out: the original year, else the year.
    ///
    /// Most files carry a Year and no Original Year, so sorting on the original
    /// year alone would leave most of a library undated.
    pub fn release_year(&self) -> Option<i32> {
        self.original_year.or(self.year)
    }

    /// The artists and guests the track credits, or its display artist when
    /// nobody split it.
    pub fn credited_names(&self) -> Vec<String> {
        let credits = crate::credits::or_display(&self.multi_artist, &self.artist);
        crate::credits::lead_names(&credits)
            .into_iter()
            .map(str::to_owned)
            .collect()
    }
}

/// A browse track as a sortable record, for ordering a list already in hand.
///
/// Partial by construction: the wire `Track` carries no year, rating or date
/// added, so what this produces is a record that only looks whole. It must
/// never be filed - the backfill fills rows that are missing, not rows that are
/// thin, so one stored here is one that stays wrong.
impl From<&Track> for CachedTags {
    fn from(track: &Track) -> Self {
        Self {
            src: track.src.clone(),
            artist: track.artist.clone(),
            title: track.title.clone(),
            album: track.album.clone(),
            album_artist: track.album_artist.clone(),
            track_no: track.trackno,
            disc_no: track.disc,
            genre: track.genre.clone(),
            ..Self::default()
        }
    }
}

impl From<&CachedTags> for Track {
    fn from(tags: &CachedTags) -> Self {
        Self {
            src: tags.src.clone(),
            artist: tags.artist.clone(),
            title: tags.title.clone(),
            album: tags.album.clone(),
            album_artist: tags.album_artist.clone(),
            trackno: tags.track_no,
            disc: tags.disc_no,
            genre: tags.legacy_genre.as_ref().unwrap_or(&tags.genre).clone(),
        }
    }
}

enum ChangedTags {
    Rating,
    All,
}

pub(super) fn invalidate_track_orders(txn: &redb::WriteTransaction) -> Result<(), redb::Error> {
    txn.delete_table(crate::store::TRACK_SORT)?;
    txn.open_table(crate::store::METADATA_CACHE)?
        .remove(super::album_years::KEY_ALBUM_YEARS)?;
    Ok(())
}

impl MetadataCache {
    /// The cached tags for a path, if present. `None` when disabled,
    /// unvalidated, on a miss, or a decode error - the caller then fills it via
    /// one FFI batch and writes it back with [`put_track_tags`](Self::put_track_tags).
    pub fn track_tags(&self, path: &str) -> Option<CachedTags> {
        if !self.is_validated() {
            return None;
        }
        let bytes = self.db.read(|txn| {
            let Some(table) = crate::store::open_if_present(txn, TRACK_TAGS)? else {
                return Ok(None);
            };
            Ok(table.get(path)?.map(|g| g.value().to_vec()))
        })??;
        rmp_serde::from_slice(&bytes).ok()
    }

    /// Caches the given tracks, keyed by each track's `src` path, in one write
    /// transaction. No-op when disabled, not validated, or empty.
    pub fn put_track_tags(&self, tracks: &[CachedTags]) {
        if !self.is_validated() || tracks.is_empty() {
            return;
        }
        let _moved = TagsMoved(self);
        self.db.write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(TRACK_TAGS)?;
            for track in tracks {
                if let Ok(bytes) = rmp_serde::to_vec_named(track) {
                    table.insert(track.src.as_str(), bytes.as_slice())?;
                }
            }
            Ok(())
        });
    }

    /// Drops cached tags for these paths (a delta marked them changed; they are
    /// re-read lazily on the next serve). No-op when disabled, not validated, or
    /// empty.
    pub fn drop_track_tags(&self, paths: &[String]) {
        self.drop_changed_tags(paths, ChangedTags::All);
    }

    pub(crate) fn drop_rated_tracks(&self, paths: &[String]) {
        self.drop_changed_tags(paths, ChangedTags::Rating);
    }

    fn drop_changed_tags(&self, paths: &[String], changed: ChangedTags) {
        if !self.is_validated() || paths.is_empty() {
            return;
        }
        let _moved = TagsMoved(self);
        self.db.write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(TRACK_TAGS)?;
            let mut removed = false;
            for path in paths {
                removed |= table.remove(path.as_str())?.is_some();
            }
            if removed {
                match changed {
                    ChangedTags::All => invalidate_track_orders(txn)?,
                    ChangedTags::Rating => {
                        let key = super::SortField::Rating.as_str();
                        txn.open_table(crate::store::TRACK_SORT)?
                            .retain_in((key, 0u32)..=(key, u32::MAX), |_, _| false)?;
                    }
                }
            }
            Ok(())
        });
        self.forget_sort_counts();
        self.reset_backfill();
    }

    pub fn tracks_synced_at(&self) -> Option<UnixSecs> {
        self.db
            .read(|txn| {
                let Some(table) = crate::store::open_if_present(txn, META)? else {
                    return Ok(None);
                };
                Ok(table
                    .get(TRACKS_SYNCED_AT)?
                    .and_then(|g| <[u8; 8]>::try_from(g.value()).ok().map(i64::from_le_bytes))
                    .filter(|ts| *ts > 0)
                    .map(UnixSecs::new))
            })
            .unwrap_or_default()
    }

    /// Records the tracks-cache sync watermark (unix seconds).
    pub fn set_tracks_synced_at(&self, ts: UnixSecs) {
        self.db.write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(META)?;
            table.insert(TRACKS_SYNCED_AT, ts.get().to_le_bytes().as_slice())?;
            Ok(())
        });
    }

    /// Whether [`CachedTags`] has gained fields since the store was written.
    ///
    /// Such a change makes every stored row stale in a way no stamp would
    /// notice: the library did not change, the shape it is read into did.
    pub(super) fn tag_record_changed_shape(&self) -> bool {
        self.stored_tags_schema() != Some(TAGS_SCHEMA_VERSION)
    }

    /// The indexed paths that have no cached tags yet, in browse order.
    ///
    /// The backfill's work list. Reads the ordinal index rather than the tag
    /// table so a track added to the library shows up as missing.
    pub fn untagged_paths(&self, limit: usize) -> Vec<String> {
        self.missing_from(0, limit)
            .map(|(_, paths)| paths)
            .unwrap_or_default()
    }

    pub(super) fn reset_backfill(&self) {
        *self
            .backfill_position
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = 0;
    }

    pub(crate) fn next_backfill_batch(&self, limit: usize) -> Option<Vec<String>> {
        let mut position = self
            .backfill_position
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (mut next, mut missing) = self.missing_from(*position, limit)?;
        if missing.is_empty() && *position != 0 {
            (next, missing) = self.missing_from(0, limit)?;
        }
        *position = next;
        Some(missing)
    }

    fn missing_from(&self, start: u32, limit: usize) -> Option<(u32, Vec<String>)> {
        if !self.is_validated() || limit == 0 {
            return None;
        }
        self.db.read(|txn| {
            let paths = txn.open_table(TRACK_PATHS)?;
            let tags = crate::store::open_if_present(txn, TRACK_TAGS)?;
            let mut missing = Vec::new();
            let mut next = 0;
            for row in paths.range(start..)? {
                let (pos, path) = row?;
                let path = path.value();
                if let Some(table) = &tags
                    && table.get(path)?.is_some()
                {
                    continue;
                }
                missing.push(path.to_string());
                next = pos.value().wrapping_add(1);
                if missing.len() == limit {
                    break;
                }
            }
            Ok((next, missing))
        })
    }

    /// Whether every indexed track has cached tags, so a question about tag
    /// content is answered from the cache alone.
    pub fn tags_complete(&self) -> bool {
        self.track_count() > 0
            && self
                .missing_from(0, 1)
                .is_some_and(|(_, paths)| paths.is_empty())
    }

    /// Up to `limit` cached tag rows that `admits`, in path order, reading no
    /// further than it takes to find them.
    pub fn first_tracks_where(
        &self,
        admits: impl Fn(&CachedTags) -> bool,
        limit: usize,
    ) -> Vec<CachedTags> {
        if !self.is_validated() || limit == 0 {
            return Vec::new();
        }
        self.db
            .read(|txn| {
                let table = match txn.open_table(TRACK_TAGS) {
                    Ok(t) => t,
                    Err(_) => return Ok(Vec::new()),
                };
                let mut found = Vec::new();
                for row in table.iter()? {
                    let (_path, bytes) = row?;
                    if let Ok(tags) = rmp_serde::from_slice::<CachedTags>(bytes.value())
                        && admits(&tags)
                    {
                        found.push(tags);
                        if found.len() == limit {
                            break;
                        }
                    }
                }
                Ok(found)
            })
            .unwrap_or_default()
    }

    pub(super) fn fold_cached_tags<T: Default>(
        &self,
        mut add: impl FnMut(&mut T, CachedTags),
    ) -> Option<T> {
        if !self.is_validated() {
            return None;
        }
        self.db.read(|txn| {
            let table = txn.open_table(TRACK_TAGS)?;
            let mut result = T::default();
            for row in table.iter()? {
                let (_, bytes) = row?;
                let Ok(tags) = rmp_serde::from_slice(bytes.value()) else {
                    return Ok(None);
                };
                add(&mut result, tags);
            }
            Ok(Some(result))
        })?
    }

    /// Every cached tag row, for building an order or a derived map.
    pub fn all_cached_tags(&self) -> Vec<CachedTags> {
        self.first_tracks_where(|_| true, usize::MAX)
    }

    /// The stored cached-tag schema version, if one has been written.
    fn stored_tags_schema(&self) -> Option<u32> {
        self.db
            .read(|txn| {
                let Some(table) = crate::store::open_if_present(txn, META)? else {
                    return Ok(None);
                };
                Ok(table
                    .get(TAGS_SCHEMA)?
                    .and_then(|v| <[u8; 4]>::try_from(v.value()).ok().map(u32::from_le_bytes)))
            })
            .flatten()
    }

    pub(super) fn store_tags_schema(&self) {
        self.db.write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(META)?;
            table.insert(TAGS_SCHEMA, TAGS_SCHEMA_VERSION.to_le_bytes().as_slice())?;
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_cache::test_support::*;

    #[test]
    fn cached_ratings_order_unavailable_unrated_bomb_then_stars() {
        use crate::metadata_cache::SortField;
        use crate::providers::TrackRating;
        let cache = indexed_cache("rating-order");
        let mut rows = Vec::new();
        for raw in ["bad", "", "0", "0,5", "5"] {
            let mut tags = tagged("/m/1.mp3");
            tags.rating = TrackRating::from_tag(raw);
            cache.put_track_tags(&[tags]);
            let stored = cache.track_tags("/m/1.mp3").unwrap();
            assert_eq!(stored.rating, TrackRating::from_tag(raw));
            rows.push(stored);
        }
        for pair in rows.windows(2) {
            assert!(SortField::Rating.order(&pair[0], &pair[1], false).is_lt());
            assert!(SortField::Rating.order(&pair[0], &pair[1], true).is_gt());
        }
    }

    #[test]
    fn old_schema_drops_lost_bombs_even_with_unchanged_fingerprint() {
        let cache = indexed_cache("rating-schema");
        cache.reconcile(&[], 42);
        cache.put_track_tags(&[tagged("/m/1.mp3")]);
        cache.db.write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(META)?;
            table.insert(TAGS_SCHEMA, 8u32.to_le_bytes().as_slice())?;
            Ok(())
        });
        assert!(cache.track_tags("/m/1.mp3").is_some());
        assert!(cache.reconcile(&[], 42));
        assert!(cache.track_tags("/m/1.mp3").is_none());
        assert!(!cache.reconcile(&[], 42));
    }

    #[test]
    fn tags_are_cached_by_path() {
        let cache = indexed_cache("tags");
        assert!(cache.track_tags("/m/1.mp3").is_none());
        cache.put_track_tags(&[tagged("/m/1.mp3")]);
        assert_eq!(cache.track_tags("/m/1.mp3").unwrap().title, "t");
    }

    #[test]
    fn dropping_tags_affects_only_the_dropped_path() {
        let cache = indexed_cache("drop");
        cache.put_track_tags(&[tagged("/m/1.mp3"), tagged("/m/2.mp3")]);
        cache.drop_track_tags(&["/m/1.mp3".into()]);
        assert!(cache.track_tags("/m/1.mp3").is_none());
        assert!(cache.track_tags("/m/2.mp3").is_some());
    }

    #[test]
    fn synced_at_round_trips_and_clear_keeps_it() {
        let cache = temp_cache("synced");
        cache.reconcile(&[], 1);
        assert_eq!(cache.tracks_synced_at(), None);
        cache.set_tracks_synced_at(crate::timestamp::UnixSecs::new(12345));
        assert_eq!(cache.tracks_synced_at(), Some(UnixSecs::new(12345)));

        cache.replace_track_index(&["/x.mp3".into()]);
        cache.put_track_tags(&[CachedTags {
            src: "/x.mp3".into(),
            ..Default::default()
        }]);
        assert!(
            cache.reconcile(&[], 2),
            "a new fingerprint clears the cache"
        );
        assert_eq!(cache.track_count(), 0);
        assert!(cache.track_tags("/x.mp3").is_none());
        assert_eq!(
            cache.tracks_synced_at(),
            Some(UnixSecs::new(12345)),
            "a rebuild keeps the watermark, so edits since it are still found"
        );
    }

    #[test]
    fn the_backfill_is_offered_only_what_has_no_tags() {
        let cache = temp_cache("untagged");
        cache.reconcile(&[], 1);
        cache.replace_track_index(&["/a.mp3".into(), "/b.mp3".into(), "/c.mp3".into()]);
        cache.put_track_tags(&[track("/b.mp3", "B", 2000)]);

        assert_eq!(
            cache.untagged_paths(10),
            vec!["/a.mp3".to_string(), "/c.mp3".into()]
        );
        assert_eq!(
            cache.untagged_paths(1),
            vec!["/a.mp3".to_string()],
            "limited"
        );
        assert!(cache.untagged_paths(0).is_empty());
    }
    #[test]
    fn backfill_advances_across_batches_then_revisits_skipped_tracks() {
        let cache = temp_cache("backfill-resume");
        cache.reconcile(&[], 1);
        cache.replace_track_index(&["a".into(), "b".into(), "c".into(), "d".into()]);
        assert_eq!(cache.next_backfill_batch(2).unwrap(), ["a", "b"]);
        cache.put_track_tags(&[track("b", "B", 2000)]);
        assert_eq!(cache.untagged_paths(1), ["a"]);
        assert_eq!(cache.next_backfill_batch(2).unwrap(), ["c", "d"]);
        cache.put_track_tags(&[track("c", "C", 2000), track("d", "D", 2000)]);
        assert_eq!(cache.next_backfill_batch(2).unwrap(), ["a"]);
        cache.put_track_tags(&[track("a", "A", 2000)]);
        assert!(cache.next_backfill_batch(2).unwrap().is_empty());
    }

    #[test]
    fn backfill_restarts_on_tag_removal_index_change_and_switch() {
        let cache = temp_cache("backfill-reset");
        cache.reconcile(&[], 1);
        cache.replace_track_index(&["a".into(), "b".into(), "c".into()]);
        cache.put_track_tags(&[track("a", "A", 2000)]);
        assert_eq!(cache.next_backfill_batch(1).unwrap(), ["b"]);
        cache.drop_track_tags(&["a".into()]);
        assert_eq!(cache.next_backfill_batch(1).unwrap(), ["a"]);
        cache.replace_track_index(&["new".into(), "a".into()]);
        assert_eq!(cache.next_backfill_batch(1).unwrap(), ["new"]);
        cache.invalidate();
        assert_eq!(cache.next_backfill_batch(1), None);
    }
}
