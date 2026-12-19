//! Command dispatch: maps a wire context to its handler. Handlers are near-pure
//! functions of `(data, &impl Providers) -> HandlerResult`; the connection layer
//! frames the replies and writes them.
//!
//! Adding a command is a 3-line change: a `CommandType`/`QueryType` slot, a
//! handler fn, and one arm here (plus its name in `DISPATCHED_CONTEXTS`, which
//! the `handler_audit` test checks against the maintained V4 surface).

pub mod library;
pub mod nowplaying_list;
pub mod player;
pub mod playlists;
pub mod system;
pub mod track;

use serde_json::Value;

use crate::cover::store::CoverStore;
use crate::metadata_cache::MetadataCache;
use crate::nowplaying::NowPlayingCache;
use crate::protocol::messages::{
    Cover, LastfmStatus, Lyrics, PlayerState, TrackDetails, TrackInfo,
};
use crate::protocol::version::ProtocolVersion;
use crate::providers::prelude::*;
use crate::server::path_guard::KnownServers;
use crate::wire::WireCodec;

pub use crate::protocol::Platform;

/// Per-dispatch context handed to handlers: the provider boundary, the
/// negotiated protocol version (which selects the wire formatter), the client
/// platform, and (in production) the now-playing cache.
///
/// Handlers format through `ctx.wire()` and never name a version, so adding V6
/// is purely a new formatter. Now-playing reads go through the `now_*` helpers,
/// which serve from the cache when it is present (no FFI) and fall back to the
/// provider otherwise, so unit tests still exercise the provider path.
pub struct Ctx<'a> {
    pub providers: &'a dyn Providers,
    pub version: ProtocolVersion,
    pub platform: Platform,
    pub now_playing: Option<&'a NowPlayingCache>,
    /// The album cover cache, when wired (production). Absent in handler unit
    /// tests, where the cover handlers fall back to the provider methods.
    pub cover_store: Option<&'a CoverStore>,
    /// The library metadata cache, when wired (production). Absent in handler
    /// unit tests, where the browse/nav handlers go straight to the provider.
    pub metadata_cache: Option<&'a MetadataCache>,
}

impl<'a> Ctx<'a> {
    fn edit_queue<T>(&self, edit: impl FnOnce() -> T) -> T {
        NowPlayingCache::edit_queue(self.now_playing, edit)
    }

    pub fn new(providers: &'a dyn Providers, version: ProtocolVersion) -> Self {
        Self {
            providers,
            version,
            platform: Platform::Unknown,
            now_playing: None,
            cover_store: None,
            metadata_cache: None,
        }
    }

    /// Sets the client platform (from the handshake). Builder-style so existing
    /// two-arg `Ctx::new` call sites (tests) are unaffected.
    pub fn with_platform(mut self, platform: Platform) -> Self {
        self.platform = platform;
        self
    }

    /// Attaches the now-playing cache (production wiring). Builder-style.
    pub fn with_now_playing(mut self, cache: &'a NowPlayingCache) -> Self {
        self.now_playing = Some(cache);
        self
    }

    /// Attaches the album cover cache (production wiring). Builder-style.
    pub fn with_cover_store(mut self, store: &'a CoverStore) -> Self {
        self.cover_store = Some(store);
        self
    }

    /// Attaches the library metadata cache (production wiring). Builder-style.
    pub fn with_metadata_cache(mut self, cache: &'a MetadataCache) -> Self {
        self.metadata_cache = Some(cache);
        self
    }

