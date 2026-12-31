//! The sort orders: [`SortField`], how names [`collate`], and the stored
//! orders in `TRACK_SORT` that a sorted page is read from.

use std::collections::HashMap;

use redb::{Durability, ReadableTable};

use super::{CachedTags, MetadataCache};
use crate::store::TRACK_SORT;

/// A name as a reader files it: case-folded, with a leading article dropped.
pub fn collate(name: &str) -> String {
    let lowered = name.trim().to_lowercase();
    for article in ["the ", "a ", "an "] {
        if let Some(rest) = lowered.strip_prefix(article) {
            return rest.trim_start().to_string();
        }
    }
    lowered
}

/// An order a track list can be read in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortField {
    Title,
    Artist,
    Album,
    AlbumArtist,
    Track,
    Year,
    OriginalYear,
    Rating,
    DateAdded,
}

impl SortField {
    pub const ALL: [SortField; 9] = [
        SortField::Title,
        SortField::Artist,
        SortField::Album,
        SortField::AlbumArtist,
        SortField::Track,
        SortField::Year,
        SortField::OriginalYear,
        SortField::Rating,
        SortField::DateAdded,
    ];

    /// The wire spelling, which is also the key this order is stored under.
    pub fn as_str(self) -> &'static str {
        match self {
            SortField::Title => "title",
            SortField::Artist => "artist",
            SortField::Album => "album",
            SortField::AlbumArtist => "album_artist",
            SortField::Track => "track",
            SortField::Year => "year",
            SortField::OriginalYear => "original_year",
            SortField::Rating => "rating",
            SortField::DateAdded => "date_added",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == value)
    }

    /// Whether this order needs a track's year, rating or date, which a host
    /// album walk does not carry.
    pub fn needs_full_tags(self) -> bool {
        matches!(
            self,
            Self::Year | Self::OriginalYear | Self::Rating | Self::DateAdded
        )
    }

    /// Orders two tracks, falling back to the natural reading order of an album
    /// so that equal keys do not come back shuffled between requests.
    pub fn compare(self, a: &CachedTags, b: &CachedTags) -> std::cmp::Ordering {
        let by_name = |x: &str, y: &str| collate(x).cmp(&collate(y));
        let then_track = |ord: std::cmp::Ordering| {
            ord.then_with(|| (a.disc_no, a.track_no).cmp(&(b.disc_no, b.track_no)))
                .then_with(|| by_name(&a.title, &b.title))
        };
        match self {
            SortField::Title => by_name(&a.title, &b.title),
            SortField::Artist => then_track(by_name(&a.artist, &b.artist)),
            SortField::Album => then_track(by_name(&a.album, &b.album)),
            SortField::AlbumArtist => then_track(by_name(&a.album_artist, &b.album_artist)),
            SortField::Track => then_track(std::cmp::Ordering::Equal),
            SortField::Year => then_track(a.year.cmp(&b.year)),
            SortField::OriginalYear => then_track(
                a.release_year()
                    .cmp(&b.release_year())
                    .then(a.year.cmp(&b.year)),
            ),
            SortField::Rating => then_track(a.rating.cmp(&b.rating)),
            SortField::DateAdded => then_track(a.date_added.cmp(&b.date_added)),
        }
    }

    /// Whether this order keeps rows it cannot place at the end in both
    /// directions, rather than mirroring them to the front when descending.
    fn has_undated_tail(self) -> bool {
        self == SortField::OriginalYear
    }

    /// The key a descending order is stored under, for an order that is not
    /// its ascending one read backwards.
    fn descending_key(self) -> Option<&'static str> {
        self.has_undated_tail().then_some("original_year:desc")
    }

    fn undated(self, tags: &CachedTags) -> bool {
        self.has_undated_tail() && tags.release_year().is_none()
    }

    /// [`Self::compare`] in the asked direction, with undated rows last either way.
    pub fn order(self, a: &CachedTags, b: &CachedTags, descending: bool) -> std::cmp::Ordering {
        match (self.undated(a), self.undated(b)) {
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            (true, true) => self.compare(a, b),
            (false, false) if descending => self.compare(a, b).reverse(),
            (false, false) => self.compare(a, b),
        }
    }
}

/// Row counts per stored order, with the generation they were counted in.
///
/// An order is rewritten across several transactions, so a count read during
/// a rebuild is kept only if no rewrite finished while it was being read.
#[derive(Default)]
pub(super) struct SortCounts {
    generation: u64,
    rows: HashMap<String, u64>,
}

impl MetadataCache {
    /// Rebuilds every sort order from the cached tags. Returns rows indexed.
    ///
    /// Ascending is stored, and descending is the same range walked backwards,
    /// except for an order whose undated rows stay last: that one is stored
    /// twice.
    pub fn rebuild_sort_orders(&self) -> usize {
        let all = self.all_cached_tags();
        if all.is_empty() {
            return 0;
        }
        // An order of fewer rows than the last would otherwise keep its tail.
        self.db.write(Durability::Immediate, |txn| {
            txn.delete_table(TRACK_SORT)?;
            Ok(())
        });
        self.forget_sort_counts();
        self.store_orders(&all, SortField::ALL)
    }

