//! The ordinal track index in `TRACK_PATHS`, which pages the track list.
//!
//! Tracks would OOM the 32-bit core as one blob, so it is an index plus a
//! tag cache, behind the same `validated` gate as the rest of the cache.

use std::collections::HashSet;

use redb::{Durability, ReadableTable, ReadableTableMetadata};

use super::{IndexMoved, MetadataCache};
use crate::store::{TRACK_PATHS, TRACK_TAGS};

impl MetadataCache {
    /// Number of tracks in the ordinal index. Zero when disabled, not validated,
    /// or the index is empty.
    pub fn track_count(&self) -> u64 {
        if !self.is_validated() {
            return 0;
        }
        self.db
            .read(|txn| {
                let Some(table) = crate::store::open_if_present(txn, TRACK_PATHS)? else {
                    return Ok(0);
                };
                Ok(table.len()?)
            })
            .unwrap_or(0)
    }

    /// The track paths for the browse page `[offset, offset+limit)`, read straight
    /// from the ordinal index via a redb range - O(page), never the whole library.
    /// `limit <= 0` means "the rest from offset". Empty when disabled or
    /// unvalidated, so the caller falls back to the provider.
    pub fn track_page_paths(&self, offset: i32, limit: i32) -> Vec<String> {
        if !self.is_validated() {
            return Vec::new();
        }
        let start = offset.max(0) as u32;
        let end = if limit > 0 {
            start.saturating_add(limit as u32)
        } else {
            u32::MAX
        };
        self.db
            .read(|txn| {
                let Some(table) = crate::store::open_if_present(txn, TRACK_PATHS)? else {
                    return Ok(Vec::new());
                };
                let mut paths = Vec::new();
                for row in table.range(start..end)? {
                    let (_pos, path) = row?;
                    paths.push(path.value().to_string());
                }
                Ok(paths)
            })
            .unwrap_or_default()
    }

    /// Replaces the ordinal index with `paths` in browse order (positions `0..n`).
    /// Drops the previous index first, so add / delete / reorder all converge.
    /// No-op when disabled or not validated.
    ///
    /// Also drops the cached tags of every path no longer listed: the sort
    /// orders are built from the tag rows, and a row left behind pages a reader
    /// through a track the library no longer holds.
    pub fn replace_track_index(&self, paths: &[String]) {
        let _moved = IndexMoved(self);
        if !self.is_validated() {
            return;
        }
        let listed: HashSet<&str> = paths.iter().map(String::as_str).collect();
        self.db.write(Durability::Immediate, |txn| {
            // Drop the whole table (cheaper than per-row deletes), then rebuild
            // positions from scratch.
            txn.delete_table(TRACK_PATHS)?;
            let mut table = txn.open_table(TRACK_PATHS)?;
            for (i, path) in paths.iter().enumerate() {
                table.insert(i as u32, path.as_str())?;
            }
            let mut tags = txn.open_table(TRACK_TAGS)?;
            let mut gone = Vec::new();
            for row in tags.iter()? {
                let (path, _) = row?;
                if !listed.contains(path.value()) {
                    gone.push(path.value().to_string());
                }
            }
            for path in &gone {
                tags.remove(path.as_str())?;
            }
            if !gone.is_empty() {
                super::tags::invalidate_track_orders(txn)?;
            }
            Ok(())
        });
        self.forget_sort_counts();
    }
}

#[cfg(test)]
mod tests {
    use crate::metadata_cache::test_support::*;
    use crate::metadata_cache::{CachedTags, SortField};

    #[test]
    fn the_track_index_is_gated_until_the_cache_is_validated() {
        let cache = temp_cache("tracks");
        cache.replace_track_index(&["a".into(), "b".into()]);
        assert_eq!(cache.track_count(), 0);
        assert!(cache.track_page_paths(0, 10).is_empty());
    }

    #[test]
    fn a_page_is_served_from_the_index_in_order() {
        let cache = indexed_cache("paging");
        assert_eq!(cache.track_count(), 5);
        assert_eq!(
            cache.track_page_paths(1, 2),
            vec!["/m/1.mp3".to_string(), "/m/2.mp3".to_string()]
        );
    }

    #[test]
    fn a_limit_of_zero_takes_the_rest_from_the_offset() {
        assert_eq!(indexed_cache("limit").track_page_paths(3, 0).len(), 2);
    }

    #[test]
    fn an_offset_past_the_end_is_empty() {
        assert!(indexed_cache("offset").track_page_paths(99, 10).is_empty());
    }

    #[test]
    fn a_reorder_rewrites_the_index_and_keeps_the_tags() {
        let cache = indexed_cache("reorder");
        cache.put_track_tags(&[tagged("/m/2.mp3")]);
        cache.replace_track_index(&["/m/2.mp3".into(), "/m/1.mp3".into()]);
        assert_eq!(cache.track_page_paths(0, 1), vec!["/m/2.mp3".to_string()]);
        assert!(cache.track_tags("/m/2.mp3").is_some());
    }

    /// A tag row outlived its track: the sort orders, built from the tag rows,
    /// paged readers through it and never matched the index's count again.
    #[test]
    fn a_shorter_index_drops_the_tags_and_order_rows_of_what_left() {
        let cache = temp_cache("orphans");
        cache.reconcile(&[], 1);
        let tagged = |src: &str| CachedTags {
            src: src.into(),
            title: src.into(),
            ..Default::default()
        };
        cache.replace_track_index(&["/a.mp3".into(), "/b.mp3".into(), "/c.mp3".into()]);
        cache.put_track_tags(&[tagged("/a.mp3"), tagged("/b.mp3"), tagged("/c.mp3")]);
        cache.rebuild_sort_orders();

        cache.replace_track_index(&["/a.mp3".into(), "/c.mp3".into()]);
        assert!(
            cache.track_tags("/b.mp3").is_none(),
            "the gone track's tags stayed"
        );
        assert_eq!(cache.all_cached_tags().len(), 2);

        cache.rebuild_sort_orders();
        assert_eq!(
            cache.sorted_track_count(SortField::Title),
            cache.track_count()
        );
        assert_eq!(
            cache.sorted_track_page(SortField::Title, 0, 10, false),
            vec!["/a.mp3".to_string(), "/c.mp3".to_string()]
        );
    }
}
