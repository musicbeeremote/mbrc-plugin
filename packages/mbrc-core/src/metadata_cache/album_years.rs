//! What names an album across the cache, [`album_key`], and the years each
//! album is dated by, derived from its tracks.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::MetadataCache;

/// [`METADATA_CACHE`](crate::store::METADATA_CACHE) key holding the derived album -> years map.
///
/// The key names the stored shape: a map written in another shape is never
/// read, so it counts as missing and the scanner derives it again.
pub(super) const KEY_ALBUM_YEARS: &str = "album_dates.v2";

/// An album's years, derived from its tracks; `None` is undated.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumYears {
    pub year: Option<i32>,
    pub original_year: Option<i32>,
    pub date_added: Option<String>,
}

impl AlbumYears {
    /// Takes one track's years in. Each stays the earliest one seen, because a
    /// reissued track stamped with the reissue year should not redate the record.
    pub fn absorb(&mut self, year: Option<i32>, original_year: Option<i32>, date_added: &str) {
        earliest(&mut self.year, year);
        earliest(&mut self.original_year, original_year);
        if !date_added.is_empty()
            && self
                .date_added
                .as_deref()
                .is_none_or(|old| date_added < old)
        {
            self.date_added = Some(date_added.to_owned());
        }
    }

    /// The original year, else the year, as
    /// [`CachedTags::release_year`](super::CachedTags::release_year).
    pub fn release_year(&self) -> Option<i32> {
        self.original_year.or(self.year)
    }
}

fn earliest(kept: &mut Option<i32>, seen: Option<i32>) {
    if let Some(seen) = seen {
        *kept = Some(kept.map_or(seen, |k| k.min(seen)));
    }
}

/// How an album is named across the cache: by the artist it is filed under.
///
/// The album artist when there is one, else the track artist - the same rule the
/// cover store keys on, so the two agree about what one album is. The two names
/// are joined by a NUL, which no tag holds, so no split of one into the other
/// names the same album.
pub fn album_key(album_artist: &str, artist: &str, album: &str) -> String {
    let filed_under = if album_artist.is_empty() {
        artist
    } else {
        album_artist
    };
    let mut key = filed_under.to_lowercase();
    key.push('\0');
    key.push_str(&album.to_lowercase());
    key
}

impl MetadataCache {
    pub(crate) fn has_album_dates(&self) -> bool {
        self.contains(KEY_ALBUM_YEARS)
    }

    /// Derives each album's years from its own tracks, as
    /// [`AlbumYears::absorb`] folds them. Returns albums dated.
    pub fn rebuild_album_years(&self) -> usize {
        let Some(years) = self.fold_cached_tags::<HashMap<String, AlbumYears>>(|years, tags| {
            if tags.release_year().is_some() || !tags.date_added.is_empty() {
                let key = album_key(&tags.album_artist, &tags.artist, &tags.album);
                years.entry(key).or_default().absorb(
                    tags.year,
                    tags.original_year,
                    &tags.date_added,
                );
            }
        }) else {
            return 0;
        };
        let dated = years.len();
        self.put(KEY_ALBUM_YEARS, &years);
        dated
    }