    pub(crate) fn rebuild_rating_order(&self) {
        self.store_orders(&self.all_cached_tags(), [SortField::Rating]);
    }

    fn store_orders<const N: usize>(&self, all: &[CachedTags], fields: [SortField; N]) -> usize {
        let mut indexed = 0;
        let stored = fields.into_iter().map(|f| (f, f.as_str(), false));
        let mirrored = fields
            .into_iter()
            .filter_map(|f| f.descending_key().map(|key| (f, key, true)));
        for (field, key, descending) in stored.chain(mirrored) {
            let mut sorted: Vec<&CachedTags> = all.iter().collect();
            sorted.sort_by(|a, b| field.order(a, b, descending));
            self.db.write(Durability::Immediate, |txn| {
                let mut table = txn.open_table(TRACK_SORT)?;
                for (position, tags) in sorted.iter().enumerate() {
                    table.insert((key, position as u32), tags.src.as_str())?;
                }
                Ok(())
            });
            indexed = sorted.len();
        }
        self.forget_sort_counts();
        indexed
    }

    /// How many rows one order holds, which says whether it is complete.
    ///
    /// An order stored in both directions is only as complete as its shorter
    /// half, so a cache built before it gained one is rebuilt.
    pub fn sorted_track_count(&self, field: SortField) -> u64 {
        let ascending = self.stored_order_rows(field.as_str());
        match field.descending_key() {
            Some(key) => ascending.min(self.stored_order_rows(key)),
            None => ascending,
        }
    }

    fn stored_order_rows(&self, key: &str) -> u64 {
        if !self.is_validated() {
            return 0;
        }
        let generation = {
            let counts = self.lock_sort_counts();
            if let Some(rows) = counts.rows.get(key) {
                return *rows;
            }
            counts.generation
        };
        let rows = self.count_order_rows(key);
        let mut counts = self.lock_sort_counts();
        if counts.generation == generation {
            counts.rows.insert(key.to_owned(), rows);
        }
        rows
    }

    /// Forgets every kept order count; called once an order has been rewritten.
    pub(super) fn forget_sort_counts(&self) {
        let mut counts = self.lock_sort_counts();
        counts.generation += 1;
        counts.rows.clear();
    }

    fn lock_sort_counts(&self) -> std::sync::MutexGuard<'_, SortCounts> {
        self.sort_counts.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn count_order_rows(&self, key: &str) -> u64 {
        self.db
            .read(|txn| {
                let table = match txn.open_table(TRACK_SORT) {
                    Ok(t) => t,
                    Err(_) => return Ok(0),
                };
                let mut count = 0u64;
                for row in table.range((key, 0u32)..(key, u32::MAX))? {
                    row?;
                    count += 1;
                }
                Ok(count)
            })
            .unwrap_or(0)
    }

