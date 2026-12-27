//! V6 op dispatch.
//!
//! A lean parallel to the legacy [`commands`](super::commands) module: handlers
//! take the request `data` and a [`Ctx`] and return typed V6 response `data` or
//! a typed error, with no `WireCodec` (it carries V4 spellings). The
//! [`V6Session`](super::session_v6::V6Session) frames the envelope around the
//! returned value.

mod request;
pub(crate) use request::Request;
mod folders;
pub mod library;
pub mod library_sync;
pub mod media;
pub mod nowplaying;
pub mod nowplaying_list;
pub mod player;
pub mod playlist;
pub mod podcast;
pub(crate) mod spelling;
pub mod system;
pub mod tags;
pub mod track;

use serde::Serialize;
use serde_json::Value;

use mbrc_wire::v6::ErrorCode;

use crate::cover::store::CoverStore;
use crate::metadata_cache::MetadataCache;
use crate::nowplaying::NowPlayingCache;
use crate::providers::HostError;
use crate::providers::prelude::*;
use crate::server::path_guard;
use crate::state::Core;

/// Ops the session answers itself, advertised in the handshake capabilities
/// alongside every domain's own list.
const SESSION_OPS: &[&str] = &["handshake", "ping", "pair"];

/// An event the server may emit (best-effort).
///
/// The one spelling of each name: the capabilities list and every frame are
/// built from it, so an event cannot go out under a name that is not advertised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    PlayStateChanged,
    VolumeChanged,
    MuteChanged,
    ShuffleChanged,
    RepeatChanged,
    ScrobblingChanged,
    StopAfterCurrentChanged,
    NowPlayingChanged,
    NowPlayingLyricsChanged,
    NowPlayingCoverChanged,
    NowPlayingTagsChanged,
    NowPlayingListChanged,
    CoverCacheChanged,
    LibraryChanged,
    MediaChanged,
    LibraryArtistImageUpdated,
    /// Every artist picture is gone: drop the `image_hash` values held and ask
    /// `library_artist_images` again.
    LibraryArtistImagesCleared,
    /// The auto-shutdown timer was set, cancelled, entered its final countdown or fired.
    AutoShutdownChanged,
    /// Networking is about to stop. Best-effort, sent just before the sockets close.
    ServerShutdown,
    /// What this client may do changed.
    PermissionsChanged,
}

impl Event {
    pub const ALL: &[Event] = &[
        Event::PlayStateChanged,
        Event::VolumeChanged,
        Event::MuteChanged,
        Event::ShuffleChanged,
        Event::RepeatChanged,
        Event::ScrobblingChanged,
        Event::StopAfterCurrentChanged,
        Event::NowPlayingChanged,
        Event::NowPlayingLyricsChanged,
        Event::NowPlayingCoverChanged,
        Event::NowPlayingTagsChanged,
        Event::NowPlayingListChanged,
        Event::CoverCacheChanged,
        Event::LibraryChanged,
        Event::MediaChanged,
        Event::LibraryArtistImageUpdated,
        Event::LibraryArtistImagesCleared,
        Event::AutoShutdownChanged,
        Event::ServerShutdown,
        Event::PermissionsChanged,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Event::PlayStateChanged => "play_state_changed",
            Event::VolumeChanged => "volume_changed",
            Event::MuteChanged => "mute_changed",
            Event::ShuffleChanged => "shuffle_changed",
            Event::RepeatChanged => "repeat_changed",
            Event::ScrobblingChanged => "scrobbling_changed",
            Event::StopAfterCurrentChanged => "stop_after_current_changed",
            Event::NowPlayingChanged => "now_playing_changed",
            Event::NowPlayingLyricsChanged => "now_playing_lyrics_changed",
            Event::NowPlayingCoverChanged => "now_playing_cover_changed",
            Event::NowPlayingTagsChanged => "now_playing_tags_changed",
            Event::NowPlayingListChanged => "now_playing_list_changed",
            Event::CoverCacheChanged => "cover_cache_changed",
            Event::LibraryChanged => "library_changed",
            Event::MediaChanged => "media_changed",
            Event::LibraryArtistImageUpdated => "library_artist_image_updated",
            Event::LibraryArtistImagesCleared => "library_artist_images_cleared",
            Event::AutoShutdownChanged => "auto_shutdown_changed",
            Event::ServerShutdown => "server_shutdown",
            Event::PermissionsChanged => "permissions_changed",
        }
    }

    /// This event as a frame carrying `data`.
    pub fn frame(self, data: Value) -> String {
        mbrc_wire::v6::event(self.as_str(), data)
    }
}

