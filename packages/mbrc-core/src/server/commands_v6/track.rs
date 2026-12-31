//! V6 track domain: the canonical typed `track` schema.
//!
//! The schema the library, playlist and now-playing lists all share, plus the
//! by-path `track_get` and the content-addressed `cover_get` fetch (#136).
//!
//! The typed fields come from raw MusicBee tag strings (`TrackTags`), parsed here:
//! `year` and `original_year` (4-digit extracted from a possibly-full-date, each
//! as tagged: which one a client falls back to is its call), `duration_ms` (`m:ss`
//! parsed, #112), `rating` (comma-or-dot float, #114). `date_added` is already
//! ISO-8601 (formatted C#-side) and passes through.
//!
//! `artist`, `composer` and `genre` are arrays of the individual values (#139),
//! as the tag ops carry them. `artist_display` is MusicBee's display string,
//! which is the user's own text ("A feat. B") and cannot be rebuilt from them.

use crate::timestamp::UnixSecs;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use mbrc_wire::v6::ErrorCode;

use super::{Ctx, OpResult, V6Error, host_error, reply, req_str};
use crate::cover::artists::{ArtistImages, Picture};
use crate::cover::cover_identifier;
use crate::cover::store::{Artwork, CoverStore, PLAYING_KEY_PREFIX, track_cover_key};
use crate::credits::{self, Role};
use crate::metadata_cache::{CachedTags, MetadataCache, parse_year};
use crate::multi_value;
use crate::protocol::messages::{NowPlayingListTrack, TrackTags};
use crate::providers::prelude::*;

/// The op names this domain serves (advertised in the handshake capabilities).
pub const OPS: &[&str] = &["track_get", "cover_get"];

/// Dispatch a track/cover op. `None` if `op` is not in this domain.
pub fn dispatch(op: &str, data: &Value, ctx: &Ctx) -> Option<OpResult> {
    let Ctx {
        providers: p,
        cover_store,
        ..
    } = *ctx;
    Some(match op {
        "track_get" => track_get(data, p, cover_store),
        "cover_get" => cover_get(data, cover_store),
        _ => return None,
    })
}

fn track_get(data: &Value, p: &dyn Providers, cover_store: Option<&CoverStore>) -> OpResult {
    let src = req_str(data, "src")?;
    let tags = p
        .tracks_detailed_for_paths(vec![src.to_string()])
        .map_err(host_error)?
        .into_iter()
        .next()
        .ok_or_else(|| V6Error::new(ErrorCode::NotFound, format!("no track for src: {src}")))?;
    let cover_hash = Covers::new(cover_store, p).track(&tags);
    let images = cover_store.map(CoverStore::artists);
    reply(&Track::live(&tags, cover_hash, Credits::All(images)))
}

/// Content-addressed cover fetch (#136). Returns the image bytes (base64), a
/// `not_modified` marker when the client already holds this content, or a
/// `not_found` error.
fn cover_get(data: &Value, cover_store: Option<&CoverStore>) -> OpResult {
    let hash = req_str(data, "hash")?;
    if crate::cover::store::ContentHash::parse(hash).is_none() {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "hash",
            "hash must be a cover_hash this server handed out",
        ));
    }
    let client_hash = data
        .get("client_hash")
        .and_then(Value::as_str)
        .unwrap_or("");
    // etag short-circuit (same rule as the V4 `serve_cover`): the client already
    // has this exact content.
    if !client_hash.is_empty() && client_hash == hash {
        return reply(&Cover {
            hash,
            image: None,
            not_modified: Some(true),
        });
    }
    let store =
        cover_store.ok_or_else(|| V6Error::new(ErrorCode::NotFound, "cover store unavailable"))?;
    match store.read_cover_base64(hash) {
        Some(image) => reply(&Cover {
            hash,
            image: Some(image),
            not_modified: None,
        }),
        None => Err(V6Error::new(
            ErrorCode::NotFound,
            format!("no cover for hash: {hash}"),
        )),
    }
}

/// How long one answer may spend reading albumless tracks' artwork before the
/// rest of its tracks go without a `cover_hash`, to be read for a later page.
const READ_BUDGET: Duration = Duration::from_millis(500);

/// Resolves `cover_hash` for the tracks of one answer.
///
/// A track on an album takes the album's cover. A track with no album has a
/// cover of its own (#136), read the first time an answer carries it and kept
/// until its file changes: albumless tracks fold into one album per artist, so
/// that album's cover would answer for every single the artist has. The work is
/// bounded by the tracks a client is shown, never by the library.
pub(crate) struct Covers<'a> {
    store: Option<&'a CoverStore>,
    providers: &'a dyn Providers,
    deadline: Instant,
}

impl<'a> Covers<'a> {
    pub(crate) fn new(store: Option<&'a CoverStore>, providers: &'a dyn Providers) -> Self {
        Self {
            store,
            providers,
            deadline: Instant::now() + READ_BUDGET,
        }
    }

