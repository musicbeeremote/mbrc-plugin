//! V6 library domain: browse the library as paginated lists.
//!
//! Unifies V4's separate flat-browse and hierarchical-nav ops into one op per
//! level with an optional filter (#118's "one canonical list + parameter"):
//!
//! - `library_artists { genre? }` - all artists, or a genre's artists
//! - `library_albums { artist? }` - all albums, or an artist's albums
//! - `library_tracks { album?, artist? }` - all tracks, or one album's
//!
//! Each also takes `query`, a substring filter over the names that level shows,
//! and `sort`/`order`. A filter is a parameter rather than an op of its own so
//! that searching and sorting compose with browsing instead of duplicating it.
//!
//! Plus `library_genres`, `library_artist_images`, `library_radio`, `library_play_all`,
//! `library_changes` (see [`super::library_sync`]), and
//! `library_queue { genre?, artist?, album?, query?, mode, play?, shuffle? }`,
//! which queues what those same filters would list. It exists for a client that
//! holds only a page of the library and so cannot name the paths itself.
//!
//! Every list but `library_changes` is a V6 `Page` (`{ total, offset, items }`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use mbrc_wire::v6::ErrorCode;

use super::{
    Ctx, Empty, OpResult, V6Error, host_error, opt_bool, opt_str, page_args, paged, reply, track,
};
use crate::cover::artists::ArtistImages;
use crate::cover::artists::Picture;
use crate::cover::store::CoverStore;
use crate::metadata_cache::{
    AlbumYears, CachedTags, MetadataCache, SortField, TrackFilter, album_key, collate, relevance,
};
use crate::protocol::messages::{AlbumData, ArtistData, Page, Track};
use crate::providers::prelude::*;
use crate::server::shared_handlers::{
    KEY_BROWSE_ALBUMS, KEY_BROWSE_GENRES, artist_data, genre_data, key_browse_artists,
};

/// The op names this domain serves (advertised in the handshake capabilities).
pub const OPS: &[&str] = &[
    "library_genres",
    "library_artists",
    "library_artist_images",
    "library_albums",
    "library_tracks",
    "library_folder",
    "library_folder_queue",
    "library_radio",
    "library_play_all",
    "library_queue",
    "library_changes",
];

/// Dispatch a `library_*` op. `None` if `op` is not in this domain.
pub fn dispatch(op: &str, data: &Value, ctx: &Ctx) -> Option<OpResult> {
    let Ctx {
        providers: p,
        cover_store,
        metadata_cache,
        ..
    } = *ctx;
    Some(match op {
        "library_genres" => genres(data, p, metadata_cache),
        "library_artists" => artists(data, p, cover_store, metadata_cache),
        "library_artist_images" => artist_images(data, cover_store),
        "library_albums" => albums(data, p, cover_store, metadata_cache),
        "library_tracks" => tracks(data, p, cover_store, metadata_cache),
        "library_folder" => super::folders::browse(data, cover_store, metadata_cache),
        "library_radio" => radio(data, p),
        "library_play_all" => play_all(data, ctx),
        "library_changes" => super::library_sync::changes(data, p, cover_store, metadata_cache),
        _ => return None,
    })
}

fn genres(data: &Value, p: &dyn Providers, cache: Option<&MetadataCache>) -> OpResult {
    let (offset, limit) = page_args(data)?;
    let mut all = match cache.and_then(MetadataCache::genre_counts) {
        Some(counts) => genre_data(counts),
        None => flat_list(cache, KEY_BROWSE_GENRES, || p.browse_genres())?,
    };
    let needle = needle(data)?;
    if let Some(n) = &needle {
        all.retain(|g| contains(&g.genre, n));
    }
    sort_by_name(data, &mut all, |g| &g.genre)?;
    if let Some(n) = &needle {
        rank_by_relevance(&mut all, n, |g| &g.genre);
    }
    let total = all.len();
    let items = slice(all, offset, limit)
        .into_iter()
        .map(|g| GenreRow {
            genre: g.genre,
            count: g.count,
        })
        .collect();
    paged(total, offset, items)
}

#[derive(Serialize)]
struct GenreRow {
    genre: String,
    count: i32,
}

/// An artist row, with the artist's picture when the store has one.
#[derive(Serialize)]
struct ArtistRow {
    artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<i32>,
    #[serde(flatten)]
    picture: Option<Picture>,
}

#[derive(Serialize)]
struct ArtistImagesReply {
    artists: Vec<ArtistRow>,
    enabled: bool,
}

/// An album row: `cover_hash` when cached, each year only when known.
#[derive(Serialize)]
struct AlbumRow {
    album: String,
    artist: String,
    count: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    cover_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_year: Option<i32>,
}

#[derive(Serialize)]
struct RadioRow {
    name: String,
    url: String,
}

/// The reply to a queueing op that resolves a scope: how many tracks it queued.
#[derive(Serialize)]
pub(super) struct Queued {
    pub count: usize,
}

fn artists(
    data: &Value,
    p: &dyn Providers,
    store: Option<&CoverStore>,
    cache: Option<&MetadataCache>,
) -> OpResult {
    let (offset, limit) = page_args(data)?;
    let genre = opt_str(data, "genre")?;
    let album_artists = opt_bool(data, "album_artists")?.unwrap_or(false);
    // Each artist and guest a track credits is a row of its own (#139); the
    // host's lookup answers until every track's tags are cached.
    let credited = match album_artists {
        true => None,
        false => cache.and_then(|c| c.credited_artists(genre)),
    };
    let mut all: Vec<ArtistData> = match (credited, genre) {
        (Some(counts), _) => artist_data(counts),
        (None, Some(genre)) => p.genre_artists(genre).map_err(host_error)?,
        (None, None) => flat_list(cache, &key_browse_artists(album_artists), || {
            p.browse_artists(album_artists)
        })?,
    };
    let needle = needle(data)?;
    if let Some(n) = &needle {
        all.retain(|a| contains(&a.artist, n));
    }
    sort_by_name(data, &mut all, |a| &a.artist)?;
    if let Some(n) = &needle {
        rank_by_relevance(&mut all, n, |a| &a.artist);
    }
    let total = all.len();
    let images = store.map(CoverStore::artists);
    let items = slice(all, offset, limit)
        .into_iter()
        .map(|a| ArtistRow {
            picture: images.and_then(|images| images.picture(&a.artist)),
            artist: a.artist,
            count: Some(a.count),
        })
        .collect();
    paged(total, offset, items)
}

/// The most artists one `library_artist_images` request may name.
const MAX_ARTIST_IMAGES: usize = 500;

/// The stored pictures for `artists`, queueing the rest for the fetcher (#116).
///
/// Answers from the store at once; a picture that lands later is announced
/// with `library_artist_image_updated`. `enabled` tells a client whether
/// waiting for one makes sense at all: downloading is on and the disk budget
/// has room.
fn artist_images(data: &Value, store: Option<&CoverStore>) -> OpResult {
    let names = super::req_str_array(data, "artists")?;
    if names.len() > MAX_ARTIST_IMAGES {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "artists",
            format!("at most {MAX_ARTIST_IMAGES} artists per request"),
        ));
    }
    let images = store.map(CoverStore::artists);
    let artists = names
        .iter()
        .map(|name| {
            let picture = images.and_then(|images| images.picture(name));
            if let Some(images) = images
                && picture.is_none()
            {
                images.request(name);
            }
            ArtistRow {
                artist: name.to_string(),
                count: None,
                picture,
            }
        })
        .collect();
    reply(&ArtistImagesReply {
        artists,
        enabled: images.is_some_and(ArtistImages::is_accepting),
    })
}

fn albums(
    data: &Value,
    p: &dyn Providers,
    store: Option<&CoverStore>,
    cache: Option<&MetadataCache>,
) -> OpResult {
    let (offset, limit) = page_args(data)?;
    let all: Vec<AlbumData> = match opt_str(data, "artist")? {
        Some(artist) => {
            let mut own = match p.artist_albums(artist).map_err(host_error)? {
                found if found.is_empty() => albums_the_tags_name(cache, artist),
                found => found,
            };
            own.extend(appearances(cache, artist, &own));
            own
        }
        None => match cache.and_then(MetadataCache::album_counts) {
            Some(rows) => rows
                .into_iter()
                .map(|(artist, album, count)| AlbumData {
                    artist,
                    album,
                    count: count as i32,
                })
                .collect(),
            None => flat_list(cache, KEY_BROWSE_ALBUMS, || p.browse_albums())?,
        },
    };

    // Derived from the tracks' own tags, since the album lookup carries no year.
    let years = cache.map(MetadataCache::album_years).unwrap_or_default();
    let all: Vec<(AlbumData, AlbumYears)> = all
        .into_iter()
        .map(|al| {
            let dated = years
                .get(&album_key(&al.artist, &al.artist, &al.album))
                .cloned()
                .unwrap_or_default();
            (al, dated)
        })
        .collect();

    albums_page(data, offset, limit, all, |al| {
        track::album_cover_hash(store, &al.artist, &al.album)
    })
}

pub(super) fn albums_page(
    data: &Value,
    offset: i64,
    limit: i64,
    mut all: Vec<(AlbumData, AlbumYears)>,
    cover: impl Fn(&AlbumData) -> Option<String>,
) -> OpResult {
    let needle = needle(data)?;
    if let Some(n) = &needle {
        all.retain(|(al, _)| contains(&al.album, n) || contains(&al.artist, n));
    }
    let desc = descending(data)?;
    match opt_str(data, "sort")? {
        None => {
            if let Some(n) = &needle {
                all.sort_by_key(|(al, _)| relevance(&al.album, n).min(relevance(&al.artist, n)));
            }
        }
        Some(
            sort @ ("name" | "artist" | "year" | "original_year" | "artist_year" | "date_added"),
        ) => {
            all.sort_by(|a, b| compare_albums(a, b, sort, desc));
        }
        Some(other) => {
            return Err(V6Error::field(
                ErrorCode::InvalidField,
                "sort",
                format!("unknown sort field: {other}"),
            ));
        }
    }
    let total = all.len();
    let items = slice(all, offset, limit)
        .into_iter()
        .map(|(al, dated)| AlbumRow {
            cover_hash: cover(&al),
            album: al.album,
            artist: al.artist,
            count: al.count,
            year: dated.year,
            original_year: dated.original_year,
        })
        .collect();
    paged(total, offset, items)
}

fn dated_order<T: Ord>(a: Option<T>, b: Option<T>, desc: bool) -> Ordering {
    match (a, b) {
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) if desc => b.cmp(&a),
        (a, b) => a.cmp(&b),
    }
}

