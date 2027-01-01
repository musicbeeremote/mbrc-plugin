//! The genre, artist and album lists counted from the cached tags, held in
//! memory once every track's tags are in.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use super::filter::equals;
use super::{CachedTags, MetadataCache};

/// The part of one track's tags the browse lists are counted from.
#[derive(PartialEq, Eq)]
struct BrowseRow {
    genre: String,
    legacy_genre: Option<String>,
    /// The display artist, which V4's lists name.
    artist: String,
    /// The artists and guests V6 lists name.
    credited: Vec<String>,
    album: String,
    /// The artist an album is filed under: its album artist, else the artist.
    album_owner: String,
}

impl From<CachedTags> for BrowseRow {
    fn from(t: CachedTags) -> Self {
        let credited = t.credited_names();
        let album_owner = if t.album_artist.is_empty() {
            t.artist.clone()
        } else {
            t.album_artist
        };
        Self {
            genre: t.genre,
            legacy_genre: t.legacy_genre,
            artist: t.artist,
            credited,
            album: t.album,
            album_owner,
        }
    }
}

impl BrowseRow {
    fn legacy_genre(&self) -> &str {
        self.legacy_genre.as_deref().unwrap_or(&self.genre)
    }
}

#[derive(Default)]
struct GenreRows {
    groups: Vec<(BrowseRow, u32)>,
    albums: OnceLock<Vec<(String, String, u32)>>,
}

impl GenreRows {
    fn push(&mut self, row: BrowseRow) {
        if let Some((last, tracks)) = self.groups.last_mut()
            && *last == row
        {
            *tracks += 1;
        } else {
            self.groups.push((row, 1));
        }
    }

    fn artist_counts(&self, genre: Option<&str>) -> Vec<(String, u32)> {
        let mut counts = crate::multi_value::Counts::default();
        for (row, tracks) in &self.groups {
            if genre.is_none_or(|g| crate::multi_value::holds(&row.genre, g)) {
                counts.add_repeated(&row.credited.join("\0"), *tracks);
            }
        }
        counts.finish()
    }
}

#[derive(Default)]
pub(super) struct BrowseCache {
    artists: Option<Vec<(String, u32)>>,
    rows: Option<Arc<GenreRows>>,
    counts: Option<Vec<(String, u32)>>,
}

impl MetadataCache {
    pub(crate) fn album_counts(&self) -> Option<Vec<(String, String, u32)>> {
        let rows = self.genre_rows()?;
        let albums = rows.albums.get_or_init(|| {
            let mut indices = HashMap::new();
            let mut albums = Vec::new();
            for (row, tracks) in &rows.groups {
                let owner = &row.album_owner;
                let key = super::album_key(owner, owner, &row.album);
                let index = *indices.entry(key).or_insert_with(|| {
                    albums.push((owner.clone(), row.album.clone(), 0u32));
                    albums.len() - 1
                });
                albums[index].2 += tracks;
            }
            albums
        });
        Some(albums.clone())
    }

    pub fn legacy_genre_counts(&self) -> Option<Vec<(String, u32)>> {
        let rows = self.genre_rows()?;
        let mut counts = crate::multi_value::Counts::default();
        for (row, tracks) in &rows.groups {
            counts.add_repeated(row.legacy_genre(), *tracks);
        }
        Some(counts.finish())
    }

    /// Each genre with its track count, a file counted under every genre it
    /// has, or `None` while some track's tags are not cached yet.
    ///
    /// MusicBee's genre lookup files a track under its first genre only.
    pub fn genre_counts(&self) -> Option<Vec<(String, u32)>> {
        let mut memo = self.browse.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(counts) = &memo.counts {
            return Some(counts.clone());
        }
        let counts = if let Some(rows) = &memo.rows {
            let mut counts = crate::multi_value::Counts::default();
            for (row, tracks) in &rows.groups {
                counts.add_repeated(&row.genre, *tracks);
            }
            counts.finish()
        } else {
            if memo.artists.is_none() && !self.tags_complete() {
                return None;
            }
            self.fold_cached_tags::<crate::multi_value::Counts>(|counts, tags| {
                counts.add(&tags.genre)
            })?
            .finish()
        };
        memo.counts = Some(counts.clone());
        Some(counts)
    }

    /// Each credited artist with its track count, a track counted under every
    /// artist and guest it credits, or `None` while some track's tags are not
    /// cached yet. `genre` narrows it to the tracks filed under that genre.
    ///
    /// MusicBee's artist lookup files a track under its display string, so a
    /// collaboration is a row of its own and no participant's.
    pub fn credited_artists(&self, genre: Option<&str>) -> Option<Vec<(String, u32)>> {
        if genre.is_some() {
            return Some(self.genre_rows()?.artist_counts(genre));
        }
        let mut memo = self.browse.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(artists) = &memo.artists {
            return Some(artists.clone());
        }
        let artists = if let Some(rows) = &memo.rows {
            rows.artist_counts(None)
        } else {
            if memo.counts.is_none() && !self.tags_complete() {
                return None;
            }
            self.fold_cached_tags::<crate::multi_value::Counts>(|counts, tags| {
                counts.add(&tags.credited_names().join("\0"));
            })?
            .finish()
        };
        memo.artists = Some(artists.clone());
        Some(artists)
    }