    pub(crate) fn track(&self, tags: &TrackTags) -> Option<String> {
        self.resolve(
            &tags.src,
            album_key_artist(&tags.album_artist, &tags.artist),
            &tags.album,
        )
    }

    pub(crate) fn cached(&self, tags: &CachedTags) -> Option<String> {
        self.resolve(
            &tags.src,
            album_key_artist(&tags.album_artist, &tags.artist),
            &tags.album,
        )
    }

    fn resolve(&self, src: &str, artist: &str, album: &str) -> Option<String> {
        if album.is_empty() {
            self.own(src)
        } else {
            album_cover_hash(self.store, artist, album)
        }
    }

    /// An albumless track's own cover. A file the core cannot see the modified
    /// time of, such as a stream, has none.
    fn own(&self, src: &str) -> Option<String> {
        self.item(&track_cover_key(src), src)
    }

    /// The cover kept under `key`, read from `src`'s artwork the first time and
    /// again whenever that file changes.
    ///
    /// The file is checked at most once per
    /// [`crate::cover::store::ITEM_RECHECK`], and not at all once
    /// the page's read budget is spent: a cached cover is then served as it is.
    pub(crate) fn item(&self, key: &str, src: &str) -> Option<String> {
        let store = self.store?;
        let cached = store.item_cover(key);
        let past_budget = Instant::now() >= self.deadline;
        if let Some(cover) = cached.as_ref().filter(|c| c.is_current(c.modified))
            && (past_budget || store.item_checked_recently(key))
        {
            return cover.hash.clone();
        }
        if past_budget {
            return None;
        }
        let modified = modified_secs(src)?;
        store.mark_item_checked(key);
        if let Some(cover) = cached.filter(|c| c.is_current(modified)) {
            return cover.hash;
        }
        let raw = match crate::server::track_artwork(self.providers, src) {
            Artwork::Found(raw) => Some(raw),
            Artwork::Missing => None,
            Artwork::Unavailable => return None,
        };
        store
            .cache_item_cover(key, raw.as_deref(), modified)
            .unwrap_or_else(|error| {
                tracing::debug!(src, %error, "track cover: store failed");
                None
            })
    }
}

/// The artist half of the album key: the album artist, else the artist.
pub(crate) fn album_key_artist<'t>(album_artist: &'t str, artist: &'t str) -> &'t str {
    if album_artist.is_empty() {
        artist
    } else {
        album_artist
    }
}

/// A file's modified time in unix seconds, as the cover build records it.
fn modified_secs(path: &str) -> Option<UnixSecs> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let secs = modified.duration_since(UNIX_EPOCH).ok()?.as_secs();
    i64::try_from(secs).ok().map(UnixSecs::new)
}

/// The `cover_hash` for the artwork MusicBee says is playing, which is not
/// always the album's.
///
/// A track whose own art differs from the record it is on - a compilation, a
/// podcast episode - gets the wrong picture from an album cache, or none. The
/// bytes announced for the playing track are already cached, so this costs no
/// host call: it stores them once and answers from the store after. Before
/// MusicBee has spoken, the track's usual cover answers.
pub(crate) fn playing_cover_hash(
    covers: &Covers<'_>,
    tags: &TrackTags,
    artwork_b64: &str,
) -> Option<String> {
    let usual = || covers.track(tags);
    let store = match covers.store {
        Some(store) => store,
        None => return usual(),
    };
    if artwork_b64.is_empty() {
        return usual();
    }
    let key = playing_artwork_key(&tags.src, artwork_b64);
    if let Some(hash) = store.hash_for(&key) {
        return Some(hash);
    }
    let Some(bytes) = crate::cover::from_base64(artwork_b64) else {
        return usual();
    };
    store.cache_playing_cover(&key, &bytes).ok().or_else(usual)
}

/// The key the playing track's announced artwork is kept under.
///
/// It names the bytes as well as the path: a radio station keeps one path while
/// each song brings its own artwork.
fn playing_artwork_key(src: &str, artwork_b64: &str) -> String {
    let mut hasher = DefaultHasher::new();
    artwork_b64.hash(&mut hasher);
    format!("{PLAYING_KEY_PREFIX}{src}#{:016x}", hasher.finish())
}

/// Resolve an album's `cover_hash` from its `(artist, album)` key - the shared
/// album-keyed lookup the library domain uses for album items too.
///
/// An artist's tracks with no album are a group, not a record: the picture
/// keyed for it is one single's, so the group has none.
pub(crate) fn album_cover_hash(
    store: Option<&CoverStore>,
    artist: &str,
    album: &str,
) -> Option<String> {
    if album.is_empty() {
        return None;
    }
    store?.hash_for(&cover_identifier(artist, album))
}