fn compare_albums(
    (a, x): &(AlbumData, AlbumYears),
    (b, y): &(AlbumData, AlbumYears),
    sort: &str,
    desc: bool,
) -> Ordering {
    let artist = || {
        collate(&a.artist)
            .cmp(&collate(&b.artist))
            .then_with(|| a.artist.cmp(&b.artist))
    };
    let title = || {
        collate(&a.album)
            .cmp(&collate(&b.album))
            .then_with(|| a.album.cmp(&b.album))
    };
    let directed = |order: Ordering| if desc { order.reverse() } else { order };
    match sort {
        "artist" => directed(artist()),
        "name" => directed(title()),
        "artist_year" => artist().then_with(|| dated_order(x.year, y.year, desc)),
        "year" => dated_order(x.year, y.year, desc),
        "original_year" => dated_order(x.release_year(), y.release_year(), desc)
            .then_with(|| dated_order(x.year, y.year, desc)),
        "date_added" => dated_order(x.date_added.as_ref(), y.date_added.as_ref(), desc),
        _ => Ordering::Equal,
    }
    .then_with(title)
    .then_with(artist)
}

/// One named album's tracks, ordered and sliced to the page.
///
/// The artist chooses which record is meant when several share a title, by the
/// same rule the queue uses, so a list and what it queues agree. The walk
/// carries no year, rating or date, so a sort reads the tracks' own tags.
#[allow(clippy::too_many_arguments)]
fn album_page(
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    album: &str,
    artist: Option<&str>,
    needle: &Option<String>,
    sort: Option<SortField>,
    descending: bool,
    offset: i64,
    limit: i64,
) -> Result<(usize, Vec<String>), V6Error> {
    let walk = p.album_tracks(album).map_err(host_error)?;
    let chooses = chooses_between_albums(&walk, artist);
    let tracks: Vec<CachedTags> = one_album(walk.iter(), chooses)
        .into_iter()
        .filter(|t| match needle {
            Some(n) => contains(&t.title, n) || contains(&t.artist, n),
            None => true,
        })
        .map(CachedTags::from)
        .collect();
    provider_page(p, cache, tracks, sort, descending, offset, limit)
}

fn provider_page(
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    mut tracks: Vec<CachedTags>,
    sort: Option<SortField>,
    descending: bool,
    offset: i64,
    limit: i64,
) -> Result<(usize, Vec<String>), V6Error> {
    if let Some(field) = sort {
        if field.needs_full_tags() || matches!(field, SortField::Album) {
            let paths: Vec<String> = tracks.iter().map(|t| t.src.clone()).collect();
            let mut tagged = track::tags_by_path(p, cache, &paths)?;
            for thin in &mut tracks {
                if let Some(whole) = tagged.remove(&thin.src) {
                    *thin = whole;
                }
            }
        }
        tracks.sort_by(|a, b| field.compare(a, b));
        if descending {
            tracks.reverse();
        }
    }
    let paths: Vec<String> = tracks.into_iter().map(|t| t.src).collect();
    let total = paths.len();
    Ok((total, slice(paths, offset, limit)))
}

fn tracks(
    data: &Value,
    p: &dyn Providers,
    store: Option<&CoverStore>,
    cache: Option<&MetadataCache>,
) -> OpResult {
    let (offset, limit) = page_args(data)?;
    let needle = needle(data)?;
    let sort = sort_field(data)?;
    let descending = descending(data)?;
    // Resolve the scope's ordered paths, sliced to the page.
    let (total, page_paths): (usize, Vec<String>) = match opt_str(data, "album")? {
        Some(album) => album_page(
            p,
            cache,
            album,
            opt_str(data, "artist")?,
            &needle,
            sort,
            descending,
            offset,
            limit,
        )?,
        None => unalbumed_page(data, p, cache, &needle, sort, descending, offset, limit)?,
    };
    // The cache answers what it holds; one host batch reads the rest.
    let tags = track::tags_by_path(p, cache, &page_paths)?;
    let covers = track::Covers::new(store, p);
    let items = page_paths
        .iter()
        .filter_map(|path| tags.get(path))
        .map(|t| track::Track::cached(t, covers.cached(t)))
        .collect();
    paged(total, offset, items)
}

/// The tracks of a level that named no album, sliced to the page.
///
/// A query is answered from tag content, which the ordinal index says nothing
/// about, so this is the one browse path that scans. An artist or a genre
/// narrows the same way: naming one and being handed the whole library is a
/// wrong answer rather than a missing filter. Naming none of them is the
/// library itself, which the ordinal index pages without reading a tag.
#[expect(
    clippy::too_many_arguments,
    reason = "the page and the scope it slices"
)]
fn unalbumed_page(
    data: &Value,
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    needle: &Option<String>,
    sort: Option<SortField>,
    descending: bool,
    offset: i64,
    limit: i64,
) -> Result<(usize, Vec<String>), V6Error> {
    let scope = TrackFilter {
        query: needle.as_deref(),
        artist: opt_str(data, "artist")?,
        album: None,
        genre: opt_str(data, "genre")?,
    };
    if let Some(genre) = scope.genre
        && !cache.is_some_and(MetadataCache::tags_complete)
    {
        let tracks = genre_scope_tracks(p, cache, genre, &scope)?;
        let rows = tracks.iter().map(CachedTags::from).collect();
        return provider_page(p, cache, rows, sort, descending, offset, limit);
    }
    let narrowed = scope.query.is_some() || scope.artist.is_some() || scope.genre.is_some();

    Ok(match (narrowed, cache) {
        (true, Some(c)) if c.track_count() > 0 => {
            let paths = c.track_paths_where(&scope, sort, descending);
            let total = paths.len();
            (total, slice(paths, offset, limit))
        }
        (false, Some(c)) if sort.is_some() && sorted_ready(c, sort) => {
            let field = sort.unwrap_or(SortField::Title);
            (
                c.track_count() as usize,
                c.sorted_track_page(field, offset as i32, limit as i32, descending),
            )
        }
        (false, Some(c)) if c.track_count() > 0 => (
            c.track_count() as usize,
            c.track_page_paths(offset as i32, limit as i32),
        ),
        // Cold cache: the path list, filtered on the path itself since no tags
        // are cached to match against yet.
        _ => {
            let mut paths = p.track_paths().map_err(host_error)?;
            if let Some(n) = needle {
                paths.retain(|path| contains(path, n));
            }
            let total = paths.len();
            (total, slice(paths, offset, limit))
        }
    })
}

/// The albums an artist's tracks name, for an artist the host reports none
/// for, each under the artist it is filed under.
///
/// A track tagged with no artist and no album belongs to a group MusicBee's
/// album enumeration does not report, which leaves the artist in the list and
/// impossible to open: every album is somewhere, so an artist with tracks and
/// no albums is a hole rather than an answer. The cached tags say what the host
/// will not.
fn albums_the_tags_name(cache: Option<&MetadataCache>, artist: &str) -> Vec<AlbumData> {
    let Some(cache) = cache else {
        return Vec::new();
    };
    let filter = TrackFilter {
        artist: Some(artist),
        ..Default::default()
    };

    let mut counts: BTreeMap<(String, String), i32> = BTreeMap::new();
    for path in cache.track_paths_where(&filter, None, false) {
        let Some(tags) = cache.track_tags(&path) else {
            continue;
        };
        let owner = if tags.album_artist.is_empty() {
            &tags.artist
        } else {
            &tags.album_artist
        };
        // Another artist's record opens as theirs: its cover and track list.
        let filed_under = if owner.eq_ignore_ascii_case(artist) {
            artist.to_string()
        } else {
            owner.clone()
        };
        *counts.entry((filed_under, tags.album)).or_default() += 1;
    }

    counts
        .into_iter()
        .map(|((artist, album), count)| AlbumData {
            album,
            artist,
            count,
        })
        .collect()
}

fn radio(data: &Value, p: &dyn Providers) -> OpResult {
    let (offset, limit) = page_args(data)?;
    let all = p.radio_stations().map_err(host_error)?;
    let total = all.len();
    let items = slice(all, offset, limit)
        .into_iter()
        .map(|r| RadioRow {
            name: r.name,
            url: r.url,
        })
        .collect();
    paged(total, offset, items)
}

/// Queues every track the given filters select, in browse order.
///
/// Replies the number queued rather than the paths: the caller named a scope
/// precisely so it would not have to handle the list. Banned tracks stay out,
/// as MusicBee's own lists leave them out.
pub(super) fn queue(data: &Value, request: QueueRequest, ctx: &Ctx) -> OpResult {
    let p = ctx.providers;
    let mut paths = scope_paths(data, p, ctx.metadata_cache)?;
    if !paths.is_empty() {
        let excluded: HashSet<String> = p
            .excluded_paths()
            .map_err(host_error)?
            .into_iter()
            .collect();
        paths.retain(|path| !excluded.contains(path));
    }
    request.queue(ctx, paths)
}

pub(super) struct QueueRequest<'d> {
    pub(super) intent: crate::queue::QueueIntent<'d>,
    shuffle: bool,
}

impl<'d> QueueRequest<'d> {
    pub(super) fn parse(data: &'d Value) -> Result<Self, V6Error> {
        Ok(Self {
            intent: super::request::placement(data)?,
            shuffle: opt_bool(data, "shuffled")?.unwrap_or(false),
        })
    }

    /// Queues `paths`, replying the number queued.
    pub(super) fn queue(&self, ctx: &Ctx, paths: Vec<String>) -> OpResult {
        self.queue_if(ctx, paths, || true)
    }

    pub(super) fn queue_if(
        &self,
        ctx: &Ctx,
        mut paths: Vec<String>,
        current: impl FnOnce() -> bool,
    ) -> OpResult {
        if self.shuffle {
            shuffle(&mut paths);
        }
        let plan = match self.intent.bind(paths) {
            Ok(plan) => plan,
            Err(crate::queue::SelectionError::Empty) => return reply(&Queued { count: 0 }),
            Err(error) => return Err(super::request::selection_error(error)),
        };
        let count = plan.count();
        crate::nowplaying::NowPlayingCache::edit_queue_if(ctx.now_playing, current, || {
            ctx.providers.queue(plan)
        })
        .ok_or_else(super::folders::stale)?
        .map_err(host_error)?;
        reply(&Queued { count })
    }
}

/// Shuffles the selection in place, Fisher-Yates.
///
/// Shuffling what was selected, rather than turning the player's shuffle mode
/// on: "shuffle this artist" is a statement about the order these tracks go in,
/// not a request to change a setting that outlives them.
fn shuffle(paths: &mut [String]) {
    if paths.len() < 2 {
        return;
    }
    let mut bytes = vec![0u8; paths.len() * 4];
    if getrandom::fill(&mut bytes).is_err() {
        return;
    }
    for i in (1..paths.len()).rev() {
        let chunk = &bytes[i * 4..i * 4 + 4];
        let r = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize;
        paths.swap(i, r % (i + 1));
    }
}