    /// The path guard's snapshot of known servers, when the metadata cache is wired.
    pub fn known_servers(&self) -> Option<&'a KnownServers> {
        self.metadata_cache.map(MetadataCache::known_servers)
    }

    /// The wire codec for the negotiated protocol version.
    pub fn wire(&self) -> &'static dyn WireCodec {
        self.version.codec()
    }

    /// ── Cached now-playing reads (fall back to the provider when uncached) ──
    ///
    /// # Errors
    /// The provider could not read the current track.
    pub fn now_track_info(&self) -> Result<TrackInfo, String> {
        match self.now_playing {
            Some(c) => Ok(c.track_info()),
            None => self.providers.track_info().map_err(String::from),
        }
    }
    pub fn now_track_details(&self) -> Result<TrackDetails, String> {
        match self.now_playing {
            Some(c) => Ok(c.track_details()),
            None => self.providers.track_details().map_err(String::from),
        }
    }
    pub fn now_cover(&self) -> Result<Cover, String> {
        match self.now_playing {
            Some(c) => Ok(c.cover()),
            None => self.providers.cover().map_err(String::from),
        }
    }
    pub fn now_lyrics(&self) -> Result<Lyrics, String> {
        match self.now_playing {
            Some(c) => Ok(c.lyrics()),
            None => self.providers.lyrics().map_err(String::from),
        }
    }
    pub fn now_rating(&self) -> Result<String, String> {
        match self.now_playing {
            Some(c) => Ok(c.rating()),
            None => self.providers.rating().map_err(String::from),
        }
    }
    pub fn now_lfm(&self) -> Result<LastfmStatus, String> {
        match self.now_playing {
            Some(c) => Ok(c.lfm()),
            None => self.providers.lfm_rating().map_err(String::from),
        }
    }
    pub fn now_player(&self) -> Result<PlayerState, String> {
        match self.now_playing {
            Some(c) => Ok(c.player()),
            None => self.providers.player_state().map_err(String::from),
        }
    }
}

/// A single reply frame: `(context, data)`. The caller applies CRLF framing.
pub type Reply = (String, Value);

/// A handler's result: reply frames, or an error (logged; no reply sent).
pub type HandlerResult = Result<Vec<Reply>, String>;

/// The page a V4 library list gets when the request names no positive `limit`.
///
/// The C# core that the Rust one replaced defaulted to this, and no shipped
/// client relies on it: every traced client sends an explicit limit.
pub const LIST_PAGE: i32 = 4000;

/// The default page for the now-playing list and for album covers, whose items
/// are heavier. Covers are what clients page 100 at a time.
pub const SHORT_PAGE: i32 = 100;

/// `{offset, limit}` from a V4 list request, with a missing, zero or negative
/// `limit` replaced by `default_limit` rather than read as "everything".
pub fn page_request(data: &Value, default_limit: i32) -> (i32, i32) {
    let (offset, limit) = pagination(data);
    (offset, if limit > 0 { limit } else { default_limit })
}

/// Extract `{offset, limit}` from a paginated request payload (0 when absent).
///
/// Values outside `i32` saturate rather than truncate. A cast would wrap
/// `u32::MAX - 5` to `-6`, which the store then clamps to 0, so a request far
/// past the end of the library answered with its first page.
fn pagination(data: &Value) -> (i32, i32) {
    let field = |key: &str| {
        data.get(key)
            .and_then(Value::as_i64)
            .map_or(0, |v| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32)
    };
    (field("offset"), field("limit"))
}

// ── Lenient value coercion (C# parity) ──
//
// `JToken.ToObject<T>()` coerced across JSON types and V4 clients rely on it:
// iOS sends the rating as a bare number, which exact accessors would drop.