/// Which credits a track object lists.
#[derive(Clone, Copy)]
pub(crate) enum Credits<'a> {
    /// Everyone but performers. A list page carries it for every row, and an
    /// album's performer credits can run to dozens per track.
    Lead,
    /// Every credit, for a view of one track, each with its artist's
    /// `image_hash` when the store has a picture (#116). A lookup, never a fetch.
    All(Option<&'a ArtistImages>),
}

/// A credit as a track carries it, with its artist's picture on a view of one track.
#[derive(Debug, Serialize)]
pub(crate) struct CreditRow {
    #[serde(flatten)]
    pub credit: credits::Credit,
    #[serde(flatten)]
    pub picture: Option<Picture>,
}

/// `artist` and `artist_credits` from a `MultiArtist` value and the display
/// artist: the names a track is browsed under, and each credit with its role.
pub(crate) fn artists(
    raw: &str,
    display: &str,
    shown: Credits<'_>,
) -> (Vec<String>, Vec<CreditRow>) {
    let all = credits::or_display(raw, display);
    let names = credits::lead_names(&all)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let (every, images) = match shown {
        Credits::Lead => (false, None),
        Credits::All(images) => (true, images),
    };
    let listed = all
        .into_iter()
        .filter(|c| every || c.role != Role::Performer)
        .map(|credit| CreditRow {
            picture: images.and_then(|images| images.picture(&credit.name)),
            credit,
        })
        .collect();
    (names, listed)
}

/// The composers in a `MultiComposer` value, split the way the `composer` tag
/// op splits it, without any role marker.
fn composer_names(raw: &str) -> Vec<&str> {
    multi_value::values(raw)
        .map(|v| v.trim_start_matches(char::is_control).trim())
        .filter(|v| !v.is_empty())
        .collect()
}

/// A `cover_get` reply: the image, or `not_modified` when the client holds it.
#[derive(Serialize)]
struct Cover<'a> {
    hash: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    not_modified: Option<bool>,
}

/// The canonical V6 `track`: base fields always present, the five typed fields
/// `null` when unknown, `cover_hash` omitted when absent.
///
/// Field order is wire order. Every domain builds its tracks through one of the
/// constructors below, so a live read and a cached one cannot differ in shape.
#[derive(Debug, Serialize)]
pub(crate) struct Track<'a> {
    pub src: &'a str,
    pub artist: Vec<String>,
    pub artist_display: &'a str,
    pub artist_credits: Vec<CreditRow>,
    pub title: &'a str,
    pub album: &'a str,
    pub album_artist: &'a str,
    pub track_no: i32,
    pub disc_no: i32,
    pub genre: Vec<&'a str>,
    pub composer: Vec<&'a str>,
    pub year: Option<i64>,
    pub original_year: Option<i64>,
    pub duration_ms: Option<i64>,
    pub rating: Option<f64>,
    pub date_added: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_hash: Option<String>,
}

impl<'a> Track<'a> {
    /// From the host's raw tags, parsing what arrives as text.
    pub(crate) fn live(
        tags: &'a TrackTags,
        cover_hash: Option<String>,
        shown: Credits<'_>,
    ) -> Self {
        let (artist, artist_credits) = artists(&tags.multi_artist, &tags.artist, shown);
        Self {
            src: &tags.src,
            artist,
            artist_display: &tags.artist,
            artist_credits,
            title: &tags.title,
            album: &tags.album,
            album_artist: &tags.album_artist,
            track_no: tags.track_no,
            disc_no: tags.disc_no,
            genre: multi_value::list(multi_value::preferred_genres(&tags.genre, &tags.genres)),
            composer: composer_names(&tags.multi_composer),
            year: parse_year(&tags.year).map(i64::from),
            original_year: parse_year(&tags.original_year).map(i64::from),
            duration_ms: parse_duration_ms(&tags.duration),
            rating: TrackRating::from_tag(&tags.rating).and_then(TrackRating::number),
            date_added: non_empty(&tags.date_added),
            cover_hash,
        }
    }

    /// From a queue entry the library cannot describe: its basic fields only.
    pub(crate) fn basic(entry: &'a NowPlayingListTrack) -> Self {
        let (artist, artist_credits) = artists("", &entry.artist, Credits::Lead);
        Self {
            src: &entry.path,
            artist,
            artist_display: &entry.artist,
            artist_credits,
            title: &entry.title,
            album: &entry.album,
            album_artist: &entry.album_artist,
            track_no: 0,
            disc_no: 0,
            genre: Vec::new(),
            composer: Vec::new(),
            year: None,
            original_year: None,
            duration_ms: None,
            rating: None,
            date_added: None,
            cover_hash: None,
        }
    }