/// Optional behaviours this server offers beyond the op catalog, by name.
///
/// Empty today. A client treats a name it does not know as absent, so a feature
/// can be added without a protocol bump.
const FEATURES: &[&str] = &[];

/// The capability set advertised in the handshake response.
///
/// The ops a socket may send, the events it may receive and the optional
/// `features`; each domain appends its own `OPS`.
pub fn capabilities() -> Value {
    capabilities_with(SESSION_OPS)
}

/// The capability set `GET /api/v6/capabilities` serves: the same, without the
/// ops only a socket answers.
pub fn http_capabilities() -> Value {
    capabilities_with(&[])
}

fn capabilities_with(session_ops: &[&'static str]) -> Value {
    let ops: Vec<&str> = session_ops
        .iter()
        .chain(player::OPS)
        .chain(system::OPS)
        .chain(track::OPS)
        .chain(library::OPS)
        .chain(playlist::OPS)
        .chain(nowplaying::OPS)
        .chain(nowplaying_list::OPS)
        .chain(podcast::OPS)
        .chain(media::OPS)
        .chain(tags::OPS)
        .chain(crate::power::OPS)
        .copied()
        .collect();
    to_json(&Capabilities {
        ops,
        events: Event::ALL,
        features: FEATURES,
    })
}

#[derive(Serialize)]
struct Capabilities {
    ops: Vec<&'static str>,
    events: &'static [Event],
    features: &'static [&'static str],
}

/// A typed V6 op failure: an error code plus a human message. Rendered by the
/// session as `{kind:"response", error:{code, message}}`.
#[derive(Debug)]
pub struct V6Error {
    pub code: ErrorCode,
    pub message: String,
    /// The `data` field at fault, when the error is about one. Reaches the client
    /// as `error.field`, so validation does not have to be read out of prose.
    pub field: Option<String>,
    /// How long to wait before asking again, on `rate_limited`.
    pub retry_after_ms: Option<u64>,
}

impl V6Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            field: None,
            retry_after_ms: None,
        }
    }

    /// A failure caused by one named `data` field.
    pub fn field(code: ErrorCode, field: &str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            field: Some(field.to_owned()),
            retry_after_ms: None,
        }
    }

    /// The same failure, telling the client how long to wait before asking again.
    pub fn retry_after(mut self, ms: u64) -> Self {
        self.retry_after_ms = Some(ms);
        self
    }

    /// The `error` object this failure reaches the client as, on every transport.
    pub fn to_wire(&self) -> Value {
        mbrc_wire::v6::error_object(
            self.code,
            &self.message,
            self.field.as_deref(),
            self.retry_after_ms,
        )
    }
}

/// The result of a V6 op handler: the response `data`, or a typed error.
pub type OpResult = Result<Value, V6Error>;

/// The `{}` an op answers when it has nothing to say beyond success.
#[derive(Serialize)]
pub(crate) struct Empty {}

/// A typed reply as the `data` of an [`OpResult`]; a struct's field order is its wire order.
pub(crate) fn reply<T: Serialize>(value: &T) -> OpResult {
    serde_json::to_value(value).map_err(|error| {
        V6Error::new(
            ErrorCode::Internal,
            format!("the reply did not serialize: {error}"),
        )
    })
}

/// A [`Page`] as a reply.
pub(crate) fn paged<T: Serialize>(total: usize, offset: i64, items: Vec<T>) -> OpResult {
    reply(&Page {
        total,
        offset,
        items,
    })
}

/// A typed value as JSON where it is embedded rather than answered, such as an
/// event's `data`. A failure is logged and gives `null`.
pub(crate) fn to_json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or_else(|error| {
        tracing::error!(%error, "a V6 value did not serialize");
        Value::Null
    })
}