    /// The derived album -> years map, empty until it has been built.
    pub fn album_years(&self) -> HashMap<String, AlbumYears> {
        self.get(KEY_ALBUM_YEARS).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_cache::CachedTags;
    use crate::metadata_cache::test_support::*;

    /// One album is one album however its tracks spell the artist, and however
    /// the album artist tag is filled in.
    #[test]
    fn an_album_key_is_the_artist_it_is_filed_under() {
        assert_eq!(
            album_key("Bob Mould", "Bob Mould", "Silver Age"),
            album_key("BOB MOULD", "x", "SILVER AGE")
        );
        // No album artist: the track artist files it.
        assert_eq!(
            album_key("", "Bob Mould", "Silver Age"),
            album_key("Bob Mould", "", "Silver Age")
        );
        assert_ne!(
            album_key("Queen", "Queen", "Live"),
            album_key("AC/DC", "AC/DC", "Live")
        );
    }

    #[test]
    fn a_space_moved_between_artist_and_album_names_another_album() {
        assert_ne!(
            album_key("Sonic Youth", "", "Goo"),
            album_key("Sonic", "", "Youth Goo")
        );
    }

    /// An album takes the earliest year its tracks carry: one track stamped with
    /// a reissue year must not redate the record.
    #[test]
    fn partial_imports_keep_the_first_known_disc_date_even_without_a_year() {
        let disc = |n, date: &str| CachedTags {
            disc_no: n,
            date_added: date.into(),
            ..track(&format!("/{n}.mp3"), "Song", 0)
        };
        let cache = sorted_cache(
            "disc-dates",
            &[
                disc(2, "2025-03-01T00:00:00Z"),
                disc(1, "2022-01-03T00:00:00Z"),
                disc(3, ""),
            ],
        );
        cache.rebuild_album_years();
        let dates = cache.album_years();
        assert_eq!(
            dates[&album_key("Artist", "Artist", "Album")]
                .date_added
                .as_deref(),
            Some("2022-01-03T00:00:00Z")
        );
    }

    #[test]
    fn an_album_is_dated_by_the_earliest_year_its_tracks_carry() {
        let cache = sorted_cache(
            "years",
            &[
                track("/a.mp3", "A", 2012),
                track("/b.mp3", "B", 2020),
                // Undated tracks say nothing rather than dating the album to 0.
                track("/c.mp3", "C", 0),
            ],
        );
        let dated = cache.rebuild_album_years();

        assert_eq!(dated, 1);
        assert_eq!(
            cache
                .album_years()
                .get(&album_key("Artist", "Artist", "Album")),
            Some(&AlbumYears {
                year: Some(2012),
                original_year: None,
                date_added: None
            })
        );
    }

    /// A remaster tagged from MusicBrainz stamps every track with the reissue
    /// year, so the first release is dated by the original year alone.
    #[test]
    fn an_album_keeps_its_original_year_beside_its_year() {
        let remaster = |src: &str, original_year: i32| CachedTags {
            original_year: (original_year > 0).then_some(original_year),
            ..track(src, src, 2017)
        };
        let cache = sorted_cache(
            "original-years",
            &[
                remaster("/a.mp3", 1999),
                remaster("/b.mp3", 1998),
                remaster("/c.mp3", 0),
            ],
        );
        cache.rebuild_album_years();

        assert_eq!(
            cache
                .album_years()
                .get(&album_key("Artist", "Artist", "Album")),
            Some(&AlbumYears {
                year: Some(2017),
                original_year: Some(1998),
                date_added: None
            })
        );
    }

    /// A track with only an original year still dates its album by it.
    #[test]
    fn an_album_with_only_original_years_is_dated() {
        let cache = sorted_cache(
            "original-only",
            &[CachedTags {
                original_year: Some(1971),
                ..track("/a.mp3", "A", 0)
            }],
        );
        assert_eq!(cache.rebuild_album_years(), 1);
        assert_eq!(
            cache
                .album_years()
                .get(&album_key("Artist", "Artist", "Album"))
                .map(|y| (y.year, y.original_year)),
            Some((None, Some(1971)))
        );
    }

    #[test]
    fn unreadable_rows_do_not_publish_partial_album_years_or_genre_counts() {
        let cache = sorted_cache(
            "malformed-tag",
            &[track("a", "A", 2000), track("b", "B", 1995)],
        );
        assert_eq!(cache.rebuild_album_years(), 1);
        let original = cache.album_years();
        cache.db.write(redb::Durability::Immediate, |txn| {
            let mut tags = txn.open_table(crate::store::TRACK_TAGS)?;
            tags.insert("b", &[0xc1][..])?;
            Ok(())
        });
        assert_eq!(cache.rebuild_album_years(), 0);
        assert_eq!(cache.album_years(), original);
        assert_eq!(cache.genre_counts(), None);
    }
}