    /// From a cached row, which holds what the host already parsed.
    pub(crate) fn cached(tags: &'a CachedTags, cover_hash: Option<String>) -> Self {
        let (artist, artist_credits) = artists(&tags.multi_artist, &tags.artist, Credits::Lead);
        Self {
            src: &tags.src,
            artist,
            artist_display: &tags.artist,
            artist_credits,
            title: &tags.title,
            album: &tags.album,
            album_artist: &tags.album_artist,
            track_no: tags.track_no,
            disc_no: tags.disc_no,
            genre: multi_value::list(&tags.genre),
            composer: composer_names(&tags.multi_composer),
            year: tags.year.map(i64::from),
            original_year: tags.original_year.map(i64::from),
            duration_ms: tags.duration_ms,
            rating: tags.rating.and_then(TrackRating::number),
            date_added: non_empty(&tags.date_added),
            cover_hash,
        }
    }
}

/// [`Track::live`] as JSON, for the tests that index a track by key.
#[cfg(test)]
pub(crate) fn track_json(tags: &TrackTags, cover_hash: Option<&str>, shown: Credits<'_>) -> Value {
    super::to_json(&Track::live(tags, cover_hash.map(str::to_owned), shown))
}

/// [`Track::cached`] as JSON, for the tests that hold it against [`track_json`].
#[cfg(test)]
pub(crate) fn cached_track_json(tags: &CachedTags, cover_hash: Option<&str>) -> Value {
    super::to_json(&Track::cached(tags, cover_hash.map(str::to_owned)))
}

/// The tags for a set of paths, answered from the shared cache and asked of the
/// host only for what the cache does not hold.
///
/// The cache is the one the library browse paths fill, so a playlist or queue of
/// tracks a client has already browsed costs no host call at all. What the host
/// does answer is written back, so the second read of a cold list is warm.
pub(crate) fn tags_for_paths(
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    paths: &[String],
) -> Result<Vec<CachedTags>, V6Error> {
    let mut hits: Vec<CachedTags> = Vec::new();
    let mut misses: Vec<String> = Vec::new();
    for path in paths {
        match cache.and_then(|c| c.track_tags(path)) {
            Some(cached) => hits.push(cached),
            None => misses.push(path.clone()),
        }
    }
    if misses.is_empty() {
        return Ok(hits);
    }
    let fetched = p.tracks_detailed_for_paths(misses).map_err(host_error)?;
    let filled: Vec<CachedTags> = fetched.iter().map(CachedTags::from).collect();
    if let Some(cache) = cache {
        cache.put_track_tags(&filled);
    }
    hits.extend(filled);
    Ok(hits)
}

/// [`tags_for_paths`] keyed by path, for a caller that keeps its own order.
pub(crate) fn tags_by_path(
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    paths: &[String],
) -> Result<HashMap<String, CachedTags>, V6Error> {
    Ok(tags_for_paths(p, cache, paths)?
        .into_iter()
        .map(|t| (t.src.clone(), t))
        .collect())
}