/// A settable string: a JSON string, or a number rendered to its text form (C#
/// `GetDataOrDefault<string>()` coerced `5` -> "5").
///
/// `null`/absent -> `None`, which the handlers treat as a query rather than a
/// set.
pub fn as_set_string(data: &Value) -> Option<String> {
    match data {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// An integer from a JSON number or a numeric string (C# `TryGetData<int>()`
/// coerced "50" -> 50). Non-numeric input -> `None`.
pub fn as_int_lenient(data: &Value) -> Option<i64> {
    data.as_i64()
        .or_else(|| data.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
}

/// A bool from a JSON bool, `"true"`/`"false"` (case-insensitive), or `1`/`0`
/// (C# `TryGetData<bool>()` coerced all three). Anything else -> `None`.
pub fn as_bool_lenient(data: &Value) -> Option<bool> {
    match data {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_i64().map(|i| i != 0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Serializes a DTO as the reply on `context`.
///
/// # Errors
/// The DTO could not be serialized to JSON.
pub fn reply_dto<T: serde::Serialize>(context: &str, dto: &T) -> HandlerResult {
    let data = serde_json::to_value(dto).map_err(|e| e.to_string())?;
    Ok(vec![(context.to_string(), data)])
}

/// Every command context the core dispatches. `handler_audit` checks this
/// against the maintained V4 surface so coverage can't silently regress.
pub const DISPATCHED_CONTEXTS: &[&str] = &[
    "playerplay",
    "playerpause",
    "playerplaypause",
    "playerstop",
    "playernext",
    "playerprevious",
    "playervolume",
    "playermute",
    "playershuffle",
    "playerrepeat",
    "scrobbler",
    "playerstatus",
    "playeroutput",
    "playeroutputswitch",
    // track
    "nowplayingtrack",
    "nowplayingdetails",
    "nowplayingposition",
    "nowplayingcover",
    "nowplayinglyrics",
    "nowplayingrating",
    "nowplayinglfmrating",
    "nowplayingtagchange",
    // now-playing list
    "nowplayinglist",
    "nowplayinglistplay",
    "nowplayinglistremove",
    "nowplayinglistmove",
    "nowplayinglistsearch",
    "nowplayingqueue",
    // library
    "browsegenres",
    "browseartists",
    "browsealbums",
    "browsetracks",
    "librarygenreartists",
    "libraryartistalbums",
    "libraryalbumtracks",
    "libraryalbumcover",
    "librarycovercachebuildstatus",
    "radiostations",
    "libraryplayall",
    // playlists
    "playlistlist",
    "playlistplay",
    // system
    "pluginversion",
    "init",
];

/// Dispatches a command to its handler. Returns `None` if no handler is
/// registered for `context` (so the caller can tell "unknown" from "handled,
/// no reply").
pub fn dispatch(ctx: &Ctx, context: &str, data: &Value) -> Option<HandlerResult> {
    let p = ctx.providers;
    let result = match context {
        // Player handlers take the full ctx (they format through ctx.wire()).
        "playerplay" => player::play(ctx),
        "playerpause" => player::pause(ctx),
        "playerplaypause" => player::play_pause(ctx),
        "playerstop" => player::stop(ctx),
        "playernext" => player::next(ctx),
        "playerprevious" => player::previous(ctx),
        "playervolume" => player::volume(data, ctx),
        "playermute" => player::mute(data, ctx),
        "playershuffle" => player::shuffle(data, ctx),
        "playerrepeat" => player::repeat(data, ctx),
        "scrobbler" => player::scrobble(data, ctx),
        "playerstatus" => player::status(ctx),
        "playeroutput" => player::output(data, ctx),
        "playeroutputswitch" => player::output_switch(data, ctx),
        "nowplayingtrack" => track::track_info(ctx),
        "nowplayingdetails" => track::details(ctx),
        "nowplayingposition" => track::position(data, p),
        "nowplayingcover" => track::cover(ctx),
        "nowplayinglyrics" => track::lyrics(ctx),
        "nowplayingrating" => track::rating(data, ctx),
        "nowplayinglfmrating" => track::lfm_rating(data, ctx),
        "nowplayingtagchange" => track::tag_change(data, p),
        // A V5-only iOS alias, deliberately outside DISPATCHED_CONTEXTS: it
        // replies on the existing `nowplayingposition` context.
        "nowplayingcurrentposition" if ctx.version.accepts_current_position() => {
            track::current_position(p)
        }
        "nowplayinglist" => nowplaying_list::list(data, ctx),
        "nowplayinglistplay" => ctx.edit_queue(|| nowplaying_list::play(data, ctx)),
        "nowplayinglistremove" => ctx.edit_queue(|| nowplaying_list::remove(data, p)),
        "nowplayinglistmove" => ctx.edit_queue(|| nowplaying_list::move_track(data, p)),
        "nowplayinglistsearch" => ctx.edit_queue(|| nowplaying_list::search(data, p)),
        "nowplayingqueue" => nowplaying_list::queue(data, ctx),
        "browsegenres" => library::browse_genres(data, ctx),
        "browseartists" => library::browse_artists(data, ctx),
        "browsealbums" => library::browse_albums(data, ctx),
        "browsetracks" => library::browse_tracks(data, ctx),
        "librarygenreartists" => library::genre_artists(data, ctx),
        "libraryartistalbums" => library::artist_albums(data, ctx),
        "libraryalbumtracks" => library::album_tracks(data, ctx),
        "libraryalbumcover" => library::album_cover(data, ctx),
        "librarycovercachebuildstatus" => library::cover_cache_status(ctx),
        "radiostations" => library::radio_stations(data, p),
        "libraryplayall" => ctx.edit_queue(|| library::play_all(data, p)),
        "playlistlist" => playlists::list(data, p),
        "playlistplay" => playlists::play(data, ctx),
        "pluginversion" => system::plugin_version(p),
        "init" => system::init(ctx),
        _ => return None,
    };
    Some(result)
}

#[cfg(test)]
mod audit {
    use super::*;
    use serde_json::json;

    /// Every context we claim to dispatch must actually have an arm (return
    /// `Some`), so `DISPATCHED_CONTEXTS` can't drift from the match.
    #[test]
    fn every_declared_context_has_a_handler() {
        let providers = crate::providers::NullProviders;
        let ctx = Ctx::new(&providers, ProtocolVersion::V4);
        for context in DISPATCHED_CONTEXTS {
            assert!(
                dispatch(&ctx, context, &Value::Null).is_some(),
                "no dispatch arm for declared context {context}"
            );
        }
    }

    #[test]
    fn current_position_alias_is_v5_only() {
        let providers = crate::providers::NullProviders;
        // V4 session: the alias is unknown (no arm), so dispatch returns None -
        // it stays out of the V4 surface.
        let v4 = Ctx::new(&providers, ProtocolVersion::V4);
        assert!(dispatch(&v4, "nowplayingcurrentposition", &Value::Null).is_none());
        // V5 session: the alias dispatches and replies on `nowplayingposition`.
        let v5 = Ctx::new(&providers, ProtocolVersion::V5);
        let out = dispatch(&v5, "nowplayingcurrentposition", &Value::Null)
            .expect("v5 dispatches the alias")
            .expect("handler succeeds");
        assert_eq!(out[0].0, "nowplayingposition");
    }

    // ── Lenient coercion (C# `ToObject<T>()` parity) ──

    #[test]
    fn as_set_string_coerces_number_but_not_null() {
        assert_eq!(as_set_string(&json!("5")).as_deref(), Some("5"));
        assert_eq!(as_set_string(&json!(5)).as_deref(), Some("5")); // iOS bare number
        assert_eq!(as_set_string(&json!("1989")).as_deref(), Some("1989"));
        assert_eq!(as_set_string(&json!(1989)).as_deref(), Some("1989"));
        assert_eq!(as_set_string(&Value::Null), None); // stays a query
    }

    #[test]
    fn as_int_lenient_takes_number_or_numeric_string() {
        assert_eq!(as_int_lenient(&json!(50)), Some(50));
        assert_eq!(as_int_lenient(&json!("50")), Some(50));
        assert_eq!(as_int_lenient(&json!(" 50 ")), Some(50));
        assert_eq!(as_int_lenient(&json!("status")), None); // iOS position poll
        assert_eq!(as_int_lenient(&Value::Null), None);
    }

    #[test]
    fn pagination_saturates_instead_of_wrapping() {
        let far_past_the_end = json!({"offset": 4_294_967_290i64, "limit": 100});
        assert_eq!(pagination(&far_past_the_end), (i32::MAX, 100));

        let below_zero = json!({"offset": -4_294_967_290i64, "limit": 0});
        assert_eq!(pagination(&below_zero), (i32::MIN, 0));

        assert_eq!(pagination(&json!({"offset": 10, "limit": 5})), (10, 5));
        assert_eq!(pagination(&json!({})), (0, 0));
    }

    #[test]
    fn a_list_request_without_a_positive_limit_gets_the_default_page() {
        for data in [
            json!({}),
            json!({"limit": 0}),
            json!({"limit": -5}),
            json!(7),
            Value::Null,
        ] {
            assert_eq!(page_request(&data, LIST_PAGE), (0, LIST_PAGE), "{data}");
        }
        assert_eq!(
            page_request(&json!({"offset": 3, "limit": 800}), LIST_PAGE),
            (3, 800)
        );
    }

    #[test]
    fn as_bool_lenient_takes_bool_string_or_number() {
        assert_eq!(as_bool_lenient(&json!(true)), Some(true));
        assert_eq!(as_bool_lenient(&json!("true")), Some(true));
        assert_eq!(as_bool_lenient(&json!("False")), Some(false));
        assert_eq!(as_bool_lenient(&json!(1)), Some(true));
        assert_eq!(as_bool_lenient(&json!(0)), Some(false));
        assert_eq!(as_bool_lenient(&json!("toggle")), None); // handlers treat separately
    }
}