    /// One page of a stored order.
    ///
    /// Descending is the mirror window read backwards rather than a second
    /// stored order: the last page ascending is the first page descending. An
    /// order that keeps undated rows last reads its own stored descending order.
    pub fn sorted_track_page(
        &self,
        field: SortField,
        offset: i32,
        limit: i32,
        descending: bool,
    ) -> Vec<String> {
        if !self.is_validated() {
            return Vec::new();
        }
        let (key, mirrored) = match field.descending_key() {
            Some(key) if descending => (key, false),
            _ => (field.as_str(), descending),
        };
        let total = self.sorted_track_count(field) as i64;
        let offset = offset.max(0) as i64;
        let limit = if limit <= 0 {
            (total - offset).max(0)
        } else {
            limit as i64
        };
        let start = if mirrored {
            (total - offset - limit).max(0)
        } else {
            offset
        };
        let end = if mirrored {
            (total - offset).max(0)
        } else {
            (offset + limit).min(total)
        };
        if start >= end {
            return Vec::new();
        }
        let mut page = self
            .db
            .read(|txn| {
                let table = match txn.open_table(TRACK_SORT) {
                    Ok(t) => t,
                    Err(_) => return Ok(Vec::new()),
                };
                let mut paths = Vec::new();
                for row in table.range((key, start as u32)..(key, end as u32))? {
                    let (_key, path) = row?;
                    paths.push(path.value().to_string());
                }
                Ok(paths)
            })
            .unwrap_or_default();
        if mirrored {
            page.reverse();
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_cache::TrackFilter;
    use crate::metadata_cache::test_support::*;

    /// A reader looks for Beatles under B, not under T.
    #[test]
    fn names_collate_the_way_they_are_filed() {
        assert_eq!(collate("The Beatles"), "beatles");
        assert_eq!(collate("A Perfect Circle"), "perfect circle");
        assert_eq!(collate("An Evening"), "evening");
        assert_eq!(collate("  Iron Maiden "), "iron maiden");
        // Only a whole leading article, never a prefix of a word.
        assert_eq!(collate("Theatre of Tragedy"), "theatre of tragedy");
        assert_eq!(collate("Anathema"), "anathema");
    }

    #[test]
    fn an_order_is_stored_once_and_read_from_either_end() {
        let cache = sorted_cache(
            "sorted",
            &[
                track("/c.mp3", "C", 2001),
                track("/a.mp3", "A", 1999),
                track("/b.mp3", "B", 2000),
            ],
        );
        assert_eq!(cache.sorted_track_count(SortField::Year), 3);

        assert_eq!(
            cache.sorted_track_page(SortField::Year, 0, 3, false),
            vec!["/a.mp3".to_string(), "/b.mp3".into(), "/c.mp3".into()],
        );
        // Descending is the same order walked backwards, not a second one.
        assert_eq!(
            cache.sorted_track_page(SortField::Year, 0, 3, true),
            vec!["/c.mp3".to_string(), "/b.mp3".into(), "/a.mp3".into()],
        );
    }

    /// The window has to mirror, not just the page contents: page one descending
    /// is the last page ascending, or paging walks the list twice.
    #[test]
    fn a_descending_window_mirrors_the_ascending_one() {
        let tracks: Vec<CachedTags> = (0..10)
            .map(|i| track(&format!("/{i}.mp3"), &format!("T{i}"), 2000 + i))
            .collect();
        let cache = sorted_cache("sorted-window", &tracks);

        let desc = cache.sorted_track_page(SortField::Year, 2, 3, true);
        let mut asc = cache.sorted_track_page(SortField::Year, 10 - 2 - 3, 3, false);
        asc.reverse();
        assert_eq!(desc, asc);
        assert_eq!(
            desc,
            vec!["/7.mp3".to_string(), "/6.mp3".into(), "/5.mp3".into()]
        );
    }

    /// An order's count is kept between pages, and a rebuild must still show.
    #[test]
    fn a_kept_order_count_follows_a_rebuild() {
        let one = [dated("/a.mp3", 2000, 0)];
        let cache = sorted_cache("sorted-count-memo", &one);
        assert_eq!(cache.sorted_track_count(SortField::Year), 1);

        let two = [dated("/a.mp3", 2000, 0), dated("/b.mp3", 1990, 0)];
        cache.replace_track_index(&two.iter().map(|t| t.src.clone()).collect::<Vec<_>>());
        cache.put_track_tags(&two);
        cache.rebuild_sort_orders();
        assert_eq!(cache.sorted_track_count(SortField::Year), 2);
        assert_eq!(cache.sorted_track_count(SortField::OriginalYear), 2);
    }

    /// Most files carry a Year and no Original Year, so the original year falls
    /// back to the year, and a track with neither stays last both ways.
    #[test]
    fn original_year_falls_back_to_year_and_keeps_undated_last() {
        let tracks = [
            dated("/undated.mp3", 0, 0),
            dated("/year-only.mp3", 1980, 0),
            dated("/remaster.mp3", 2020, 1972),
            dated("/reissue.mp3", 2010, 1972),
        ];
        let cache = sorted_cache("sorted-original", &tracks);
        let ascending = [
            "/reissue.mp3",
            "/remaster.mp3",
            "/year-only.mp3",
            "/undated.mp3",
        ];
        let descending = [
            "/year-only.mp3",
            "/remaster.mp3",
            "/reissue.mp3",
            "/undated.mp3",
        ];

        assert_eq!(cache.sorted_track_count(SortField::OriginalYear), 4);
        assert_eq!(
            cache.sorted_track_page(SortField::OriginalYear, 0, 4, false),
            ascending,
        );
        assert_eq!(
            cache.sorted_track_page(SortField::OriginalYear, 0, 4, true),
            descending,
        );
        assert_eq!(
            cache.sorted_track_page(SortField::OriginalYear, 1, 2, true),
            descending[1..3],
            "a descending page is a window on the stored descending order"
        );
        let scanned = |descending| {
            cache.track_paths_where(
                &TrackFilter::default(),
                Some(SortField::OriginalYear),
                descending,
            )
        };
        assert_eq!(scanned(false), ascending);
        assert_eq!(scanned(true), descending);
        assert_eq!(
            SortField::parse("original_year"),
            Some(SortField::OriginalYear)
        );
    }

    /// A cache built before an order was stored both ways is not complete,
    /// so the scanner rebuilds it rather than serving an empty descending page.
    #[test]
    fn an_order_missing_its_descending_half_is_incomplete() {
        let cache = sorted_cache("sorted-half", &[dated("/a.mp3", 2000, 0)]);
        cache.db.write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(TRACK_SORT)?;
            table.remove(("original_year:desc", 0u32))?;
            Ok(())
        });
        assert_eq!(cache.sorted_track_count(SortField::OriginalYear), 0);
        assert_eq!(cache.sorted_track_count(SortField::Year), 1);
    }
}