fn non_empty(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

pub(crate) use crate::metadata_cache::parse_duration_ms;
use crate::providers::TrackRating;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::cover::test_jpeg_bytes;
    use crate::providers::MockProviders;
    use crate::store::Db;

    fn tags() -> TrackTags {
        TrackTags {
            src: "C:\\Music\\song.mp3".into(),
            artist: "Artist".into(),
            title: "Title".into(),
            album: "Album".into(),
            album_artist: "Album Artist".into(),
            track_no: 4,
            disc_no: 1,
            genre: "Rock".into(),
            genres: String::new(),
            multi_artist: "Artist".into(),
            multi_composer: String::new(),
            year: "12/03/2007".into(),
            original_year: "1998".into(),
            duration: "4:17".into(),
            rating: "3,5".into(),
            date_added: "2025-07-09T01:27:00Z".into(),
        }
    }

    #[test]
    fn v6_prefers_the_genre_list_while_legacy_keeps_the_display_field() {
        let mut t = tags();
        for (genres, expected) in [
            ("Jazz\0Fusion", json!(["Jazz", "Fusion"])),
            (" ; \0 ", json!(["Rock"])),
            ("", json!(["Rock"])),
        ] {
            t.genres = genres.into();
            let cached = CachedTags::from(&t);
            assert_eq!(track_json(&t, None, Credits::Lead)["genre"], expected);
            assert_eq!(cached_track_json(&cached, None)["genre"], expected);
            assert_eq!(
                crate::protocol::messages::Track::from(&cached).genre,
                "Rock"
            );
        }
    }

    #[test]
    fn parsers_cover_the_documented_cases() {
        assert_eq!(parse_year("12/03/2007"), Some(2007));
        assert_eq!(parse_year("2007"), Some(2007));
        assert_eq!(parse_year("07"), None);
        assert_eq!(parse_year(""), None);

        assert_eq!(parse_duration_ms("4:17"), Some(257_000));
        assert_eq!(parse_duration_ms("1:02:03"), Some(3_723_000));
        assert_eq!(parse_duration_ms("45"), Some(45_000));
        assert_eq!(parse_duration_ms(""), None);
        assert_eq!(parse_duration_ms("0:00"), None);
        assert_eq!(parse_duration_ms("nope"), None);
    }

    /// The two builders answer for the same track, so a client cannot tell
    /// whether the cache or the host filled its page.
    #[test]
    fn cached_and_live_tracks_agree() {
        let live = TrackTags {
            src: "C:/m/a.mp3".into(),
            artist: "Artist".into(),
            title: "Title".into(),
            album: "Album".into(),
            album_artist: "AlbumArtist".into(),
            track_no: 3,
            disc_no: 1,
            genre: "Rock; Metal".into(),
            genres: String::new(),
            multi_artist: "A\0B".into(),
            multi_composer: "C\0D".into(),
            year: "12/03/2007".into(),
            original_year: "1998-05-01".into(),
            duration: "3:45".into(),
            rating: "3.5".into(),
            date_added: "2024-01-02T03:04:05Z".into(),
        };
        let cached = CachedTags::from(&live);
        assert_eq!(
            track_json(&live, None, Credits::Lead),
            cached_track_json(&cached, None)
        );
        assert_eq!(
            track_json(&live, Some("abc"), Credits::Lead),
            cached_track_json(&cached, Some("abc"))
        );
    }

    #[test]
    fn live_and_cached_tracks_preserve_bomb_and_clear() {
        for (raw, expected) in [
            ("0", serde_json::json!(0.0)),
            ("", serde_json::Value::Null),
            ("3,5", serde_json::json!(3.5)),
            ("7", serde_json::Value::Null),
        ] {
            let mut live = tags();
            live.rating = raw.into();
            let cached = CachedTags::from(&live);
            assert_eq!(track_json(&live, None, Credits::Lead)["rating"], expected);
            assert_eq!(cached_track_json(&cached, None)["rating"], expected);
        }
    }

    #[test]
    fn cached_and_live_tracks_agree_on_malformed_tags() {
        for (rating, duration) in [
            ("6", "3:45"),
            ("3.7", "3:45"),
            ("-2", "1:-30"),
            ("4", "99999999999999999:00"),
            ("4,5", "-0:10"),
            ("4", "0:00"),
        ] {
            let live = TrackTags {
                src: "C:/m/odd.mp3".into(),
                rating: rating.into(),
                duration: duration.into(),
                ..Default::default()
            };
            assert_eq!(
                track_json(&live, None, Credits::Lead),
                cached_track_json(&CachedTags::from(&live), None),
                "rating {rating}, duration {duration}"
            );
        }
    }

    /// An unknown tag is `null` on both sides rather than a zero that reads as
    /// a real value.
    #[test]
    fn cached_and_live_tracks_agree_when_tags_say_nothing() {
        let live = TrackTags {
            src: "C:/m/b.mp3".into(),
            ..Default::default()
        };
        let cached = CachedTags::from(&live);
        let out = cached_track_json(&cached, None);
        assert_eq!(track_json(&live, None, Credits::Lead), out);
        assert!(out["year"].is_null());
        assert!(out["original_year"].is_null());
        assert!(out["duration_ms"].is_null());
        assert!(out["rating"].is_null());
        assert!(out["date_added"].is_null());
    }

    /// A remaster carries the year it was reissued and the year the record first
    /// came out; each is reported as tagged, with no fallback between them.
    #[test]
    fn original_year_is_reported_apart_from_year() {
        let years = |year: &str, original: &str| {
            let mut t = tags();
            t.year = year.into();
            t.original_year = original.into();
            let v = track_json(&t, None, Credits::Lead);
            assert_eq!(v, cached_track_json(&CachedTags::from(&t), None));
            (v["year"].clone(), v["original_year"].clone())
        };
        assert_eq!(years("2017", "1998"), (json!(2017), json!(1998)));
        assert_eq!(years("2017", ""), (json!(2017), Value::Null));
        assert_eq!(years("", "1998"), (Value::Null, json!(1998)));
        assert_eq!(years("2017", "12/03/1998"), (json!(2017), json!(1998)));
        assert_eq!(years("2017", "[1998]"), (json!(2017), json!(1998)));
    }

    #[test]
    fn track_json_is_typed_and_omits_cover_hash_when_absent() {
        let v = track_json(&tags(), None, Credits::Lead);
        assert_eq!(v["src"], "C:\\Music\\song.mp3");
        assert_eq!(v["track_no"], 4);
        assert_eq!(v["year"], 2007);
        assert_eq!(v["original_year"], 1998);
        assert_eq!(v["duration_ms"], 257_000);
        assert_eq!(v["rating"], 3.5);
        assert_eq!(v["date_added"], "2025-07-09T01:27:00Z");
        assert!(v.get("cover_hash").is_none());
    }

    /// The display string is prose ("A feat. B") a client cannot split, so the
    /// names come from MusicBee's own list of them, guests included.
    #[test]
    fn multi_value_fields_are_arrays_beside_the_display_artist() {
        let mut t = tags();
        t.artist = "Gadiel feat. Yandel & Franco".into();
        t.multi_artist = "Gadiel\0\u{1}Yandel\0\u{1}Franco\0".into();
        t.multi_composer = "Tainy\0Luny".into();
        t.genre = "Reggaeton; Latin".into();
        let v = track_json(&t, None, Credits::Lead);
        assert_eq!(v["artist"], json!(["Gadiel", "Yandel", "Franco"]));
        assert_eq!(v["artist_display"], "Gadiel feat. Yandel & Franco");
        assert_eq!(
            v["artist_credits"],
            json!([
                { "name": "Gadiel", "role": "artist" },
                { "name": "Yandel", "role": "guest" },
                { "name": "Franco", "role": "guest" },
            ])
        );
        assert_eq!(v["composer"], json!(["Tainy", "Luny"]));
        assert_eq!(v["genre"], json!(["Reggaeton", "Latin"]));
    }

    /// A list page sends every row, and some albums credit dozens of performers
    /// per track; one track's own view shows them all.
    #[test]
    fn performers_are_credited_only_where_one_track_is_shown() {
        let mut t = tags();
        t.artist = "Eluveitie".into();
        t.multi_artist = "Eluveitie\0\u{2}Tommy Vetterli (engineer)\0".into();
        let lead = track_json(&t, None, Credits::Lead);
        assert_eq!(lead["artist"], json!(["Eluveitie"]));
        assert_eq!(
            lead["artist_credits"],
            json!([{ "name": "Eluveitie", "role": "artist" }])
        );
        let all = track_json(&t, None, Credits::All(None));
        assert_eq!(
            all["artist_credits"][1],
            json!({ "name": "Tommy Vetterli", "role": "performer", "detail": "engineer" })
        );
    }

    /// The `composer` tag op splits on `;` as well as NUL; a track must name
    /// the same composers the editor shows.
    #[test]
    fn composers_split_the_way_the_tag_editor_splits_them() {
        let mut t = tags();
        t.multi_composer = "Tainy; Luny".into();
        assert_eq!(
            track_json(&t, None, Credits::Lead)["composer"],
            json!(["Tainy", "Luny"])
        );
    }

    #[test]
    fn an_unset_multi_value_field_is_an_empty_array() {
        let v = track_json(&TrackTags::default(), None, Credits::Lead);
        assert_eq!(v["artist"], json!([]));
        assert_eq!(v["artist_display"], "");
        assert_eq!(v["artist_credits"], json!([]));
        assert_eq!(v["composer"], json!([]));
        assert_eq!(v["genre"], json!([]));
    }

    #[test]
    fn a_track_without_a_list_of_names_is_named_by_its_display_artist() {
        let mut t = tags();
        t.artist = "Wisin & Yandel".into();
        t.multi_artist = String::new();
        assert_eq!(
            track_json(&t, None, Credits::Lead)["artist"],
            json!(["Wisin & Yandel"])
        );
    }

    #[test]
    fn track_json_nulls_unknown_typed_fields() {
        let mut t = tags();
        t.year = String::new();
        t.duration = String::new();
        t.rating = "invalid".into();
        t.date_added = String::new();
        let v = track_json(&t, Some("abc123"), Credits::Lead);
        assert!(v["year"].is_null());
        assert!(v["duration_ms"].is_null());
        assert!(v["rating"].is_null());
        assert!(v["date_added"].is_null());
        assert_eq!(v["cover_hash"], "abc123");
    }

    #[test]
    fn track_get_reads_tags_and_resolves_cover_hash() {
        let dir = crate::test_dir::TestDir::new("v6-track-get");
        let path = dir.to_string_lossy().into_owned();
        let store = CoverStore::new(Db::open(&path), path.clone());
        // Seed the album cover under the same key track_get will resolve.
        let key = cover_identifier("Album Artist", "Album");
        let hash = store.cache_cover(&key, &test_jpeg_bytes(200, 200)).unwrap();

        let m = MockProviders {
            tracks_detailed: vec![tags()],
            ..Default::default()
        };
        let out = dispatch(
            "track_get",
            &json!({ "src": r"C:\Music\song.mp3" }),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["title"], "Title");
        assert_eq!(out["cover_hash"], hash);
    }

    #[test]
    fn a_credit_carries_its_artists_picture_only_when_one_is_stored() {
        let store = crate::cover::test_cover_store("v6-track-artist-image");
        let hash = store
            .artists()
            .store(
                "Gadiel",
                &test_jpeg_bytes(64, 64),
                "",
                crate::cover::artists::Source::MusicBee,
            )
            .unwrap();
        let mut t = tags();
        t.multi_artist = "Tico\0\u{1}Gadiel\0".into();
        let m = MockProviders {
            tracks_detailed: vec![t],
            ..Default::default()
        };
        let out = dispatch(
            "track_get",
            &json!({ "src": r"C:\Music\song.mp3" }),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert!(out["artist_credits"][0].get("image_hash").is_none());
        assert_eq!(out["artist_credits"][1]["name"], "Gadiel");
        assert_eq!(out["artist_credits"][1]["image_hash"], hash);
    }

    /// The album cache answers for a record, not for what is playing: a podcast
    /// episode or a compilation track has art of its own and no album entry.
    #[test]
    fn the_playing_track_is_hashed_by_its_own_artwork() {
        let dir = crate::test_dir::TestDir::new("v6-playing-cover");
        let path = dir.to_string_lossy().into_owned();
        let store = CoverStore::new(Db::open(&path), path.clone());
        let artwork = crate::cover::to_base64(&test_jpeg_bytes(120, 120));

        let mut tags = tags();
        tags.album = "An Album Nothing Cached".into();
        let m = MockProviders::default();
        let covers = Covers::new(Some(&store), &m);
        let hash = playing_cover_hash(&covers, &tags, &artwork).unwrap();

        assert!(store.read_cover_bytes(&hash).is_some());
        // Answered from the store the second time, so a client polling the
        // playing track does not re-hash the same image on every read.
        assert_eq!(playing_cover_hash(&covers, &tags, &artwork), Some(hash));
    }

    /// A station plays every song under its own path, so the path alone would
    /// pin the first song's picture to all that follow.
    #[test]
    fn a_stream_gets_each_songs_artwork_and_keeps_only_the_latest() {
        let dir = crate::test_dir::TestDir::new("v6-playing-cover-stream");
        let path = dir.to_string_lossy().into_owned();
        let store = CoverStore::new(Db::open(&path), path.clone());
        let mut tags = tags();
        tags.src = "http://radio.example/stream.pls".into();
        tags.album = String::new();
        let m = MockProviders::default();
        let covers = Covers::new(Some(&store), &m);

        let first_song = crate::cover::to_base64(&test_jpeg_bytes(120, 120));
        let second_song = crate::cover::to_base64(&test_jpeg_bytes(90, 90));
        let first = playing_cover_hash(&covers, &tags, &first_song).unwrap();
        let second = playing_cover_hash(&covers, &tags, &second_song).unwrap();

        assert_ne!(first, second);
        assert_eq!(store.cached_count(), 1);
    }

    /// Before MusicBee has announced the artwork there is nothing to hash, and
    /// the album it belongs to is a better answer than a blank pane.
    #[test]
    fn without_announced_artwork_the_album_answers() {
        let dir = crate::test_dir::TestDir::new("v6-playing-cover-album");
        let path = dir.to_string_lossy().into_owned();
        let store = CoverStore::new(Db::open(&path), path.clone());
        let tags = tags();
        let album = store
            .cache_cover(
                &cover_identifier(&tags.album_artist, &tags.album),
                &test_jpeg_bytes(200, 200),
            )
            .unwrap();

        let m = MockProviders::default();
        let covers = Covers::new(Some(&store), &m);
        assert_eq!(playing_cover_hash(&covers, &tags, ""), Some(album));
    }

    /// A store, and an albumless track whose file exists, under a fresh dir.
    fn albumless(name: &str) -> (crate::test_dir::TestDir, CoverStore, TrackTags) {
        let dir = crate::test_dir::TestDir::new(&format!("v6-albumless-{name}"));
        let src = dir.join("single.mp3");
        std::fs::write(&src, b"audio").unwrap();
        let store = CoverStore::open_at(&dir);
        let mut tags = tags();
        tags.src = src.to_string_lossy().into_owned();
        tags.album = String::new();
        (dir, store, tags)
    }

    fn artwork_reads(m: &MockProviders) -> usize {
        m.recorded()
            .iter()
            .filter(|call| call.starts_with("artwork_raw"))
            .count()
    }

    #[test]
    fn an_albumless_track_has_its_own_cover_not_its_artists_singles() {
        let (_dir, store, tags) = albumless("own");
        let artists_singles = store
            .cache_cover(
                &cover_identifier(&tags.album_artist, ""),
                &test_jpeg_bytes(200, 200),
            )
            .unwrap();
        let m = MockProviders {
            artwork_raw: test_jpeg_bytes(90, 90),
            ..Default::default()
        };

        let own = Covers::new(Some(&store), &m).track(&tags).unwrap();

        assert_ne!(own, artists_singles);
        assert!(store.read_cover_bytes(&own).is_some());
    }

    #[test]
    fn an_albumless_cover_is_read_once_until_its_changed_file_is_checked_again() {
        let (_dir, store, tags) = albumless("once");
        let m = MockProviders {
            artwork_raw: test_jpeg_bytes(90, 90),
            ..Default::default()
        };
        let first = Covers::new(Some(&store), &m).track(&tags);
        assert_eq!(Covers::new(Some(&store), &m).track(&tags), first);
        assert_eq!(artwork_reads(&m), 1);

        let later = std::time::SystemTime::now() + Duration::from_secs(120);
        std::fs::File::options()
            .write(true)
            .open(&tags.src)
            .unwrap()
            .set_modified(later)
            .unwrap();
        Covers::new(Some(&store), &m).track(&tags);
        assert_eq!(
            artwork_reads(&m),
            1,
            "the file was checked within the window"
        );

        store.forget_item_checks();
        Covers::new(Some(&store), &m).track(&tags);
        assert_eq!(artwork_reads(&m), 2, "a changed file is read again");
    }

    #[test]
    fn past_the_read_budget_a_cached_albumless_cover_is_served_unchecked() {
        let (_dir, store, tags) = albumless("budget-cached");
        let m = MockProviders {
            artwork_raw: test_jpeg_bytes(90, 90),
            ..Default::default()
        };
        let first = Covers::new(Some(&store), &m).track(&tags);
        store.forget_item_checks();
        std::fs::remove_file(&tags.src).unwrap();
        let spent = Covers {
            store: Some(&store),
            providers: &m,
            deadline: Instant::now(),
        };
        assert_eq!(
            spent.track(&tags),
            first,
            "no stat, so the gone file is not noticed"
        );
    }

    #[test]
    fn an_albumless_track_without_artwork_is_not_asked_again() {
        let (_dir, store, tags) = albumless("none");
        let m = MockProviders::default(); // no artwork
        assert_eq!(Covers::new(Some(&store), &m).track(&tags), None);
        assert_eq!(Covers::new(Some(&store), &m).track(&tags), None);
        assert_eq!(artwork_reads(&m), 1);
    }

    #[test]
    fn past_the_read_budget_an_albumless_track_waits_for_a_later_page() {
        let (_dir, store, tags) = albumless("budget");
        let m = MockProviders {
            artwork_raw: test_jpeg_bytes(90, 90),
            ..Default::default()
        };
        let spent = Covers {
            store: Some(&store),
            providers: &m,
            deadline: Instant::now(),
        };
        assert_eq!(spent.track(&tags), None);
        assert_eq!(artwork_reads(&m), 0);
        assert!(Covers::new(Some(&store), &m).track(&tags).is_some());
    }

    #[test]
    fn a_stream_with_no_album_has_no_cover_and_costs_no_read() {
        let (_dir, store, mut tags) = albumless("stream");
        tags.src = "http://radio.example/stream".into();
        let m = MockProviders {
            artwork_raw: test_jpeg_bytes(90, 90),
            ..Default::default()
        };
        assert_eq!(Covers::new(Some(&store), &m).track(&tags), None);
        assert_eq!(artwork_reads(&m), 0);
    }

    #[test]
    fn track_get_unknown_src_is_not_found() {
        let m = MockProviders::default(); // empty tracks_detailed
        let err = dispatch("track_get", &json!({ "src": "x" }), &Ctx::new(&m))
            .unwrap()
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn cover_get_reads_only_the_cover_store() {
        let dir = crate::test_dir::TestDir::new("v6-cover-get-escape");
        let path = dir.to_string_lossy().into_owned();
        let store = CoverStore::new(Db::open(&path), path.clone());
        store
            .cache_cover(&cover_identifier("A", "B"), &test_jpeg_bytes(20, 20))
            .unwrap();
        std::fs::write(dir.join("secret.txt"), b"not a cover").unwrap();
        let m = MockProviders::default();
        let outside = dir.join("secret.txt").to_string_lossy().into_owned();
        for hash in [outside.as_str(), "../../secret.txt", "..", "ABCDEF"] {
            let err = dispatch(
                "cover_get",
                &json!({ "hash": hash }),
                &Ctx {
                    cover_store: Some(&store),
                    ..Ctx::new(&m)
                },
            )
            .unwrap()
            .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidField, "{hash}");
        }
    }

    #[test]
    fn cover_get_hit_not_modified_and_miss() {
        let dir = crate::test_dir::TestDir::new("v6-cover-get");
        let path = dir.to_string_lossy().into_owned();
        let store = CoverStore::new(Db::open(&path), path.clone());
        let hash = store
            .cache_cover(&cover_identifier("A", "B"), &test_jpeg_bytes(200, 200))
            .unwrap();
        let m = MockProviders::default();

        // Hit -> image.
        let out = dispatch(
            "cover_get",
            &json!({ "hash": hash }),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["hash"], hash);
        assert!(out["image"].as_str().unwrap().len() > 10);

        // client_hash == hash -> not_modified (no image).
        let nm = dispatch(
            "cover_get",
            &json!({ "hash": hash, "client_hash": hash }),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(nm["not_modified"], true);
        assert!(nm.get("image").is_none());

        // Unknown hash -> not_found.
        let err = dispatch(
            "cover_get",
            &json!({ "hash": "da39a3ee5e6b4b0d3255bfef95601890afd80709" }),
            &Ctx {
                cover_store: Some(&store),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn unknown_op_is_not_in_this_domain() {
        let m = MockProviders::default();
        assert!(dispatch("player_status", &json!({}), &Ctx::new(&m)).is_none());
    }
}
