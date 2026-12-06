//! What narrows a set of tracks, [`TrackFilter`], and the search that
//! answers it from the index, best match first.

use std::sync::Arc;

use redb::ReadableTable;

use super::{CachedTags, MetadataCache, SortField, collate};
use crate::store::{TRACK_PATHS, TRACK_TAGS};

/// What narrows a set of tracks: a search, and the scope it was reached through.
#[derive(Debug, Default, Clone, Copy)]
pub struct TrackFilter<'a> {
    /// Case-insensitive substring over the fields the level shows.
    pub query: Option<&'a str>,
    pub artist: Option<&'a str>,
    pub album: Option<&'a str>,
    pub genre: Option<&'a str>,
}

/// Whether a track is filed under `artist`.
///
/// The artist list is built from either tag depending on the album-artists
/// setting, so a scope has to admit both. The empty name is the exception and
/// has to mean untagged: a track that merely lacks an album artist is a normal
/// record, and admitting it would put most of a library in the group that is
/// meant to hold the ones with no name at all.
fn filed_under(track: &CachedTags, artist: &str) -> bool {
    if artist.is_empty() {
        return track.artist.is_empty() && track.album_artist.is_empty();
    }
    // A scan runs this for every track, so the credits are parsed only for a
    // track whose stored list holds the name at all.
    equals(&track.artist, artist)
        || equals(&track.album_artist, artist)
        || (contains(&track.multi_artist, artist)
            && track.credited_names().iter().any(|n| equals(n, artist)))
}