/// The paths a scope selects, in browse order.
///
/// A named artist, album or genre goes through the provider until every
/// track's tags are cached: an index filled by browsing would queue only the
/// albums already visited and call that the artist. Once it is complete, an
/// artist or genre is answered from the tags, which file a track under each
/// name it credits (#139) and each genre it has (#228).
pub(super) fn scope_paths(
    data: &Value,
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
) -> Result<Vec<String>, V6Error> {
    let needle = needle(data)?;
    let filter = TrackFilter {
        query: needle.as_deref(),
        artist: opt_str(data, "artist")?,
        album: opt_str(data, "album")?,
        genre: opt_str(data, "genre")?,
    };

    let by_tags = filter.album.is_none() && (filter.genre.is_some() || filter.artist.is_some());
    if let Some(c) = cache
        && by_tags
        && c.tags_complete()
    {
        return Ok(c.track_paths_where(&filter, None, false));
    }
    if filter.artist.is_some() || filter.album.is_some() || filter.genre.is_some() {
        return cold_scope_paths(&filter, p, cache);
    }
    if let Some(c) = cache
        && c.track_count() > 0
    {
        return Ok(c.track_paths_where(&filter, None, false));
    }
    cold_scope_paths(&filter, p, cache)
}

fn genre_scope_tracks(
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    genre: &str,
    filter: &TrackFilter<'_>,
) -> Result<Vec<Track>, V6Error> {
    let mut tracks = p.genre_tracks(genre).map_err(host_error)?;
    let remaining = TrackFilter {
        genre: None,
        ..*filter
    };
    if remaining.artist.is_some() {
        let mut selected = Vec::new();
        for batch in tracks.chunks(256) {
            let paths: Vec<_> = batch.iter().map(|t| t.src.clone()).collect();
            let tags = track::tags_by_path(p, cache, &paths)?;
            for row in batch {
                let matches = tags.get(&row.src).map_or_else(
                    || remaining.admits_tags(&CachedTags::from(row)),
                    |full| remaining.admits_tags(full),
                );
                if matches {
                    selected.push(row.clone());
                }
            }
        }
        return Ok(selected);
    }
    tracks.retain(|track| admits(filter, track));
    Ok(tracks)
}

/// A scope resolved through the provider's own navigation, narrowest first.
///
/// A genre is asked of the library directly rather than walked artist by
/// artist: `album_tracks` leaves the genre field empty, so a walk cannot tell
/// an artist's tracks in this genre from their tracks in another.
fn cold_scope_paths(
    filter: &TrackFilter<'_>,
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
) -> Result<Vec<String>, V6Error> {
    if let Some(album) = filter.album {
        let tracks = p.album_tracks(album).map_err(host_error)?;
        return Ok(album_scope_paths(filter, tracks));
    }

    if let Some(genre) = filter.genre {
        return Ok(genre_scope_tracks(p, cache, genre, filter)?
            .into_iter()
            .map(|track| track.src)
            .collect());
    }

    let albums: Vec<String> = match filter.artist {
        Some(artist) => p
            .artist_albums(artist)
            .map_err(host_error)?
            .into_iter()
            .map(|a| a.album)
            .collect(),
        None => {
            let mut paths = p.track_paths().map_err(host_error)?;
            if let Some(q) = filter.query {
                paths.retain(|path| contains(path, q));
            }
            return Ok(paths);
        }
    };

    let mut paths = Vec::new();
    for album in albums {
        for track in p.album_tracks(&album).map_err(host_error)? {
            if admits(filter, &track) {
                paths.push(track.src);
            }
        }
    }
    Ok(paths)
}

fn owned_by(track: &Track, artist: &str) -> bool {
    let owner = if track.album_artist.is_empty() {
        &track.artist
    } else {
        &track.album_artist
    };
    owner.eq_ignore_ascii_case(artist)
        || ((!owner.is_ascii() || !artist.is_ascii())
            && owner.to_lowercase() == artist.to_lowercase())
}

/// The artist that chooses between the albums an album walk returned.
///
/// A title is shared often enough that a walk can hold several records; the
/// artist says which is meant. When it files none of them the walk is one album
/// and the artist is merely where the reader came from - a record credited to
/// "A & B", or to "Various Artists", is still that record when reached through
/// A, so it must not be trimmed to the tracks bearing A's name.
fn chooses_between_albums<'a>(tracks: &[Track], artist: Option<&'a str>) -> Option<&'a str> {
    let artist = artist?;
    tracks.iter().any(|t| owned_by(t, artist)).then_some(artist)
}

/// Narrows an album walk to the one record the scope means.
fn one_album<'a>(
    tracks: impl IntoIterator<Item = &'a Track>,
    artist: Option<&str>,
) -> Vec<&'a Track> {
    tracks
        .into_iter()
        .filter(|t| artist.is_none_or(|a| owned_by(t, a)))
        .collect()
}

/// The tracks of one named album.
fn album_scope_paths(filter: &TrackFilter<'_>, tracks: Vec<Track>) -> Vec<String> {
    let chooses = chooses_between_albums(&tracks, filter.artist);
    one_album(tracks.iter(), chooses)
        .into_iter()
        .filter(|t| {
            filter
                .query
                .is_none_or(|q| contains(&t.title, q) || contains(&t.artist, q))
        })
        .map(|t| t.src.clone())
        .collect()
}

/// Whether a track from an album walk belongs to the scope.
///
/// The genre is not among the tests. Tracks reach here from `album_tracks`,
/// which reports no genre, so comparing one rejects everything - and a genre
/// only reaches here alongside an artist or an album, which the reader named and
/// which already says more than the genre they browsed through did.
fn admits(filter: &TrackFilter<'_>, track: &Track) -> bool {
    // Either credit, since which one names the artist list depends on the
    // album-artists setting.
    filter.artist.is_none_or(|a| {
        track.artist.eq_ignore_ascii_case(a) || track.album_artist.eq_ignore_ascii_case(a)
    }) && filter
        .query
        .is_none_or(|q| contains(&track.title, q) || contains(&track.artist, q))
}

fn play_all(data: &Value, ctx: &Ctx) -> OpResult {
    let shuffle = opt_bool(data, "shuffled")?.unwrap_or(false);
    ctx.edit_queue(|| ctx.providers.play_all(shuffle))?;
    reply(&Empty {})
}

/// Applies the one order a name list has, when asked for.
fn sort_by_name<T>(
    data: &Value,
    all: &mut [T],
    name: impl Fn(&T) -> &str + Copy,
) -> Result<(), V6Error> {
    match opt_str(data, "sort")? {
        None => Ok(()),
        Some("name") => {
            sort_names(all, descending(data)?, name);
            Ok(())
        }
        Some(other) => Err(V6Error::field(
            ErrorCode::InvalidField,
            "sort",
            format!("unknown sort field: {other}"),
        )),
    }
}

/// Sorts by a name the way a reader files it: case-folded, article dropped.
fn sort_names<T>(all: &mut [T], descending: bool, name: impl Fn(&T) -> &str + Copy) {
    all.sort_by_key(|entry| collate(name(entry)));
    if descending {
        all.reverse();
    }
}

/// Whether a sort order is built and covers the whole library.
///
/// A half-built order would page a client through a fraction of the library and
/// call it the whole thing, so browse order is the honest answer until it is
/// complete.
fn sorted_ready(cache: &MetadataCache, sort: Option<SortField>) -> bool {
    let Some(field) = sort else { return false };
    let total = cache.track_count();
    total > 0 && cache.sorted_track_count(field) == total
}

/// The `sort` parameter, or nothing when the caller did not ask for an order.
pub(super) fn sort_field(data: &Value) -> Result<Option<SortField>, V6Error> {
    let Some(raw) = opt_str(data, "sort")? else {
        return Ok(None);
    };
    SortField::parse(raw).map(Some).ok_or_else(|| {
        V6Error::field(
            ErrorCode::InvalidField,
            "sort",
            format!("unknown sort field: {raw}"),
        )
    })
}

/// Whether `direction` asks for descending. Absent is ascending.
pub(super) fn descending(data: &Value) -> Result<bool, V6Error> {
    match opt_str(data, "direction")? {
        None | Some("asc") => Ok(false),
        Some("desc") => Ok(true),
        Some(other) => Err(V6Error::field(
            ErrorCode::InvalidField,
            "direction",
            format!("unknown direction: {other}"),
        )),
    }
}

// ── helpers ─────────────────────────────────────────────────────────────────

/// The `query` parameter, lowercased once for the whole op. A blank query is
/// no query: a search box that has been typed into and cleared must not read as
/// a filter that matches nothing.
pub(super) fn needle(data: &Value) -> Result<Option<String>, V6Error> {
    Ok(opt_str(data, "query")?
        .map(|q| q.trim().to_lowercase())
        .filter(|q| !q.is_empty()))
}

/// Case-insensitive substring test against an already-lowercased needle.
pub(super) fn contains(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(needle)
}

/// Orders a searched list by how well each name answers it, keeping the order
/// the level asked for as the tiebreak within each band.
fn rank_by_relevance<T>(all: &mut [T], needle: &str, name: impl Fn(&T) -> &str + Copy) {
    all.sort_by_key(|entry| relevance(name(entry), needle));
}

pub(super) use crate::protocol::messages::slice;

/// Other artists' records `artist` is credited on, which MusicBee's album
/// lookup cannot report: it files a track under its display string only.
///
/// Each is filed under its own artist, so its cover and track list are the
/// record's. The artist's own albums stay the host's answer; the tags only add
/// what it has no way to know.
fn appearances(cache: Option<&MetadataCache>, artist: &str, own: &[AlbumData]) -> Vec<AlbumData> {
    let Some(found) = cache.and_then(|c| c.credited_albums(artist)) else {
        return Vec::new();
    };
    let listed = |owner: &str, album: &str| {
        own.iter()
            .any(|al| al.album.eq_ignore_ascii_case(album) && al.artist.eq_ignore_ascii_case(owner))
    };
    found
        .into_iter()
        .filter(|(owner, album, _)| !owner.eq_ignore_ascii_case(artist) && !listed(owner, album))
        .map(|(owner, album, count)| AlbumData {
            album,
            artist: owner,
            count: i32::try_from(count).unwrap_or(i32::MAX),
        })
        .collect()
}

/// Read a flat browse list: reuse the cached full `Page<T>` (the V4 reconcile
/// prewarms these under the same keys), else fetch it from the provider and cache
/// it. Returns the full `Vec<T>`; the caller slices to the page.
fn flat_list<T, F>(cache: Option<&MetadataCache>, key: &str, fetch: F) -> Result<Vec<T>, V6Error>
where
    T: Serialize + DeserializeOwned + Default,
    F: FnOnce() -> crate::providers::HostResult<Vec<T>>,
{
    if let Some(c) = cache
        && let Some(page) = c.get::<Page<T>>(key)
    {
        return Ok(page.data);
    }
    let page = Page::of(fetch().map_err(host_error)?, 0, 0);
    if let Some(c) = cache {
        c.put(key, &page);
    }
    Ok(page.data)
}

#[cfg(test)]
mod tests {
    use super::super::dispatch;
    use serde_json::json;

    use super::*;
    use crate::protocol::messages::{GenreData, RadioStation, Track, TrackTags};
    use crate::providers::MockProviders;
    use mbrc_wire::v6::ErrorCode;

