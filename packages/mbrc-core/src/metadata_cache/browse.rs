//! The genre, artist and album lists counted from the cached tags, held in
//! memory once every track's tags are in.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::filter::equals;
use super::{CachedTags, MetadataCache};

/// The part of one track's tags the browse lists are counted from.
pub(super) struct BrowseRow {
    genre: String,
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
            artist: t.artist,
            credited,
            album: t.album,
            album_owner,
        }
    }
}

pub(super) type GenreRows = Vec<BrowseRow>;

impl MetadataCache {
    /// Each genre with its track count, a file counted under every genre it
    /// has, or `None` while some track's tags are not cached yet.
    ///
    /// MusicBee's genre lookup files a track under its first genre only.
    pub fn genre_counts(&self) -> Option<Vec<(String, u32)>> {
        let rows = self.genre_rows()?;
        Some(crate::multi_value::counts(
            rows.iter().map(|r| r.genre.as_str()),
        ))
    }

    /// Each credited artist with its track count, a track counted under every
    /// artist and guest it credits, or `None` while some track's tags are not
    /// cached yet. `genre` narrows it to the tracks filed under that genre.
    ///
    /// MusicBee's artist lookup files a track under its display string, so a
    /// collaboration is a row of its own and no participant's.
    pub fn credited_artists(&self, genre: Option<&str>) -> Option<Vec<(String, u32)>> {
        let rows = self.genre_rows()?;
        let joined: Vec<String> = rows
            .iter()
            .filter(|r| genre.is_none_or(|g| crate::multi_value::holds(&r.genre, g)))
            .map(|r| r.credited.join("\0"))
            .collect();
        Some(crate::multi_value::counts(
            joined.iter().map(String::as_str),
        ))
    }

    /// The albums `artist` is credited on, each filed under its own artist,
    /// with how many of its tracks credit them; `None` while some track's tags
    /// are not cached yet.
    pub fn credited_albums(&self, artist: &str) -> Option<Vec<(String, String, u32)>> {
        let rows = self.genre_rows()?;
        let mut counts: BTreeMap<(String, String), u32> = BTreeMap::new();
        for r in rows.iter().filter(|r| {
            r.credited.iter().any(|n| equals(n, artist)) || equals(&r.album_owner, artist)
        }) {
            *counts
                .entry((r.album_owner.clone(), r.album.clone()))
                .or_default() += 1;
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
        for r in rows
            .iter()
            .filter(|r| crate::multi_value::holds(&r.genre, genre))
        {
            *counts.entry(r.artist.as_str()).or_default() += 1;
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
        let mut memo = self.genre_rows.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rows) = memo.as_ref() {
            return Some(rows.clone());
        }
        if !self.tags_complete() {
            return None;
        }
        let rows: GenreRows = self
            .all_cached_tags()
            .into_iter()
            .map(BrowseRow::from)
            .collect();
        let rows = Arc::new(rows);
        *memo = Some(rows.clone());
        Some(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Db;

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
}