fn contains(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

pub(super) fn equals(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The file name of a path, which is what an untagged track is known by.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// How well a name answers a search: lower is a better answer.
///
/// Browse order within a match set buries what was asked for - searching for a
/// title puts it below every track that merely contains the word.
pub fn relevance(name: &str, needle: &str) -> u8 {
    let name = name.to_lowercase();
    if name == needle {
        return 0;
    }
    if name.starts_with(needle) {
        return 1;
    }
    if collate(&name).starts_with(needle) {
        return 2;
    }
    if name.split_whitespace().any(|word| word.starts_with(needle)) {
        return 3;
    }
    4
}

impl TrackFilter<'_> {
    /// Whether a track whose tags are in hand passes the filter.
    pub(crate) fn admits_tags(&self, track: &CachedTags) -> bool {
        self.admits(Some(track), &track.src)
    }

    /// The best answer a track gives to the search, over the fields it matched.
    fn relevance_of(&self, track: Option<&CachedTags>, path: &str) -> u8 {
        let Some(needle) = self.query else { return 0 };
        match track {
            Some(t) => relevance(&t.title, needle).min(relevance(&t.artist, needle)),
            None => relevance(file_name(path), needle),
        }
    }

    fn admits(&self, track: Option<&CachedTags>, path: &str) -> bool {
        let Some(track) = track else {
            return self.artist.is_none()
                && self.album.is_none()
                && self.genre.is_none()
                && self.query.is_some_and(|q| contains(file_name(path), q));
        };
        self.artist.is_none_or(|a| filed_under(track, a))
            && self.album.is_none_or(|al| equals(&track.album, al))
            && self
                .genre
                .is_none_or(|g| crate::multi_value::holds(&track.genre, g))
            && self
                .query
                .is_none_or(|q| contains(&track.title, q) || contains(&track.artist, q))
    }
}

/// One track as a plain search reads it: its place in the track index and
/// the two names a query matches, lowercased once. An untagged track's title
/// is its file name, which is what it is searched by.
pub(super) struct SearchRow {
    position: u32,
    title: String,
    artist: String,
}

impl MetadataCache {
    /// The indexed paths a filter admits, best answer first.
    ///
    /// A scan rather than a range: matching is on tag content, which the
    /// ordinal index says nothing about, and every match is returned so the
    /// caller can report a true `total` or queue the whole scope.
    ///
    /// Both sorts are stable, so an order asked for reorders the matches while
    /// the best answer stays first among the rows it cannot tell apart.
    pub fn track_paths_where(
        &self,
        filter: &TrackFilter<'_>,
        sort: Option<SortField>,
        descending: bool,
    ) -> Vec<String> {
        if !self.is_validated() {
            return Vec::new();
        }
        if let TrackFilter {
            query: Some(query),
            artist: None,
            album: None,
            genre: None,
        } = filter
            && sort.is_none()
        {
            return self.searched_paths(query);
        }
        self.scanned_paths(filter, sort, descending)
    }

    /// [`Self::track_paths_where`] by reading every indexed track's tag row.
    fn scanned_paths(
        &self,
        filter: &TrackFilter<'_>,
        sort: Option<SortField>,
        descending: bool,
    ) -> Vec<String> {
        let mut matched: Vec<(u8, Option<CachedTags>, String)> = self
            .db
            .read(|txn| {
                let paths = match txn.open_table(TRACK_PATHS) {
                    Ok(p) => p,
                    Err(_) => return Ok(Vec::new()),
                };
                let tags = txn.open_table(TRACK_TAGS).ok();
                let mut matched = Vec::new();
                for row in paths.iter()? {
                    let (_pos, path) = row?;
                    let path = path.value();
                    let cached = tags
                        .as_ref()
                        .and_then(|t| t.get(path).ok().flatten())
                        .and_then(|g| rmp_serde::from_slice::<CachedTags>(g.value()).ok());
                    if filter.admits(cached.as_ref(), path) {
                        let rank = filter.relevance_of(cached.as_ref(), path);
                        matched.push((rank, cached, path.to_string()));
                    }
                }
                Ok(matched)
            })
            .unwrap_or_default();

        matched.sort_by_key(|(rank, _, _)| *rank);
        if let Some(field) = sort {
            matched.sort_by(|(_, a, _), (_, b, _)| match (a, b) {
                (Some(a), Some(b)) => field.order(a, b, descending),
                // A row with no tags cannot be ordered by one; it goes last.
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            });
        }
        matched.into_iter().map(|(_, _, path)| path).collect()
    }

    /// The indexed paths whose title or artist holds `query`, best answer
    /// first and in index order among equals, as [`Self::track_paths_where`]
    /// answers a plain search, read from the in-memory search rows.
    fn searched_paths(&self, query: &str) -> Vec<String> {
        let needle = query.to_lowercase();
        let rows = self.search_rows();
        let mut matched: Vec<(u8, u32)> = rows
            .iter()
            .filter(|r| r.title.contains(&needle) || r.artist.contains(&needle))
            .map(|r| {
                let rank = relevance(&r.title, &needle).min(relevance(&r.artist, &needle));
                (rank, r.position)
            })
            .collect();
        matched.sort_by_key(|(rank, _)| *rank);
        self.db
            .read(|txn| {
                let paths = match txn.open_table(TRACK_PATHS) {
                    Ok(p) => p,
                    Err(_) => return Ok(Vec::new()),
                };
                let mut found = Vec::with_capacity(matched.len());
                for (_, position) in &matched {
                    if let Some(path) = paths.get(*position)? {
                        found.push(path.value().to_string());
                    }
                }
                Ok(found)
            })
            .unwrap_or_default()
    }

    /// The search rows, read from the index and the tag rows the first time.
    ///
    /// The memo's lock is held while they are read, so a write's [`TagsMoved`](super::TagsMoved)
    /// waits and then drops what was read rather than leaving it in place.
    fn search_rows(&self) -> Arc<Vec<SearchRow>> {
        let mut memo = self.search_rows.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rows) = memo.as_ref() {
            return rows.clone();
        }
        let rows = self
            .db
            .read(|txn| {
                let paths = match txn.open_table(TRACK_PATHS) {
                    Ok(p) => p,
                    Err(_) => return Ok(Vec::new()),
                };
                let tags = txn.open_table(TRACK_TAGS).ok();
                let mut rows = Vec::new();
                for row in paths.iter()? {
                    let (position, path) = row?;
                    let path = path.value();
                    let cached = tags
                        .as_ref()
                        .and_then(|t| t.get(path).ok().flatten())
                        .and_then(|g| rmp_serde::from_slice::<CachedTags>(g.value()).ok());
                    let (title, artist) = match cached {
                        Some(t) => (t.title.to_lowercase(), t.artist.to_lowercase()),
                        None => (file_name(path).to_lowercase(), String::new()),
                    };
                    rows.push(SearchRow {
                        position: position.value(),
                        title,
                        artist,
                    });
                }
                Ok(rows)
            })
            .unwrap_or_default();
        let rows = Arc::new(rows);
        *memo = Some(rows.clone());
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_cache::test_support::*;

    fn searchable_cache(name: &str) -> crate::test_dir::InTestDir<MetadataCache> {
        let cache = temp_cache(name);
        cache.reconcile(&[], 1);
        let paths: Vec<String> = [
            "/a.mp3",
            "/Metal Gods.mp3",
            "/b.mp3",
            "/c.mp3",
            "/d.mp3",
            "/e.mp3",
        ]
        .map(String::from)
        .to_vec();
        cache.replace_track_index(&paths);
        let row = |src: &str, title: &str, artist: &str| CachedTags {
            src: src.into(),
            title: title.into(),
            artist: artist.into(),
            ..Default::default()
        };
        cache.put_track_tags(&[
            row("/a.mp3", "Heavy METAL Thunder", "Saxon"),
            row("/b.mp3", "Metal", "Accept"),
            row("/c.mp3", "Rain", "Metallica"),
            row("/d.mp3", "Gold", "Ölmetal"),
            row("/e.mp3", "Nothing here", "Nobody"),
        ]);
        cache
    }

    /// A plain search is answered from memory, and must give exactly what
    /// reading every tag row gives: the same tracks, best answer first, index
    /// order among equals, an untagged track found by its file name.
    #[test]
    fn a_plain_search_from_memory_matches_the_scan() {
        let cache = searchable_cache("search-memo");
        for query in ["metal", "met", "ölm", "gods", "zzz", "a"] {
            let filter = TrackFilter {
                query: Some(query),
                ..TrackFilter::default()
            };
            assert_eq!(
                cache.track_paths_where(&filter, None, false),
                cache.scanned_paths(&filter, None, false),
                "query {query}"
            );
        }
        let metal = TrackFilter {
            query: Some("metal"),
            ..TrackFilter::default()
        };
        assert_eq!(
            cache.track_paths_where(&metal, None, false),
            ["/b.mp3", "/Metal Gods.mp3", "/c.mp3", "/a.mp3", "/d.mp3"]
        );
    }

    /// The search rows are kept between searches, and a tag edit must still show.
    #[test]
    fn a_tag_edit_reaches_the_kept_search_rows() {
        let cache = searchable_cache("search-memo-edit");
        let filter = TrackFilter {
            query: Some("nothing"),
            ..TrackFilter::default()
        };
        assert_eq!(cache.track_paths_where(&filter, None, false), ["/e.mp3"]);
        cache.put_track_tags(&[CachedTags {
            src: "/e.mp3".into(),
            title: "Renamed".into(),
            ..Default::default()
        }]);
        assert!(cache.track_paths_where(&filter, None, false).is_empty());
    }

    /// A blank album artist is ordinary - MusicBee leaves it so for singles -
    /// while a blank artist name is not. Admitting either would file most of a
    /// library under the group meant for records with no name at all.
    #[test]
    fn the_untagged_artist_holds_only_records_with_neither_name() {
        let named = CachedTags {
            src: "/a.mp3".into(),
            artist: "Adele".into(),
            ..CachedTags::default()
        };
        let untagged = CachedTags {
            src: "/b.mp3".into(),
            ..CachedTags::default()
        };
        let compilation = CachedTags {
            src: "/c.mp3".into(),
            album_artist: "Various Artists".into(),
            ..CachedTags::default()
        };

        assert!(filed_under(&untagged, ""), "neither name: untagged");
        assert!(
            !filed_under(&named, ""),
            "a blank album artist is not an untagged record"
        );
        assert!(
            !filed_under(&compilation, ""),
            "a blank artist under a named album artist is filed under that name"
        );
        assert!(
            filed_under(&named, "adele"),
            "a name still admits either tag"
        );
        assert!(filed_under(&compilation, "Various Artists"));
    }

    /// Alphabetical order inside a match set buries what was asked for: three
    /// bands have an album called Live, and the one that IS "live" has to come
    /// before every title that merely contains the word.
    #[test]
    fn a_search_answers_with_its_best_match_first() {
        let mut hits = [
            "Live After Death",
            "Alive",
            "Live",
            "The Live Album",
            "Livewire",
        ];
        hits.sort_by_key(|name| relevance(name, "live"));

        assert_eq!(
            hits,
            [
                // the name that is the search
                "Live",
                // then the ones it starts
                "Live After Death",
                "Livewire",
                // then one whose filed name starts with it
                "The Live Album",
                // then the rest
                "Alive",
            ]
        );
    }

    #[test]
    fn relevance_is_case_insensitive_and_ranks_a_later_word() {
        assert_eq!(relevance("LIVE", "live"), 0);
        assert!(relevance("Death or Live", "live") < relevance("Alive", "live"));
    }

    /// Search matches tag content, which the ordinal index says nothing about,
    /// so it scans - and a track with no tags yet is matched on its file name
    /// rather than dropped.
    #[test]
    fn a_filter_matches_tags_and_falls_back_to_the_file_name() {
        let cache = temp_cache("filter");
        cache.reconcile(&[], 1);
        cache.replace_track_index(&["/tagged.mp3".into(), "/untagged-gem.mp3".into()]);
        cache.put_track_tags(&[track("/tagged.mp3", "Emerald Sword", 1998)]);

        assert_eq!(
            cache.track_paths_where(
                &TrackFilter {
                    query: Some("emerald"),
                    ..Default::default()
                },
                None,
                false
            ),
            vec!["/tagged.mp3".to_string()]
        );
        assert_eq!(
            cache.track_paths_where(
                &TrackFilter {
                    query: Some("gem"),
                    ..Default::default()
                },
                None,
                false
            ),
            vec!["/untagged-gem.mp3".to_string()],
            "an untagged track is still findable by its name"
        );
        // A scope names something only tags can answer, so an untagged track
        // cannot be admitted into it.
        assert!(
            cache
                .track_paths_where(
                    &TrackFilter {
                        artist: Some("Artist"),
                        ..Default::default()
                    },
                    None,
                    false
                )
                .iter()
                .all(|p| p == "/tagged.mp3")
        );
    }
}