    fn genre(name: &str) -> GenreData {
        GenreData {
            genre: name.into(),
            count: 1,
        }
    }

    #[test]
    fn genres_paginate_and_return_page_envelope() {
        let m = MockProviders {
            browse_genres: Page {
                total: 3,
                offset: 0,
                limit: 0,
                data: vec![genre("Rock"), genre("Jazz"), genre("Pop")],
            },
            ..Default::default()
        };
        // offset 1, limit 1 -> the middle item, total still 3.
        let out = dispatch(
            "library_genres",
            &json!({ "offset": 1, "limit": 1 }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["total"], 3);
        assert_eq!(out["offset"], 1);
        assert_eq!(out["items"].as_array().unwrap().len(), 1);
        assert_eq!(out["items"][0]["genre"], "Jazz");
    }

    #[test]
    fn a_query_narrows_a_level_and_retotals_it() {
        let m = MockProviders {
            browse_genres: Page {
                total: 3,
                offset: 0,
                limit: 0,
                data: vec![genre("Rock"), genre("Electronic"), genre("Classic Rock")],
            },
            ..Default::default()
        };
        let out = dispatch("library_genres", &json!({ "query": "rock" }), &Ctx::new(&m))
            .unwrap()
            .unwrap();
        // The total is the match count, not the library count: a page of results
        // that claims 3 would page a client into two empty screens.
        assert_eq!(out["total"], 2);
        assert_eq!(out["items"][0]["genre"], "Rock");
        assert_eq!(out["items"][1]["genre"], "Classic Rock");
    }

    #[test]
    fn a_query_composes_with_the_filter_beside_it() {
        let m = MockProviders {
            genre_artists: vec![
                ArtistData {
                    artist: "Miles Davis".into(),
                    count: 5,
                },
                ArtistData {
                    artist: "John Coltrane".into(),
                    count: 3,
                },
            ],
            ..Default::default()
        };
        let out = dispatch(
            "library_artists",
            &json!({ "genre": "Jazz", "query": "col" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["total"], 1);
        assert_eq!(out["items"][0]["artist"], "John Coltrane");
    }

    #[test]
    fn an_album_query_matches_its_artist_too() {
        let m = MockProviders {
            browse_albums: Page {
                total: 2,
                offset: 0,
                limit: 0,
                data: vec![
                    AlbumData {
                        album: "Kind of Blue".into(),
                        artist: "Miles Davis".into(),
                        count: 5,
                    },
                    AlbumData {
                        album: "Blue Train".into(),
                        artist: "John Coltrane".into(),
                        count: 6,
                    },
                ],
            },
            ..Default::default()
        };
        let out = dispatch(
            "library_albums",
            &json!({ "query": "miles" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["total"], 1);
        assert_eq!(out["items"][0]["album"], "Kind of Blue");
    }

    /// A box that has been typed into and cleared must read as no filter, not as
    /// a filter nothing matches.
    #[test]
    fn a_blank_query_is_no_query() {
        let m = MockProviders {
            browse_genres: Page {
                total: 2,
                offset: 0,
                limit: 0,
                data: vec![genre("Rock"), genre("Pop")],
            },
            ..Default::default()
        };
        for query in ["", "   "] {
            let out = dispatch("library_genres", &json!({ "query": query }), &Ctx::new(&m))
                .unwrap()
                .unwrap();
            assert_eq!(out["total"], 2, "query {query:?} should not filter");
        }
    }

    #[test]
    fn queueing_a_scope_resolves_it_and_reports_the_count() {
        let m = MockProviders {
            artist_albums: vec![AlbumData {
                album: "Kind of Blue".into(),
                artist: "Miles Davis".into(),
                count: 2,
            }],
            album_tracks: vec![
                Track {
                    src: "a.mp3".into(),
                    artist: "Miles Davis".into(),
                    title: "So What".into(),
                    ..Default::default()
                },
                Track {
                    src: "b.mp3".into(),
                    artist: "Miles Davis".into(),
                    title: "Blue in Green".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let out = dispatch(
            "library_queue",
            &json!({ "artist": "Miles Davis", "mode": "now" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        // The caller named a scope so it would not have to handle the list, so
        // the reply is how many went in, not which.
        assert_eq!(out, json!({ "count": 2 }));
        assert!(m.recorded().iter().any(|c| c.starts_with("queue")));
    }

    /// A record filed under a joint or compilation credit is still that record
    /// when it was reached through one of its artists. Matching the artist
    /// against each track queued five of a twenty-three track soundtrack.
    #[test]
    fn an_album_reached_through_an_artist_queues_whole() {
        let joint = "Adam Skorupa & Krzysztof Wierzynkiewicz";
        let tracks: Vec<Track> = ["a.mp3", "b.mp3", "c.mp3"]
            .iter()
            .enumerate()
            .map(|(i, src)| Track {
                src: (*src).into(),
                // Only the first is credited to him alone.
                artist: if i == 0 {
                    "Adam Skorupa".into()
                } else {
                    joint.into()
                },
                album_artist: joint.into(),
                title: format!("Track {i}"),
                ..Default::default()
            })
            .collect();
        let m = MockProviders {
            album_tracks: tracks,
            ..Default::default()
        };

        let out = dispatch(
            "library_queue",
            &json!({ "album": "The Witcher 2", "artist": "Adam Skorupa", "mode": "now" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();

        assert_eq!(out, json!({ "count": 3 }));
    }

    #[test]
    fn album_owner_matches_the_same_unicode_keys_in_both_directions() {
        let track = Track {
            album_artist: "K".into(),
            ..Default::default()
        };
        assert!(super::owned_by(&track, "K"));
    }

    #[test]
    fn complete_tags_group_albums_by_the_same_owner_used_for_browse_and_queue() {
        let dir = crate::test_dir::TestDir::new("v6-album-owner");
        let cache = MetadataCache::new(crate::store::Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        let tracks: Vec<Track> = [
            ("a", "Guest", "Various"),
            ("b", "Other", "various"),
            ("c", "Solo", ""),
        ]
        .into_iter()
        .map(|(src, artist, owner)| Track {
            src: src.into(),
            artist: artist.into(),
            album_artist: owner.into(),
            album: "Live".into(),
            ..Default::default()
        })
        .collect();
        cache.replace_track_index(&tracks.iter().map(|t| t.src.clone()).collect::<Vec<_>>());
        let mut tags = tracks.iter().map(CachedTags::from).collect::<Vec<_>>();
        let host = MockProviders {
            album_tracks: tracks,
            browse_albums: Page {
                total: 2,
                offset: 0,
                limit: 0,
                data: ["", "Various"]
                    .into_iter()
                    .map(|artist| AlbumData {
                        artist: artist.into(),
                        album: "Live".into(),
                        count: 1,
                    })
                    .collect(),
            },
            ..Default::default()
        };
        let ctx = Ctx {
            metadata_cache: Some(&cache),
            ..Ctx::new(&host)
        };
        cache.put_track_tags(&tags[..1]);
        let cold = dispatch("library_albums", &json!({}), &ctx)
            .unwrap()
            .unwrap();
        assert_eq!(cold["items"][0]["artist"], "");
        cache.put_track_tags(&tags[1..]);
        let rows = dispatch("library_albums", &json!({}), &ctx)
            .unwrap()
            .unwrap();
        assert_eq!(rows["total"], 2);
        for (artist, count, paths) in [("Solo", 1, "[c]"), ("Various", 2, "[a,b]")] {
            let row = rows["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["artist"].as_str().unwrap().eq_ignore_ascii_case(artist))
                .unwrap();
            assert_eq!(row["count"], count);
            let scope = json!({"album": "Live", "artist": artist, "mode": "last"});
            assert_eq!(
                dispatch("library_tracks", &scope, &ctx).unwrap().unwrap()["total"],
                count
            );
            assert_eq!(
                dispatch("library_queue", &scope, &ctx).unwrap().unwrap()["count"],
                count
            );
            assert!(host.recorded().last().unwrap().contains(paths));
        }
        tags[2].album_artist = "Various".into();
        cache.put_track_tags(&tags[2..]);
        let edited = dispatch("library_albums", &json!({}), &ctx)
            .unwrap()
            .unwrap();
        assert_eq!(edited["total"], 1);
        assert_eq!(edited["items"][0]["count"], 3);
    }

    /// The artist still picks between two records that share a title, which is
    /// the only thing it was ever needed for here.
    #[test]
    fn an_artist_chooses_between_albums_of_the_same_name() {
        let m = MockProviders {
            album_tracks: vec![
                Track {
                    src: "queen.mp3".into(),
                    artist: "Queen".into(),
                    album_artist: "Queen".into(),
                    ..Default::default()
                },
                Track {
                    src: "abba.mp3".into(),
                    artist: "ABBA".into(),
                    album_artist: "ABBA".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let out = dispatch(
            "library_queue",
            &json!({ "album": "Greatest Hits", "artist": "Queen", "mode": "now" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();

        assert_eq!(out, json!({ "count": 1 }));
    }

    /// Three different bands have an album called Live. Listing or queueing one
    /// without saying whose returned all three records as a single album.
    #[test]
    fn an_artist_separates_records_that_share_a_title() {
        let walk = vec![
            Track {
                src: "acdc.mp3".into(),
                artist: "AC/DC".into(),
                album_artist: "AC/DC".into(),
                title: "Jailbreak".into(),
                ..Default::default()
            },
            Track {
                src: "bg.mp3".into(),
                artist: "Blind Guardian".into(),
                album_artist: "Blind Guardian".into(),
                title: "Valhalla".into(),
                ..Default::default()
            },
        ];
        let m = MockProviders {
            album_tracks: walk,
            ..Default::default()
        };

        let listed = dispatch(
            "library_tracks",
            &json!({ "album": "Live", "artist": "AC/DC" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(listed["total"], 1, "one band's record, not all of them");

        let queued = dispatch(
            "library_queue",
            &json!({ "album": "Live", "artist": "AC/DC", "mode": "last" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            queued,
            json!({ "count": 1 }),
            "the list and the queue agree"
        );
    }

    /// A split collaboration, a track by its featured artist alone, and a
    /// track nobody split.
    fn credited_cache(
        name: &str,
    ) -> crate::test_dir::InTestDir<crate::metadata_cache::MetadataCache> {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new(name);
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        let tagged = |src: &str, artist: &str, multi: &str, album: &str| CachedTags {
            src: src.into(),
            title: src.into(),
            artist: artist.into(),
            multi_artist: multi.into(),
            album: album.into(),
            album_artist: if album.is_empty() {
                String::new()
            } else {
                "Tico".into()
            },
            ..CachedTags::default()
        };
        cache.replace_track_index(&["/split.mp3".into(), "/solo.mp3".into(), "/prose.mp3".into()]);
        cache.put_track_tags(&[
            tagged(
                "/split.mp3",
                "Tico feat. Wisin & Yandel, Gadiel",
                "Tico\0\u{1}Wisin & Yandel\0\u{1}Gadiel\0",
                "El Inmigrante",
            ),
            tagged("/solo.mp3", "Gadiel", "Gadiel\0", ""),
            tagged("/prose.mp3", "Gadiel feat. Jayko", "", ""),
        ]);
        dir.holding(cache)
    }

    /// While the tags are still being read, an artist the host has no albums
    /// for keeps the records their tracks are on, under each record's artist.
    #[test]
    fn a_compilation_artist_keeps_their_albums_while_the_cache_warms() {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new("v6-compilation-warmup");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        cache.replace_track_index(&["/va/1.mp3".into(), "/untagged.mp3".into()]);
        cache.put_track_tags(&[CachedTags {
            src: "/va/1.mp3".into(),
            artist: "Gotay".into(),
            album: "La Formula".into(),
            album_artist: "Various Artists".into(),
            ..CachedTags::default()
        }]);
        assert!(!cache.tags_complete(), "one track is still unread");

        let out = dispatch(
            "library_albums",
            &json!({ "artist": "Gotay" }),
            &Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&MockProviders::default())
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["total"], 1);
        assert_eq!(out["items"][0]["album"], "La Formula");
        assert_eq!(out["items"][0]["artist"], "Various Artists");
    }

    /// MusicBee's artist lookup files a collaboration under its display string,
    /// which is nobody's name; V6 lists each credited artist (#139).
    #[test]
    fn each_credited_artist_is_listed_and_counted() {
        let cache = credited_cache("v6-credited-artists");
        let m = MockProviders::default();
        let out = dispatch(
            "library_artists",
            &json!({}),
            &Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        let rows: Vec<(String, i64)> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    a["artist"].as_str().unwrap().to_owned(),
                    a["count"].as_i64().unwrap(),
                )
            })
            .collect();
        let row = |name: &str, n: i64| (name.to_owned(), n);
        assert_eq!(
            rows,
            vec![
                row("Gadiel", 2),
                row("Gadiel feat. Jayko", 1),
                row("Tico", 1),
                row("Wisin & Yandel", 1),
            ],
            "the unsplit track keeps its display string"
        );
    }

    /// A guest's page lists the record they appear on, filed under its own
    /// artist so its cover and track list are that record's.
    #[test]
    fn a_guest_is_found_on_the_records_they_appear_on() {
        let cache = credited_cache("v6-credited-albums");
        let m = MockProviders::default();
        let run = |op: &str, data: Value| {
            dispatch(
                op,
                &data,
                &Ctx {
                    metadata_cache: Some(&cache),
                    ..Ctx::new(&m)
                },
            )
            .unwrap()
            .unwrap()
        };
        let albums = run("library_albums", json!({ "artist": "Wisin & Yandel" }));
        assert_eq!(albums["items"][0]["album"], "El Inmigrante");
        assert_eq!(albums["items"][0]["artist"], "Tico");

        let tracks = run("library_tracks", json!({ "artist": "Gadiel" }));
        assert_eq!(tracks["total"], 2, "the solo track and the guest spot");

        let queued = run(
            "library_queue",
            json!({ "artist": "Wisin & Yandel", "mode": "last" }),
        );
        assert_eq!(queued["count"], 1);
    }

    fn multi_genre_cache(
        name: &str,
    ) -> crate::test_dir::InTestDir<crate::metadata_cache::MetadataCache> {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new(name);
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        let tagged = |src: &str, artist: &str, genre: &str| CachedTags {
            src: src.into(),
            title: src.into(),
            artist: artist.into(),
            genre: genre.into(),
            ..CachedTags::default()
        };
        cache.replace_track_index(&["/saga.mp3".into(), "/power.mp3".into(), "/rock.mp3".into()]);
        cache.put_track_tags(&[
            tagged(
                "/saga.mp3",
                "Leaves' Eyes",
                "Gothic Metal; Power Metal; Metal",
            ),
            tagged("/power.mp3", "Blind Guardian", "Power Metal"),
            tagged("/rock.mp3", "AC/DC", "Rock"),
        ]);
        dir.holding(cache)
    }

    /// MusicBee's genre lookup files a track under its first genre only, and
    /// the genre filters compared the whole field (#228).
    #[test]
    fn a_file_is_found_through_each_of_its_genres() {
        let cache = multi_genre_cache("v6-multi-genre");
        let m = MockProviders::default();
        let run = |op: &str, data: Value| {
            dispatch(
                op,
                &data,
                &Ctx {
                    metadata_cache: Some(&cache),
                    ..Ctx::new(&m)
                },
            )
            .unwrap()
            .unwrap()
        };

        let genres = run("library_genres", json!({}));
        let count = |name: &str| {
            genres["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|g| g["genre"] == name)
                .map(|g| g["count"].clone())
        };
        assert_eq!(count("Metal"), Some(json!(1)));
        assert_eq!(count("Power Metal"), Some(json!(2)));
        assert_eq!(count("Gothic Metal"), Some(json!(1)));

        let tracks = run("library_tracks", json!({ "genre": "Metal" }));
        assert_eq!(tracks["total"], 1, "only the saga is filed under Metal");

        let artists = run("library_artists", json!({ "genre": "Power Metal" }));
        let names: Vec<&str> = artists["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["artist"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Blind Guardian", "Leaves' Eyes"]);

        let queued = run("library_queue", json!({ "genre": "Metal", "mode": "last" }));
        assert_eq!(queued, json!({ "count": 1 }));
        assert!(
            m.recorded().iter().all(|c| !c.starts_with("genre_")),
            "{:?}",
            m.recorded()
        );
    }

    /// Until every track's tags are cached, the cache cannot know every genre.
    #[test]
    fn genres_come_from_the_host_while_tags_are_missing() {
        let cache = multi_genre_cache("v6-multi-genre-cold");
        cache.replace_track_index(&["/saga.mp3".into(), "/untagged.mp3".into()]);
        let m = MockProviders {
            browse_genres: Page {
                total: 1,
                offset: 0,
                limit: 0,
                data: vec![genre("FromHost")],
            },
            ..Default::default()
        };

        let out = dispatch(
            "library_genres",
            &json!({}),
            &Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["items"][0]["genre"], "FromHost");
    }

    #[test]
    fn genre_tracks_match_queue_membership_before_and_during_backfill() {
        let cache = multi_genre_cache("v6-genre-backfill");
        let m = MockProviders {
            track_paths: vec!["/rock.mp3".into(), "/jazz.mp3".into()],
            genre_tracks: vec![Track {
                src: "/jazz.mp3".into(),
                title: "Blue".into(),
                ..Default::default()
            }],
            tracks_detailed: vec![TrackTags {
                src: "/jazz.mp3".into(),
                genre: "Rock; Jazz".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let request = json!({"genre":"Jazz"});
        for index in [m.track_paths.clone(), vec![]] {
            cache.replace_track_index(&index);
            assert!(!cache.tags_complete());
            let ctx = Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&m)
            };
            let queued = scope_paths(&request, &m, Some(&cache)).unwrap();
            assert_eq!(queued, ["/jazz.mp3"]);
            let tracks = dispatch("library_tracks", &request, &ctx).unwrap().unwrap();
            assert_eq!(tracks["total"], 1);
            assert_eq!(tracks["items"][0]["src"], queued[0]);
        }
    }

    #[test]
    fn cold_genre_filter_includes_a_second_credited_artist_in_browse_and_queue() {
        let m = MockProviders {
            genre_tracks: vec![Track {
                src: "duet".into(),
                artist: "A & B".into(),
                ..Default::default()
            }],
            tracks_detailed: vec![TrackTags {
                src: "duet".into(),
                artist: "A & B".into(),
                multi_artist: "A\0B".into(),
                genres: "Rock; Jazz".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let request = json!({"genre":"Jazz","artist":"B"});
        assert_eq!(scope_paths(&request, &m, None).unwrap(), ["duet"]);
        let page = dispatch("library_tracks", &request, &Ctx::new(&m))
            .unwrap()
            .unwrap();
        assert_eq!(page["items"][0]["src"], "duet");
    }

    #[test]
    fn cold_genre_pages_apply_query_and_sort_before_slicing() {
        let mut m = MockProviders::default();
        for title in ["Blue Moon", "Autumn", "Blue Train"] {
            m.genre_tracks.push(Track {
                src: title.into(),
                title: title.into(),
                ..Default::default()
            });
            m.tracks_detailed.push(TrackTags {
                src: title.into(),
                title: title.into(),
                ..Default::default()
            });
        }
        let request =
            json!({"genre":"Jazz", "query":"blue", "sort":"title", "direction":"desc", "limit":1});
        let tracks = dispatch("library_tracks", &request, &Ctx::new(&m))
            .unwrap()
            .unwrap();
        assert_eq!(tracks["total"], 2);
        assert_eq!(tracks["items"][0]["src"], "Blue Train");
    }

    #[test]
    fn completing_the_cache_exposes_a_secondary_genre_once_for_browse_filter_and_queue() {
        let cache = multi_genre_cache("v6-secondary-genre");
        cache.replace_track_index(&["/rock.mp3".into(), "/new.mp3".into()]);
        let m = MockProviders {
            browse_genres: Page {
                total: 1,
                offset: 0,
                limit: 0,
                data: vec![genre("Rock")],
            },
            ..Default::default()
        };
        let ctx = Ctx {
            metadata_cache: Some(&cache),
            ..Ctx::new(&m)
        };
        let run = |op, data: Value| dispatch(op, &data, &ctx).unwrap().unwrap();
        let jazz = json!({ "genre": "Jazz" });
        assert_eq!(
            run("library_genres", json!({ "query": "Jazz" }))["total"],
            0
        );

        cache.put_track_tags(&[CachedTags {
            src: "/new.mp3".into(),
            genre: "Rock; Jazz\0Jazz".into(),
            ..CachedTags::default()
        }]);

        let genres = run("library_genres", json!({ "query": "Jazz" }));
        assert_eq!(genres["items"], json!([{ "genre": "Jazz", "count": 1 }]));
        let tracks = run("library_tracks", jazz);
        assert_eq!(tracks["total"], 1);
        assert_eq!(tracks["items"][0]["src"], "/new.mp3");
        let queued = run("library_queue", json!({ "genre": "Jazz", "mode": "last" }));
        assert_eq!(queued, json!({ "count": 1 }));
    }

    /// An artist in the list that cannot be opened is a hole. MusicBee reports
    /// no album for a track tagged with neither an artist nor an album, which
    /// left the untagged artist visible and unreachable.
    #[test]
    fn an_artist_the_host_has_no_albums_for_is_answered_from_the_tags() {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new("albums-from-tags");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);

        cache.replace_track_index(&["/nowhere.mp3".into(), "/adele/1.mp3".into()]);
        cache.put_track_tags(&[
            CachedTags {
                src: "/nowhere.mp3".into(),
                title: "Untitled".into(),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/adele/1.mp3".into(),
                title: "Hello".into(),
                artist: "Adele".into(),
                album: "25".into(),
                ..CachedTags::default()
            },
        ]);

        // The host has no album for either, the way it has none for a track
        // tagged with neither an artist nor an album.
        let silent = MockProviders::default();
        let out = dispatch(
            "library_albums",
            &json!({ "artist": "" }),
            &Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&silent)
            },
        )
        .unwrap()
        .unwrap();

        assert_eq!(out["total"], 1, "the untagged artist can be opened");
        assert_eq!(out["items"][0]["album"], "");
        assert_eq!(out["items"][0]["artist"], "");
    }

    /// The tags are the answer of last resort, never a second opinion: what the
    /// host reports is the album list everything else in the app agrees with.
    #[test]
    fn an_album_the_host_reports_is_the_one_served() {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new("albums-host-wins");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        cache.replace_track_index(&["/adele/1.mp3".into()]);
        cache.put_track_tags(&[CachedTags {
            src: "/adele/1.mp3".into(),
            artist: "Adele".into(),
            album: "a stale name".into(),
            ..CachedTags::default()
        }]);

        let m = MockProviders {
            artist_albums: vec![AlbumData {
                album: "25".into(),
                artist: "Adele".into(),
                count: 1,
            }],
            ..Default::default()
        };
        let out = dispatch(
            "library_albums",
            &json!({ "artist": "Adele" }),
            &Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();

        assert_eq!(out["items"][0]["album"], "25");
    }

    /// A track page reads the cache first: tracks it holds cost no host call,
    /// and only the one it lacks is asked for, in the page's own order.
    #[test]
    fn a_track_page_asks_the_host_only_for_tracks_the_cache_lacks() {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new("tracks-cache-first");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        cache.replace_track_index(&["/a.mp3".into(), "/b.mp3".into(), "/c.mp3".into()]);
        let cached = |src: &str, title: &str| CachedTags {
            src: src.into(),
            title: title.into(),
            ..CachedTags::default()
        };
        cache.put_track_tags(&[cached("/a.mp3", "A"), cached("/c.mp3", "C")]);

        let m = MockProviders {
            tracks_detailed: vec![TrackTags {
                src: "/b.mp3".into(),
                title: "B".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = dispatch(
            "library_tracks",
            &json!({}),
            &Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();

        let titles: Vec<&str> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, ["A", "B", "C"]);
        assert_eq!(m.recorded(), ["tracks_detailed_for_paths(1)"]);

        dispatch(
            "library_tracks",
            &json!({}),
            &Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(m.recorded().len(), 1, "a warm page asks the host nothing");
    }

    /// Albums sort by when each first came out, falling back to the year for
    /// the many with no original year; one with neither stays last both ways.
    #[test]
    fn album_search_orders_before_paging_with_missing_dates_and_duplicate_titles() {
        let row = |artist: &str, album: &str, year, date: &str| {
            (
                AlbumData {
                    artist: artist.into(),
                    album: album.into(),
                    count: 1,
                },
                AlbumYears {
                    year,
                    date_added: (!date.is_empty()).then(|| date.to_owned()),
                    ..Default::default()
                },
            )
        };
        let rows = vec![
            row("Beta", "Live", Some(1980), "2020"),
            row("Alpha", "Live later", Some(2000), "2010"),
            row("Alpha", "Live unknown", None, ""),
            row("Alpha", "Live", Some(1980), "2020"),
            row("Alpha", "Studio", Some(1970), "1990"),
        ];
        for (sort, direction, expected) in [
            ("artist_year", "asc", [3, 1, 2, 0]),
            ("artist_year", "desc", [1, 3, 2, 0]),
            ("year", "asc", [3, 0, 1, 2]),
            ("year", "desc", [1, 3, 0, 2]),
            ("date_added", "asc", [1, 3, 0, 2]),
            ("date_added", "desc", [3, 0, 1, 2]),
        ] {
            for (offset, index) in expected.into_iter().enumerate() {
                let mut input = rows.clone();
                if offset % 2 == 1 {
                    input.reverse();
                }
                let page = albums_page(
                    &json!({"query":"live","sort":sort,"direction":direction}),
                    offset as i64,
                    1,
                    input,
                    |_| None,
                )
                .unwrap();
                assert_eq!(page["total"], 4);
                let item = &page["items"][0];
                assert_eq!(item["artist"], rows[index].0.artist, "{sort} {direction}");
                assert_eq!(item["album"], rows[index].0.album, "{sort} {direction}");
            }
        }
        for data in [
            json!({"sort":"release_type"}),
            json!({"sort":"artist_year","direction":"wrong"}),
        ] {
            assert_eq!(
                albums_page(&data, 0, 1, rows.clone(), |_| None)
                    .unwrap_err()
                    .code,
                ErrorCode::InvalidField
            );
        }
    }

    #[test]
    fn albums_sort_by_original_year_falling_back_to_year() {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new("albums-original-year");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        let album = |album: &str, year: i32, original_year: i32| CachedTags {
            src: format!("/{album}/1.mp3"),
            artist: "Band".into(),
            album_artist: "Band".into(),
            album: album.into(),
            year: (year > 0).then_some(year),
            original_year: (original_year > 0).then_some(original_year),
            ..CachedTags::default()
        };
        let rows = [
            album("Undated", 0, 0),
            album("Second", 2017, 1985),
            album("YearOnly", 1980, 0),
            album("First", 2017, 1972),
        ];
        cache.replace_track_index(&rows.iter().map(|r| r.src.clone()).collect::<Vec<_>>());
        cache.put_track_tags(&rows);
        cache.rebuild_album_years();

        let m = MockProviders {
            artist_albums: rows
                .iter()
                .map(|r| AlbumData {
                    album: r.album.clone(),
                    artist: "Band".into(),
                    count: 1,
                })
                .collect(),
            ..Default::default()
        };
        let names = |order: &str| {
            let out = dispatch(
                "library_albums",
                &json!({ "artist": "Band", "sort": "original_year", "direction": order }),
                &Ctx {
                    metadata_cache: Some(&cache),
                    ..Ctx::new(&m)
                },
            )
            .unwrap()
            .unwrap();
            out["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a["album"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };

        assert_eq!(names("asc"), ["First", "YearOnly", "Second", "Undated"]);
        assert_eq!(names("desc"), ["Second", "YearOnly", "First", "Undated"]);
    }

    /// Each album says both years as its tracks carry them, with no fallback.
    #[test]
    fn an_album_reports_both_years_as_tagged() {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new("albums-both-years");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        let rows = [CachedTags {
            src: "/a/1.mp3".into(),
            artist: "Band".into(),
            album_artist: "Band".into(),
            album: "Remaster".into(),
            year: Some(2017),
            original_year: Some(1972),
            ..CachedTags::default()
        }];
        cache.replace_track_index(&["/a/1.mp3".into()]);
        cache.put_track_tags(&rows);
        cache.rebuild_album_years();
        let m = MockProviders {
            artist_albums: vec![AlbumData {
                album: "Remaster".into(),
                artist: "Band".into(),
                count: 1,
            }],
            ..Default::default()
        };
        let out = dispatch(
            "library_albums",
            &json!({ "artist": "Band" }),
            &Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();

        assert_eq!(out["items"][0]["year"], 2017);
        assert_eq!(out["items"][0]["original_year"], 1972);
    }

    /// Naming an artist and being handed the whole library is a wrong answer,
    /// not a missing filter: the tracks level only narrowed when an album came
    /// with it, so every artist and every genre read as the entire library.
    #[test]
    fn the_tracks_level_narrows_to_an_artist_without_an_album() {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new("tracks-artist-scope");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);

        let rows = [
            ("/adele/1.mp3", "Hello", "Adele", "Pop"),
            ("/adele/2.mp3", "Someone", "Adele", "Pop"),
            ("/other/3.mp3", "Elsewhere", "Portishead", "Trip Hop"),
        ];
        cache.replace_track_index(
            &rows
                .iter()
                .map(|(p, ..)| (*p).into())
                .collect::<Vec<String>>(),
        );
        cache.put_track_tags(
            &rows
                .iter()
                .map(|(path, title, artist, genre)| CachedTags {
                    src: (*path).into(),
                    title: (*title).into(),
                    artist: (*artist).into(),
                    genre: (*genre).into(),
                    ..CachedTags::default()
                })
                .collect::<Vec<CachedTags>>(),
        );

        let m = MockProviders::default();
        let total = |request: Value| {
            dispatch(
                "library_tracks",
                &request,
                &Ctx {
                    metadata_cache: Some(&cache),
                    ..Ctx::new(&m)
                },
            )
            .unwrap()
            .unwrap()["total"]
                .as_u64()
                .unwrap()
        };

        assert_eq!(total(json!({"artist": "Adele"})), 2, "an artist narrows");
        assert_eq!(total(json!({"genre": "Trip Hop"})), 1, "a genre narrows");
        assert_eq!(total(json!({})), 3, "naming nothing is the whole library");
    }

    /// A search answers by relevance until an order is asked for, and then by
    /// that order, reading the best match first among rows it cannot tell
    /// apart. Without this the scan's own order is served whatever the request
    /// says, and sorting a search does nothing at all.
    #[test]
    fn a_searched_list_can_still_be_ordered() {
        use crate::metadata_cache::MetadataCache;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new("search-sort");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);

        let rows = [
            ("/z.mp3", "Valhalla", "Zeta"),
            ("/a.mp3", "Valhalla", "Alpha"),
        ];
        cache.replace_track_index(
            &rows
                .iter()
                .map(|(p, _, _)| (*p).into())
                .collect::<Vec<String>>(),
        );
        cache.put_track_tags(
            &rows
                .iter()
                .map(|(path, title, artist)| CachedTags {
                    src: (*path).into(),
                    title: (*title).into(),
                    artist: (*artist).into(),
                    ..CachedTags::default()
                })
                .collect::<Vec<CachedTags>>(),
        );

        let m = MockProviders {
            tracks_detailed: Vec::new(),
            ..Default::default()
        };
        let ordered = |sort: Value| {
            let paths = cache.track_paths_where(
                &crate::metadata_cache::TrackFilter {
                    query: Some("valhalla"),
                    ..Default::default()
                },
                sort.as_str().and_then(SortField::parse),
                false,
            );
            let _ = &m;
            paths
        };

        assert_eq!(
            ordered(json!("artist")),
            vec!["/a.mp3".to_string(), "/z.mp3".into()],
            "the order asked for decides"
        );
        assert_eq!(
            ordered(json!(null)),
            vec!["/z.mp3".to_string(), "/a.mp3".into()],
            "with none asked for, the scan's own order stands"
        );
    }

    /// Browsing in through a genre must not poison what the artist named there
    /// queues. The walk's tracks carry no genre, so testing one rejected every
    /// track and the whole Genres branch queued nothing.
    #[test]
    fn a_genre_browsed_through_does_not_empty_the_artist_it_led_to() {
        let m = MockProviders {
            genre_tracks: ["a.mp3", "b.mp3", "other.mp3"]
                .into_iter()
                .map(|src| Track {
                    src: src.into(),
                    artist: if src == "other.mp3" {
                        "Someone else"
                    } else {
                        "Bob Mould"
                    }
                    .into(),
                    ..Default::default()
                })
                .collect(),
            artist_albums: vec![AlbumData {
                album: "Silver Age".into(),
                artist: "Bob Mould".into(),
                count: 2,
            }],
            album_tracks: vec![
                Track {
                    src: "a.mp3".into(),
                    artist: "Bob Mould".into(),
                    album_artist: "Bob Mould".into(),
                    ..Default::default()
                },
                Track {
                    src: "b.mp3".into(),
                    artist: "Bob Mould".into(),
                    album_artist: "Bob Mould".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        for scope in [
            json!({ "genre": "Alternative", "artist": "Bob Mould", "mode": "last" }),
            json!({ "genre": "Alternative", "artist": "Bob Mould", "album": "Silver Age", "mode": "last" }),
        ] {
            let out = dispatch("library_queue", &scope, &Ctx::new(&m))
                .unwrap()
                .unwrap();
            assert_eq!(out, json!({ "count": 2 }), "scope {scope}");
        }
    }

    /// A genre scope asks the library for the genre, not the genre's artists.
    ///
    /// Walking the artists' albums queues nothing at all: `album_tracks` reports
    /// no genre, so the filter that keeps an artist's other-genre records out
    /// rejects every track it is given.
    #[test]
    fn queueing_a_genre_asks_the_library_for_it() {
        let m = MockProviders {
            genre_artists: vec![ArtistData {
                artist: "Miles Davis".into(),
                count: 1,
            }],
            genre_tracks: vec![Track {
                src: "a.mp3".into(),
                artist: "Miles Davis".into(),
                title: "So What".into(),
                genre: "Jazz".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = dispatch(
            "library_queue",
            &json!({ "genre": "Jazz", "mode": "last" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();

        assert_eq!(out, json!({ "count": 1 }));
        assert!(m.recorded().iter().any(|c| c == "genre_tracks(Jazz)"));
        assert!(!m.recorded().iter().any(|c| c.starts_with("album_tracks")));
    }

    /// The same filters that narrow a list narrow what a queue takes, so
    /// "queue what I am looking at" needs no second vocabulary.
    /// The tag index holds only what browsing has filled, so resolving an artist
    /// from it queues the albums already visited and calls that the artist. The
    /// provider knows the whole of it.
    #[test]
    fn a_named_scope_is_resolved_through_the_provider_not_the_tag_index() {
        let m = MockProviders {
            artist_albums: vec![
                AlbumData {
                    album: "Symphony of Enchanted Lands".into(),
                    artist: "Rhapsody".into(),
                    count: 2,
                },
                AlbumData {
                    album: "Tales From the Emerald Sword Saga".into(),
                    artist: "Rhapsody".into(),
                    count: 2,
                },
            ],
            album_tracks: vec![Track {
                src: "a.mp3".into(),
                artist: "Rhapsody".into(),
                title: "Emerald Sword".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let out = dispatch(
            "library_queue",
            &json!({ "artist": "Rhapsody", "mode": "last" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();

        // One track per album, both albums: the artist's albums were walked
        // rather than whatever happened to be cached.
        assert_eq!(out, json!({ "count": 2 }));
        assert_eq!(
            m.recorded()
                .iter()
                .filter(|c| c.starts_with("album_tracks"))
                .count(),
            2
        );
    }

    /// A tribute or compilation reached through one artist carries every other
    /// artist on it. Queueing an artist must not hand back their guests.
    #[test]
    fn a_compilation_does_not_smuggle_other_artists_into_an_artist_scope() {
        let m = MockProviders {
            artist_albums: vec![AlbumData {
                album: "A Tribute".into(),
                artist: "Rhapsody".into(),
                count: 2,
            }],
            album_tracks: vec![
                Track {
                    src: "rhapsody.mp3".into(),
                    artist: "Rhapsody".into(),
                    album_artist: "Various Artists".into(),
                    title: "Emerald Sword".into(),
                    ..Default::default()
                },
                Track {
                    src: "sonata.mp3".into(),
                    artist: "Sonata Arctica".into(),
                    album_artist: "Various Artists".into(),
                    title: "Fullmoon".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let out = dispatch(
            "library_queue",
            &json!({ "artist": "Rhapsody", "mode": "last" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();

        assert_eq!(out, json!({ "count": 1 }));
    }

    /// "The Beatles" files under B, the way MusicBee, the desktop and the app all
    /// do it. Sorting the raw string instead gathers every "The" together, which
    /// is the one ordering nobody means.
    #[test]
    fn a_name_sort_files_under_the_word_that_matters() {
        let m = MockProviders {
            browse_genres: Page {
                total: 3,
                offset: 0,
                limit: 0,
                data: vec![genre("The Blues"), genre("Ambient"), genre("blues rock")],
            },
            ..Default::default()
        };
        let out = dispatch("library_genres", &json!({ "sort": "name" }), &Ctx::new(&m))
            .unwrap()
            .unwrap();
        let names: Vec<&str> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["genre"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Ambient", "The Blues", "blues rock"]);
    }

    #[test]
    fn descending_is_the_same_order_the_other_way_round() {
        let m = MockProviders {
            browse_genres: Page {
                total: 3,
                offset: 0,
                limit: 0,
                data: vec![genre("Ambient"), genre("Zydeco"), genre("Metal")],
            },
            ..Default::default()
        };
        let out = dispatch(
            "library_genres",
            &json!({ "sort": "name", "direction": "desc" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["items"][0]["genre"], "Zydeco");
        assert_eq!(out["items"][2]["genre"], "Ambient");
    }

    /// An unknown field is refused rather than ignored: a client that asked for
    /// an order and silently got another has no way to notice.
    #[test]
    fn an_unknown_sort_field_is_refused() {
        let m = MockProviders::default();
        for op in ["library_genres", "library_artists", "library_albums"] {
            let err = dispatch(op, &json!({ "sort": "nonsense" }), &Ctx::new(&m))
                .unwrap()
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidField, "{op}");
            assert_eq!(err.field.as_deref(), Some("sort"), "{op}");
        }
    }

    #[test]
    fn an_unknown_direction_is_refused() {
        let m = MockProviders::default();
        let err = dispatch(
            "library_genres",
            &json!({ "sort": "name", "direction": "sideways" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.field.as_deref(), Some("direction"));
    }

    /// Albums sort by the artist shown beside them as well as by their own name.
    #[test]
    fn albums_sort_by_the_artist_beside_them() {
        let m = MockProviders {
            browse_albums: Page {
                total: 2,
                offset: 0,
                limit: 0,
                data: vec![
                    AlbumData {
                        album: "Aardvark".into(),
                        artist: "Zappa".into(),
                        count: 1,
                    },
                    AlbumData {
                        album: "Zebra".into(),
                        artist: "Aphex".into(),
                        count: 1,
                    },
                ],
            },
            ..Default::default()
        };
        let out = dispatch(
            "library_albums",
            &json!({ "sort": "artist" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["items"][0]["artist"], "Aphex");
    }

    #[test]
    fn a_queue_scope_honours_the_query_beside_it() {
        let m = MockProviders {
            artist_albums: vec![AlbumData {
                album: "Kind of Blue".into(),
                artist: "Miles Davis".into(),
                count: 2,
            }],
            album_tracks: vec![
                Track {
                    src: "a.mp3".into(),
                    artist: "Miles Davis".into(),
                    title: "So What".into(),
                    ..Default::default()
                },
                Track {
                    src: "b.mp3".into(),
                    artist: "Miles Davis".into(),
                    title: "Blue in Green".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let out = dispatch(
            "library_queue",
            &json!({ "artist": "Miles Davis", "query": "blue", "mode": "last" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out, json!({ "count": 1 }));
    }

    /// Queueing nothing must not reach the player: an empty scope that still
    /// called `queue` would clear or interrupt what is playing.
    #[test]
    fn an_empty_scope_queues_nothing_at_all() {
        let m = MockProviders::default();
        let out = dispatch(
            "library_queue",
            &json!({ "artist": "Nobody", "mode": "now" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out, json!({ "count": 0 }));
        assert!(!m.recorded().iter().any(|c| c.starts_with("queue")));
    }

    /// The album walk carries no year, rating or date, so sorting it by one of
    /// those reads the tracks' own tags.
    #[test]
    fn one_album_sorts_by_the_tags_the_walk_does_not_carry() {
        let walked = |src: &str, trackno: i32| Track {
            src: src.into(),
            album: "Live".into(),
            trackno,
            ..Default::default()
        };
        let tagged = |src: &str, year: &str, rating: &str| TrackTags {
            src: src.into(),
            album: "Live".into(),
            year: year.into(),
            rating: rating.into(),
            date_added: format!("{year}-01-01T00:00:00Z"),
            ..Default::default()
        };
        let m = MockProviders {
            album_tracks: vec![walked("a.mp3", 1), walked("b.mp3", 2), walked("c.mp3", 3)],
            tracks_detailed: vec![
                tagged("a.mp3", "2001", "2"),
                tagged("b.mp3", "1999", "5"),
                tagged("c.mp3", "2005", "1"),
            ],
            ..Default::default()
        };
        for (sort, expected) in [
            ("year", ["c.mp3", "a.mp3", "b.mp3"]),
            ("original_year", ["c.mp3", "a.mp3", "b.mp3"]),
            ("rating", ["b.mp3", "a.mp3", "c.mp3"]),
            ("date_added", ["c.mp3", "a.mp3", "b.mp3"]),
        ] {
            let out = dispatch(
                "library_tracks",
                &json!({ "album": "Live", "sort": sort, "direction": "desc" }),
                &Ctx::new(&m),
            )
            .unwrap()
            .unwrap();
            let srcs: Vec<&str> = out["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["src"].as_str().unwrap())
                .collect();
            assert_eq!(srcs, expected, "sort {sort}");
        }
    }

    #[test]
    fn one_album_sorted_by_what_the_walk_carries_reads_no_tags() {
        let m = MockProviders {
            album_tracks: vec![Track {
                src: "a.mp3".into(),
                album: "Live".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        dispatch(
            "library_tracks",
            &json!({ "album": "Live", "sort": "title" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        let reads = m
            .recorded()
            .into_iter()
            .filter(|c| c.starts_with("tracks_detailed_for_paths"))
            .count();
        assert_eq!(reads, 1, "only the page's own read");
    }

    /// A banned track is still listed with its album, but a queued scope leaves
    /// it out, as MusicBee's own lists do.
    #[test]
    fn banned_starting_track_cannot_bypass_the_filtered_selection() {
        let m = MockProviders {
            album_tracks: vec![
                Track {
                    src: "banned".into(),
                    ..Default::default()
                },
                Track {
                    src: "ok".into(),
                    ..Default::default()
                },
            ],
            excluded_paths: vec!["banned".into()],
            ..Default::default()
        };
        let err = dispatch(
            "library_queue",
            &json!({"album":"Album","mode":"add_all","play":"banned"}),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.field.as_deref(), Some("play"));
        assert!(!m.recorded().iter().any(|call| call.starts_with("queue(")));
    }

    #[test]
    fn a_queued_scope_leaves_banned_tracks_out() {
        let track = |src: &str| Track {
            src: src.into(),
            album_artist: "The Absence".into(),
            ..Default::default()
        };
        let m = MockProviders {
            album_tracks: vec![track("intro.mp3"), track("necropolis.mp3")],
            excluded_paths: vec!["intro.mp3".into()],
            ..Default::default()
        };

        let out = dispatch(
            "library_queue",
            &json!({ "album": "From Your Grave", "mode": "now" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();

        assert_eq!(out, json!({ "count": 1 }));
        let calls = m.recorded();
        assert!(
            calls.iter().any(|c| c.starts_with("queue")
                && c.contains("necropolis.mp3")
                && !c.contains("intro.mp3")),
            "{calls:?}"
        );
    }

    #[test]
    fn library_queue_leaves_playback_alone_when_exclusions_are_unavailable() {
        let host = MockProviders {
            album_tracks: vec![Track {
                src: "song.mp3".into(),
                ..Default::default()
            }],
            read_exclusions: Some(Box::new(|| {
                Err(crate::providers::HostError::Unreachable(String::new()))
            })),
            ..Default::default()
        };
        let error = dispatch(
            "library_queue",
            &json!({"album":"Album","mode":"now"}),
            &Ctx::new(&host),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::Unavailable);
        assert!(
            host.recorded()
                .iter()
                .all(|call| !call.starts_with("queue("))
        );
    }

    /// Each queueing op used to default `mode` differently; none guesses now.
    #[test]
    fn a_scope_queued_without_a_mode_is_refused() {
        let m = MockProviders::default();
        let err = dispatch(
            "library_queue",
            &json!({ "album": "Kind of Blue", "artist": "Miles Davis" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::MissingField);
        assert_eq!(err.field.as_deref(), Some("mode"));
        assert!(m.recorded().iter().all(|c| !c.starts_with("queue(")));
    }

    #[test]
    fn a_mode_that_is_not_a_string_is_refused() {
        let m = MockProviders::default();
        let err = dispatch(
            "library_queue",
            &json!({ "artist": "Miles Davis", "mode": 3 }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.field.as_deref(), Some("mode"));
    }

    #[test]
    fn an_unknown_queue_mode_is_refused() {
        let m = MockProviders::default();
        let err = dispatch(
            "library_queue",
            &json!({ "artist": "Miles Davis", "mode": "nowish" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidField);
    }

    #[test]
    fn artists_genre_filter_takes_the_nav_path() {
        let m = MockProviders {
            genre_artists: vec![ArtistData {
                artist: "Miles Davis".into(),
                count: 5,
            }],
            ..Default::default()
        };
        let out = dispatch(
            "library_artists",
            &json!({ "genre": "Jazz" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["total"], 1);
        assert_eq!(out["items"][0]["artist"], "Miles Davis");
        assert!(m.recorded().iter().any(|c| c.starts_with("genre_artists")));
    }

    fn artist_store(name: &str) -> crate::test_dir::InTestDir<CoverStore> {
        crate::cover::test_cover_store(&format!("v6-lib-artist-images-{name}"))
    }

    #[test]
    fn an_artist_with_a_stored_picture_carries_its_image_hash() {
        let store = artist_store("list");
        let hash = store
            .artists()
            .store(
                "Miles Davis",
                &crate::cover::test_jpeg_bytes(64, 64),
                "",
                crate::cover::artists::Source::MusicBee,
            )
            .unwrap();
        let artist = |name: &str| ArtistData {
            artist: name.into(),
            count: 1,
        };
        let m = MockProviders {
            browse_artists: Page {
                total: 2,
                offset: 0,
                limit: 0,
                data: vec![artist("Miles Davis"), artist("John Coltrane")],
            },
            ..Default::default()
        };
        let out = dispatch(
            "library_artists",
            &json!({}),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        let item = |name: &str| {
            out["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["artist"] == name)
                .unwrap()
                .clone()
        };
        assert_eq!(item("Miles Davis")["image_hash"], hash);
        assert!(item("John Coltrane").get("image_hash").is_none());
    }

    #[test]
    fn artist_images_answers_from_the_store_and_queues_the_rest() {
        let store = artist_store("op");
        let images = store.artists();
        images.set_enabled(true);
        let credit = crate::cover::artists::Credit {
            author: "Ann".into(),
            license: "CC BY 4.0".into(),
            license_url: "https://creativecommons.org/licenses/by/4.0".into(),
            page_url: "https://commons.wikimedia.org/wiki/File:G.jpg".into(),
        };
        let hash = images
            .store(
                "Gadiel",
                &crate::cover::test_jpeg_bytes(64, 64),
                "",
                crate::cover::artists::Source::Commons(credit.clone()),
            )
            .unwrap();
        let m = MockProviders::default();
        let out = dispatch(
            "library_artist_images",
            &json!({ "artists": ["gadiel", "Tico"] }),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            out,
            json!({
                "artists": [
                    {
                        "artist": "gadiel",
                        "image_hash": hash,
                        "image_source": "wikidata",
                        "image_credit": {
                            "author": "Ann",
                            "license": "CC BY 4.0",
                            "license_url": "https://creativecommons.org/licenses/by/4.0",
                            "page_url": "https://commons.wikimedia.org/wiki/File:G.jpg",
                        },
                    },
                    { "artist": "Tico" },
                ],
                "enabled": true,
            })
        );
        assert_eq!(images.next_queued().as_deref(), Some("Tico"));
        assert!(m.recorded().is_empty(), "MusicBee is never asked");
    }

    #[test]
    fn artist_images_says_when_downloading_is_off_and_bounds_a_request() {
        let store = artist_store("off");
        let m = MockProviders::default();
        let out = dispatch(
            "library_artist_images",
            &json!({ "artists": ["Tico"] }),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["enabled"], false);
        assert_eq!(store.artists().next_queued(), None);

        let too_many: Vec<String> = (0..=MAX_ARTIST_IMAGES).map(|i| i.to_string()).collect();
        let err = dispatch(
            "library_artist_images",
            &json!({ "artists": too_many }),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidField);
    }

    #[test]
    fn albums_carry_cover_hash_when_the_store_has_it() {
        use crate::cover::{cover_identifier, test_jpeg_bytes};
        use crate::store::Db;
        let dir = crate::test_dir::TestDir::new("v6-lib-albums");
        let path = dir.to_string_lossy().into_owned();
        let store = CoverStore::new(Db::open(&path), path.clone());
        let hash = store
            .cache_cover(
                &cover_identifier("Artist", "Album"),
                &test_jpeg_bytes(64, 64),
            )
            .unwrap();

        let m = MockProviders {
            browse_albums: Page {
                total: 1,
                offset: 0,
                limit: 0,
                data: vec![AlbumData {
                    album: "Album".into(),
                    artist: "Artist".into(),
                    count: 10,
                }],
            },
            ..Default::default()
        };
        let out = dispatch(
            "library_albums",
            &json!({}),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["items"][0]["cover_hash"], hash);
    }

    #[test]
    fn an_artists_albumless_group_has_no_cover() {
        use crate::cover::{cover_identifier, test_jpeg_bytes};
        use crate::store::Db;
        let dir = crate::test_dir::TestDir::new("v6-lib-albumless-group");
        let path = dir.to_string_lossy().into_owned();
        let store = CoverStore::new(Db::open(&path), path.clone());
        store
            .cache_cover(&cover_identifier("Artist", ""), &test_jpeg_bytes(64, 64))
            .unwrap();

        let m = MockProviders {
            browse_albums: Page {
                total: 1,
                offset: 0,
                limit: 0,
                data: vec![AlbumData {
                    album: String::new(),
                    artist: "Artist".into(),
                    count: 4,
                }],
            },
            ..Default::default()
        };
        let out = dispatch(
            "library_albums",
            &json!({}),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert!(out["items"][0].get("cover_hash").is_none());
    }

    #[test]
    fn tracks_flat_emits_typed_canonical_tracks() {
        let m = MockProviders {
            track_paths: vec!["a.mp3".into(), "b.mp3".into()],
            tracks_detailed: vec![
                TrackTags {
                    src: "a.mp3".into(),
                    title: "A".into(),
                    year: "2001".into(),
                    duration: "3:00".into(),
                    ..Default::default()
                },
                TrackTags {
                    src: "b.mp3".into(),
                    title: "B".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // No cache -> falls back to track_paths; typed fields come through track_json.
        let out = dispatch("library_tracks", &json!({}), &Ctx::new(&m))
            .unwrap()
            .unwrap();
        assert_eq!(out["total"], 2);
        assert_eq!(out["items"][0]["title"], "A");
        assert_eq!(out["items"][0]["year"], 2001);
        assert_eq!(out["items"][0]["duration_ms"], 180_000);
    }

    #[test]
    fn tracks_album_filter_takes_the_nav_path() {
        let m = MockProviders {
            album_tracks: vec![Track {
                src: "x.mp3".into(),
                ..Default::default()
            }],
            tracks_detailed: vec![TrackTags {
                src: "x.mp3".into(),
                title: "X".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = dispatch(
            "library_tracks",
            &json!({ "album": "Some Album" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["items"][0]["title"], "X");
        assert!(m.recorded().iter().any(|c| c.starts_with("album_tracks")));
    }

    #[test]
    fn radio_maps_the_provider_page() {
        let m = MockProviders {
            radio_stations: Page {
                total: 1,
                offset: 0,
                limit: 0,
                data: vec![RadioStation {
                    name: "Jazz FM".into(),
                    url: "http://x".into(),
                }],
            },
            ..Default::default()
        };
        let out = dispatch("library_radio", &json!({}), &Ctx::new(&m))
            .unwrap()
            .unwrap();
        assert_eq!(out["items"][0]["name"], "Jazz FM");
        assert_eq!(out["items"][0]["url"], "http://x");
    }

    #[test]
    fn play_all_calls_the_provider() {
        let m = MockProviders::default();
        let out = dispatch(
            "library_play_all",
            &json!({ "shuffled": true }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out, json!({}));
        assert!(m.recorded().iter().any(|c| c.starts_with("play_all")));
    }

    #[test]
    fn invalid_offset_type_is_invalid_field() {
        let m = MockProviders::default();
        let err = dispatch(
            "library_genres",
            &json!({ "offset": "nope" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, mbrc_wire::v6::ErrorCode::InvalidField);
    }

    #[test]
    fn unknown_op_is_not_in_this_domain() {
        let m = MockProviders::default();
        assert!(super::dispatch("player_status", &json!({}), &Ctx::new(&m)).is_none());
    }

    #[test]
    fn every_advertised_op_dispatches() {
        let m = MockProviders::default();
        for op in OPS {
            assert!(
                dispatch(op, &json!({}), &Ctx::new(&m)).is_some(),
                "advertised op {op} is not dispatched"
            );
        }
    }
}