/// The server state every V6 handler is handed; the caches are absent in unit tests.
///
/// One shape for every domain's `dispatch`, so a handler cannot be handed its
/// caches in the wrong order.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub providers: &'a dyn Providers,
    pub now_playing: Option<&'a NowPlayingCache>,
    pub cover_store: Option<&'a CoverStore>,
    pub metadata_cache: Option<&'a MetadataCache>,
}

impl<'a> Ctx<'a> {
    fn edit_queue(
        &self,
        edit: impl FnOnce() -> crate::providers::HostResult<()>,
    ) -> Result<(), V6Error> {
        NowPlayingCache::edit_queue(self.now_playing, edit).map_err(host_error)
    }

    /// The host alone, with no caches.
    pub fn new(providers: &'a dyn Providers) -> Self {
        Self {
            providers,
            now_playing: None,
            cover_store: None,
            metadata_cache: None,
        }
    }

    /// Everything the running server has.
    pub fn of(core: &'a Core) -> Self {
        Self {
            providers: core.providers.as_ref(),
            now_playing: Some(&core.now_playing),
            cover_store: Some(core.cover_store.as_ref()),
            metadata_cache: Some(core.metadata_cache.as_ref()),
        }
    }
}

/// Dispatch a V6 op to its domain handler. `None` = unknown op (the session
/// replies `unknown_op`). New domains chain here with `.or_else(...)`.
pub fn dispatch(op: &str, data: &Value, ctx: &Ctx) -> Option<OpResult> {
    if let Err(error) = refuse_guarded_paths(data, ctx.providers, ctx.metadata_cache) {
        return Some(Err(error));
    }
    match Request::parse(op, data) {
        Ok(request) => request.execute(ctx),
        Err(error) => Some(Err(error)),
    }
}

fn dispatch_domain(op: &str, data: &Value, ctx: &Ctx) -> Option<OpResult> {
    player::dispatch(op, data, ctx)
        .or_else(|| system::dispatch(op, data, ctx))
        .or_else(|| track::dispatch(op, data, ctx))
        .or_else(|| library::dispatch(op, data, ctx))
        .or_else(|| playlist::dispatch(op, data, ctx))
        .or_else(|| nowplaying::dispatch(op, data, ctx))
        .or_else(|| podcast::dispatch(op, data, ctx))
        .or_else(|| media::dispatch(op, data, ctx))
        .or_else(|| tags::dispatch(op, data, ctx))
        .or_else(|| nowplaying_list::dispatch(op, data, ctx))
}

fn refuse_guarded_paths(
    data: &Value,
    providers: &dyn Providers,
    metadata_cache: Option<&MetadataCache>,
) -> Result<(), V6Error> {
    let named = path_guard::named_paths(data);
    if let Some(id) = data.get("playlist_id").and_then(Value::as_str)
        && !path_guard::allows_playlist(id, providers)
    {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "playlist_id",
            "unknown playlist",
        ));
    }
    let unknown = path_guard::first_refused(
        named.iter().map(|(_, path)| *path),
        providers,
        metadata_cache,
    );
    if let Some((field, _)) = named.iter().find(|(_, path)| Some(*path) == unknown) {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            field,
            "unknown library track",
        ));
    }
    Ok(())
}

/// The shared V6 pagination envelope: `total` is the full count, `items` the
/// served page. A page with more to say flattens this into its own reply.
#[derive(Debug, Serialize)]
pub(crate) struct Page<T> {
    pub total: usize,
    pub offset: i64,
    pub items: Vec<T>,
}

/// The page size served when a request names none, or names `0`.
pub(crate) const DEFAULT_PAGE_LIMIT: i64 = 1000;

/// The most rows one page serves, whatever `limit` asks for.
///
/// Every page has an end, so no request puts a whole library in one frame; a
/// client reads on until `offset + items.length` reaches `total`.
pub(crate) const MAX_PAGE_LIMIT: i64 = 5000;

/// `(offset, limit)` from a paginated request.
///
/// A negative value is `invalid_field`. `limit` absent or `0` is
/// [`DEFAULT_PAGE_LIMIT`] and is capped at [`MAX_PAGE_LIMIT`]; `offset` is capped
/// at `i32::MAX`, the widest index the providers take, so the `offset` echoed in
/// the response is always the one used.
pub(crate) fn page_args(data: &Value) -> Result<(i64, i64), V6Error> {
    let offset = non_negative(data, "offset")?
        .unwrap_or(0)
        .min(i32::MAX as i64);
    Ok((offset, page_limit(data)?))
}