    /// The albums `artist` is credited on, each filed under its own artist,
    /// with how many of its tracks credit them; `None` while some track's tags
    /// are not cached yet.
    pub fn credited_albums(&self, artist: &str) -> Option<Vec<(String, String, u32)>> {
        let rows = self.genre_rows()?;
        let mut counts: BTreeMap<(String, String), u32> = BTreeMap::new();
        for (r, tracks) in rows.groups.iter().filter(|(r, _)| {
            r.credited.iter().any(|n| equals(n, artist)) || equals(&r.album_owner, artist)
        }) {
            *counts
                .entry((r.album_owner.clone(), r.album.clone()))
                .or_default() += *tracks;
        }
        Some(
            counts
                .into_iter()
                .map(|((owner, album), n)| (owner, album, n))
                .collect(),
        )
    }

    /// The artists with tracks in `genre` and how many each has there, or
    /// `None` while some track's tags are not cached yet.
    pub fn genre_artists(&self, genre: &str) -> Option<Vec<(String, u32)>> {
        let rows = self.genre_rows()?;
        let mut counts: HashMap<&str, u32> = HashMap::new();
        for (r, tracks) in rows
            .groups
            .iter()
            .filter(|(r, _)| crate::multi_value::holds(r.legacy_genre(), genre))
        {
            *counts.entry(r.artist.as_str()).or_default() += *tracks;
        }
        let mut out: Vec<(String, u32)> = counts
            .into_iter()
            .map(|(artist, n)| (artist.to_string(), n))
            .collect();
        out.sort_by(|(a, _), (b, _)| {
            a.to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b))
        });
        Some(out)
    }

    fn genre_rows(&self) -> Option<Arc<GenreRows>> {
        let mut memo = self.browse.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rows) = &memo.rows {
            return Some(rows.clone());
        }
        if memo.counts.is_none() && memo.artists.is_none() && !self.tags_complete() {
            return None;
        }
        let rows =
            self.fold_cached_tags::<GenreRows>(|rows, tags| rows.push(BrowseRow::from(tags)))?;
        let rows = Arc::new(rows);
        memo.rows = Some(rows.clone());
        Some(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Db;

    #[test]
    fn v6_indexes_secondary_genres_without_changing_legacy_groups() {
        let dir = crate::test_dir::TestDir::new("genre-views");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        cache.replace_track_index(&["a".into()]);
        let track = crate::protocol::messages::TrackTags {
            src: "a".into(),
            artist: "Band".into(),
            genre: "Jazz".into(),
            genres: "Jazz; Fusion".into(),
            ..Default::default()
        };
        cache.put_track_tags(&[CachedTags::from(&track)]);
        assert_eq!(cache.legacy_genre_counts().unwrap(), [("Jazz".into(), 1)]);
        assert!(cache.genre_artists("Fusion").unwrap().is_empty());
        assert_eq!(
            cache.genre_counts().unwrap(),
            [("Fusion".into(), 1), ("Jazz".into(), 1)]
        );
        assert_eq!(
            cache.credited_artists(Some("Fusion")).unwrap(),
            [("Band".into(), 1)]
        );
    }

    /// The genre list is kept between reads, and a tag edit must still show.
    #[test]
    fn a_genre_edit_reaches_the_kept_genre_list() {
        let dir = crate::test_dir::TestDir::new("meta-genre-memo");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        cache.replace_track_index(&["/a.mp3".into()]);
        let tagged = |genre: &str| CachedTags {
            src: "/a.mp3".into(),
            genre: genre.into(),
            ..CachedTags::default()
        };
        cache.put_track_tags(&[tagged("Rock")]);
        assert_eq!(cache.genre_counts(), Some(vec![("Rock".into(), 1)]));

        cache.put_track_tags(&[tagged("Rock; Jazz")]);
        assert_eq!(
            cache.genre_counts(),
            Some(vec![("Jazz".into(), 1), ("Rock".into(), 1)])
        );
    }

    #[test]
    fn genre_counts_are_compact_until_a_drill_down_and_reset_on_removal() {
        let cache = crate::metadata_cache::test_support::temp_cache("genre-aggregate");
        cache.reconcile(&[], 1);
        let tracks = ["Rock; rock;Jazz", "rock\0Pop", "Rock", ""]
            .into_iter()
            .enumerate()
            .map(|(i, genre)| CachedTags {
                src: format!("{i}.mp3"),
                genre: genre.into(),
                artist: "Singer".into(),
                album: "Record".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let paths = tracks.iter().map(|t| t.src.clone()).collect::<Vec<_>>();
        cache.replace_track_index(&paths);
        cache.put_track_tags(&tracks[..3]);
        assert_eq!(cache.genre_counts(), None);
        assert_eq!(cache.credited_artists(None), None);
        cache.put_track_tags(&tracks[3..]);
        let expected = vec![
            ("".to_owned(), 1),
            ("Jazz".to_owned(), 1),
            ("Pop".to_owned(), 1),
            ("Rock".to_owned(), 3),
        ];
        assert_eq!(cache.genre_counts().unwrap(), expected);
        assert!(cache.browse.lock().unwrap().rows.is_none());
        assert_eq!(
            cache.credited_artists(Some("rock")).unwrap(),
            [("Singer".into(), 3)]
        );
        assert_eq!(
            cache.credited_albums("Singer").unwrap(),
            [("Singer".into(), "Record".into(), 4)]
        );
        assert_eq!(cache.genre_counts().unwrap(), expected);
        cache.drop_track_tags(&paths[..1]);
        assert_eq!(cache.genre_counts(), None);
        assert_eq!(cache.credited_artists(None), None);
        cache.replace_track_index(&paths[1..]);
        assert_eq!(cache.genre_artists("rock").unwrap(), [("Singer".into(), 2)]);
        assert_eq!(
            cache.genre_counts().unwrap(),
            [("".into(), 1), ("Pop".into(), 1), ("Rock".into(), 2)]
        );
        cache.invalidate();
        assert_eq!(cache.genre_counts(), None);
        assert_eq!(cache.credited_artists(None), None);
    }

    #[test]
    fn counts_survive_reopening_without_retaining_rows_across_libraries() {
        let dir = crate::test_dir::TestDir::new("genre-reopen");
        let open = || {
            let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
            cache.reconcile(&[], 1);
            cache
        };
        let cache = open();
        cache.replace_track_index(&["a".into()]);
        cache.put_track_tags(&[CachedTags {
            src: "a".into(),
            genre: "Jazz".into(),
            ..Default::default()
        }]);
        assert_eq!(cache.genre_counts().unwrap(), [("Jazz".into(), 1)]);
        drop(cache);
        let reopened = open();
        assert_eq!(reopened.genre_counts().unwrap(), [("Jazz".into(), 1)]);
        reopened.invalidate();
        reopened.reconcile(&[], 2);
        reopened.replace_track_index(&["b".into()]);
        assert!(reopened.genre_counts().is_none());
        reopened.put_track_tags(&[CachedTags {
            src: "b".into(),
            genre: "Pop".into(),
            ..Default::default()
        }]);
        assert_eq!(reopened.genre_counts().unwrap(), [("Pop".into(), 1)]);
    }

    #[test]
    fn grouped_credits_keep_guest_counts_spelling_and_album_owners_after_edits() {
        let cache = crate::metadata_cache::test_support::temp_cache("grouped-artists");
        cache.reconcile(&[], 1);
        let mut tags = (0..5)
            .map(|i| CachedTags {
                src: format!("{i}.mp3"),
                artist: "Duo".into(),
                album: "Live".into(),
                album_artist: "Various".into(),
                multi_artist: "Lead\0\u{1}Guest\0\u{1}guest".into(),
                genre: "Rock; rock; Pop".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        tags[3].multi_artist = "Lead\0\u{1}GUEST".into();
        tags[3].genre = "Jazz".into();
        tags[4].album_artist = "Other".into();
        cache.replace_track_index(&tags.iter().map(|t| t.src.clone()).collect::<Vec<_>>());
        cache.put_track_tags(&tags);
        let all = [("Guest".to_owned(), 5), ("Lead".to_owned(), 5)];
        assert_eq!(cache.credited_artists(None).unwrap(), all);
        assert!(cache.browse.lock().unwrap().rows.is_none());
        assert_eq!(cache.credited_artists(None).unwrap(), all);
        assert!(cache.browse.lock().unwrap().rows.is_none());
        assert_eq!(cache.genre_rows().unwrap().groups.len(), 3);
        assert_eq!(cache.credited_artists(None).unwrap(), all);
        assert_eq!(
            cache.credited_artists(Some("rock")).unwrap(),
            [("Guest".into(), 4), ("Lead".into(), 4)]
        );
        assert_eq!(cache.genre_artists("pop").unwrap(), [("Duo".into(), 4)]);
        assert_eq!(
            cache.credited_albums("guest").unwrap(),
            [
                ("Other".into(), "Live".into(), 1),
                ("Various".into(), "Live".into(), 4)
            ]
        );
        assert_eq!(
            cache.credited_albums("Various").unwrap(),
            [("Various".into(), "Live".into(), 4)]
        );
        assert_eq!(
            cache.genre_counts().unwrap(),
            [("Jazz".into(), 1), ("Pop".into(), 4), ("Rock".into(), 4)]
        );
        tags[1].artist = "Solo".into();
        tags[1].multi_artist.clear();
        cache.put_track_tags(&tags[1..2]);
        assert_eq!(
            cache.credited_artists(None).unwrap(),
            [("Guest".into(), 4), ("Lead".into(), 4), ("Solo".into(), 1)]
        );
        assert_eq!(
            cache.genre_artists("rock").unwrap(),
            [("Duo".into(), 3), ("Solo".into(), 1)]
        );
    }
}