/// The `limit` of a paged request, by the rule [`page_args`] describes.
pub(crate) fn page_limit(data: &Value) -> Result<i64, V6Error> {
    Ok(match non_negative(data, "limit")? {
        None | Some(0) => DEFAULT_PAGE_LIMIT,
        Some(limit) => limit.min(MAX_PAGE_LIMIT),
    })
}

/// An optional integer `field` that may not be negative.
fn non_negative(data: &Value, field: &str) -> Result<Option<i64>, V6Error> {
    match opt_i64(data, field)? {
        Some(n) if n < 0 => Err(V6Error::field(
            ErrorCode::InvalidField,
            field,
            format!("{field} may not be negative"),
        )),
        n => Ok(n),
    }
}

/// Narrow a client-supplied `i64` index/position to `i32` (the FFI/provider width)
/// without wrapping: an out-of-range value saturates to the `i32` bound, where the
/// MusicBee API treats it as a harmless out-of-range no-op rather than a wrapped
/// (possibly negative) index.
pub(crate) fn i32_saturating(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

// ── shared field extractors (typed, with the right error code) ──────────────

/// The `missing_field` refusal for a request that left out `field`.
pub(crate) fn missing_field(field: &str) -> V6Error {
    V6Error::field(
        ErrorCode::MissingField,
        field,
        format!("missing required field: {field}"),
    )
}

/// A required integer field (`missing_field` if absent, `invalid_field` if not an int).
pub(crate) fn req_i64(data: &Value, field: &str) -> Result<i64, V6Error> {
    match data.get(field) {
        None => Err(missing_field(field)),
        Some(v) => v.as_i64().ok_or_else(|| {
            V6Error::field(
                ErrorCode::InvalidField,
                field,
                format!("{field} must be an integer"),
            )
        }),
    }
}

/// A required boolean field.
pub(crate) fn req_bool(data: &Value, field: &str) -> Result<bool, V6Error> {
    match data.get(field) {
        None => Err(missing_field(field)),
        Some(v) => v.as_bool().ok_or_else(|| {
            V6Error::field(
                ErrorCode::InvalidField,
                field,
                format!("{field} must be a boolean"),
            )
        }),
    }
}

/// A required string field.
pub(crate) fn req_str<'a>(data: &'a Value, field: &str) -> Result<&'a str, V6Error> {
    match data.get(field) {
        None => Err(missing_field(field)),
        Some(v) => v.as_str().ok_or_else(|| {
            V6Error::field(
                ErrorCode::InvalidField,
                field,
                format!("{field} must be a string"),
            )
        }),
    }
}

/// A required array-of-strings field (`missing_field` if absent, `invalid_field`
/// if not an array of strings).
pub(crate) fn req_str_array(data: &Value, field: &str) -> Result<Vec<String>, V6Error> {
    match data.get(field) {
        None => Err(missing_field(field)),
        Some(Value::Array(arr)) => arr
            .iter()
            .map(|v| {
                v.as_str().map(String::from).ok_or_else(|| {
                    V6Error::field(
                        ErrorCode::InvalidField,
                        field,
                        format!("{field} must be an array of strings"),
                    )
                })
            })
            .collect(),
        Some(_) => Err(V6Error::field(
            ErrorCode::InvalidField,
            field,
            format!("{field} must be an array"),
        )),
    }
}

/// The V6 failure for a call into MusicBee that did not answer.
///
/// MusicBee declining is `precondition_failed`: repeating the same request fails
/// again until its state moves. Being out of reach is `unavailable`, worth a
/// retry later. A failure is `internal_error`; a plain string is the core's own.
pub(crate) fn host_error(e: impl Into<HostError>) -> V6Error {
    match e.into() {
        e @ HostError::StalePlaylist => V6Error::new(ErrorCode::StaleList, e.detail()),
        e @ HostError::QueueUncertain => V6Error::new(ErrorCode::QueueUncertain, e.detail()),
        HostError::Refused(detail) => {
            tracing::debug!(%detail, "MusicBee declined a request");
            V6Error::new(
                ErrorCode::PreconditionFailed,
                "MusicBee declined the request",
            )
        }
        HostError::Unreachable(detail) => {
            tracing::debug!(%detail, "MusicBee is out of reach");
            V6Error::new(
                ErrorCode::Unavailable,
                "the plugin cannot reach MusicBee right now",
            )
        }
        HostError::Failed(detail) => V6Error::new(ErrorCode::Internal, detail),
    }
}

// ── optional field extractors (absent -> None; present-but-wrong-type -> error) ──

/// An optional integer field (`None` if absent/null, `invalid_field` if not an int).
pub(crate) fn opt_i64(data: &Value, field: &str) -> Result<Option<i64>, V6Error> {
    match data.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_i64().map(Some).ok_or_else(|| {
            V6Error::field(
                ErrorCode::InvalidField,
                field,
                format!("{field} must be an integer"),
            )
        }),
    }
}

/// An optional string field.
pub(crate) fn opt_str<'a>(data: &'a Value, field: &str) -> Result<Option<&'a str>, V6Error> {
    match data.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| {
            V6Error::field(
                ErrorCode::InvalidField,
                field,
                format!("{field} must be a string"),
            )
        }),
    }
}

/// An optional boolean field.
pub(crate) fn opt_bool(data: &Value, field: &str) -> Result<Option<bool>, V6Error> {
    match data.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| {
            V6Error::field(
                ErrorCode::InvalidField,
                field,
                format!("{field} must be a boolean"),
            )
        }),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_huge_page_is_capped() {
        let (offset, limit) =
            page_args(&json!({ "offset": 2_147_483_648_i64, "limit": 1_000_000 })).unwrap();
        assert_eq!(offset, i32::MAX as i64);
        assert_eq!(limit, MAX_PAGE_LIMIT);
    }

    #[test]
    fn a_negative_offset_or_limit_is_invalid_field() {
        for field in ["offset", "limit"] {
            let err = page_args(&json!({ field: -1 })).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidField);
            assert_eq!(err.field.as_deref(), Some(field));
        }
    }

    /// MusicBee declining needs something to change first, being out of reach is
    /// worth a retry, and only a failure is `internal_error` and carries its detail.
    #[test]
    fn a_host_error_reaches_the_client_as_its_kind() {
        let refused = host_error(HostError::Refused("execute_command Play".into()));
        assert_eq!(refused.code, ErrorCode::PreconditionFailed);
        assert_eq!(refused.message, "MusicBee declined the request");

        let unreachable = host_error(HostError::Unreachable("callback is null".into()));
        assert_eq!(unreachable.code, ErrorCode::Unavailable);

        let failed = host_error(HostError::Failed("bad reply".into()));
        assert_eq!(failed.code, ErrorCode::Internal);
        assert_eq!(failed.message, "bad reply");

        assert_eq!(
            host_error("the core's own".to_string()).code,
            ErrorCode::Internal
        );
    }

    #[test]
    fn i32_saturating_does_not_wrap() {
        assert_eq!(i32_saturating(2_147_483_648), i32::MAX);
        assert_eq!(i32_saturating(-2_147_483_649), i32::MIN);
        assert_eq!(i32_saturating(42), 42);
    }

    /// The laziest request a client can write used to mean "read every tag in
    /// the library and put it in one frame".
    #[test]
    fn an_absent_limit_is_a_page_not_the_whole_library() {
        let (offset, limit) = page_args(&json!({})).unwrap();
        assert_eq!(offset, 0);
        assert_eq!(limit, DEFAULT_PAGE_LIMIT);
    }

    #[test]
    fn a_zero_limit_is_the_default_page() {
        let (_, limit) = page_args(&json!({ "limit": 0 })).unwrap();
        assert_eq!(limit, DEFAULT_PAGE_LIMIT);
    }

    #[test]
    fn capabilities_advertise_session_and_domain_ops_and_events() {
        let caps = capabilities();
        let ops: Vec<&str> = caps["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for expected in [
            "handshake",
            "ping",
            "player_status",
            "system_info",
            "track_get",
            "library_tracks",
            "library_folder",
            "playlist_list",
        ] {
            assert!(
                ops.contains(&expected),
                "capabilities.ops missing {expected}"
            );
        }
        let events: Vec<&str> = caps["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(events.contains(&"volume_changed"));
    }
}
