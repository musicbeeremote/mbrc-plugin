//! FFI query response DTOs: the shapes the C# side returns over `query_data`
//! (Rust deserializes these).
//!
//! Field names are the MessagePack keys and match the C# `NativeBridgeDtos`;
//! the wire shapes sent to clients are built from these by the `legacy_v4`
//! formatter (which applies the V4 quirks). Slices 2/3 grow this with the full
//! response surface.

use serde::{Deserialize, Serialize};

/// Reply for `PlaybackPosition` (and the V5 `nowplayingcurrentposition`
/// affordance): current and total playback position in milliseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackPositionResponse {
    pub current: i32,
    pub total: i32,
}

/// Canonical playback state.
///
/// Serde uses the variant names as the FFI/RPC tokens (C# sends `"Playing"`
/// etc.); the V4 *wire* spelling is a separate concern owned by the `wire::v4`
/// formatter (a future V6 formatter renders differently).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayState {
    #[default]
    Undefined,
    Stopped,
    Playing,
    Paused,
}

/// Canonical shuffle mode. FFI token = variant name (`"Off"`); V4 wire = `"off"`
/// (mapped by the formatter).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShuffleMode {
    #[default]
    Off,
    Shuffle,
    AutoDj,
}

/// Canonical repeat mode. FFI token = variant name; V4 wire coincides with it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Undefined,
    None,
    All,
    One,
}

/// Canonical Last.fm love/ban status. FFI token = variant name; the V4 wire
/// spelling coincides with it (owned by the formatter).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LastfmStatus {
    #[default]
    Normal,
    Love,
    Ban,
}

/// Canonical now-playing-queue placement. FFI token = variant name (matching the
/// C# `QueueType`); the V4 client wire input (`"now"`/`"next"`/`"last"`/
/// `"add-all"`) is parsed to this by the wire codec.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueueType {
    Last,
    #[default]
    Next,
    PlayNow,
    AddAndPlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExclusionStatus {
    Unavailable,
    Complete,
}

/// Full player state (FFI query `PlayerState`), strictly typed. The wire
/// `playerstatus` object (with `volume` stringified) is derived from this by the
/// `wire::v4` formatter.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlayerState {
    #[serde(default)]
    pub play_state: PlayState,
    #[serde(default)]
    pub volume: i32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub shuffle: ShuffleMode,
    #[serde(default)]
    pub repeat: RepeatMode,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub scrobble: bool,
    #[serde(default)]
    pub stop_after_current: bool,
}

/// Audio output devices (FFI query `OutputDevices`). Sent to the wire as-is on
/// the `playeroutput` context.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct OutputDevices {
    #[serde(default)]
    pub active: String,
    #[serde(default)]
    pub devices: Vec<String>,
}

/// Current track (FFI query `TrackInfo`). Field names already match the
/// `nowplayingtrack` wire shape, so it serializes straight to the client.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrackInfo {
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub year: String,
    #[serde(default)]
    pub path: String,
    /// The individual artists (`MultiArtist`), NUL separated.
    ///
    /// Read from the host but never serialized: the V4 `nowplayingtrack` frame
    /// is this struct as is, and that shape is frozen.
    #[serde(default, skip_serializing)]
    pub multi_artist: String,
}

/// Extended track metadata (FFI query `NowPlayingDetails`). The serialized
/// values are strings; camelCase keys match the `nowplayingdetails` wire shape
/// directly.
///
/// The fields marked `skip_serializing` are read from the host for V6 and never
/// written: the V4 frame is this struct as is, and that shape is frozen.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TrackDetails {
    pub album_artist: String,
    pub genre: String,
    pub track_no: String,
    pub track_count: String,
    pub disc_no: String,
    pub disc_count: String,
    pub publisher: String,
    pub composer: String,
    pub comment: String,
    pub grouping: String,
    pub rating_album: String,
    pub encoder: String,
    pub kind: String,
    pub format: String,
    pub size: String,
    pub channels: String,
    pub sample_rate: String,
    pub bitrate: String,
    pub date_modified: String,
    pub date_added: String,
    pub last_played: String,
    pub play_count: String,
    pub skip_count: String,
    pub duration: String,
    /// The file's length in bytes; 0 or less when unknown, as for a stream.
    #[serde(skip_serializing)]
    pub size_bytes: i64,
    /// `date_modified` as ISO-8601 UTC, empty when MusicBee gave none.
    #[serde(skip_serializing)]
    pub date_modified_utc: String,
    /// `last_played` as ISO-8601 UTC, empty when the track was never played.
    #[serde(skip_serializing)]
    pub last_played_utc: String,
}

/// The HTTP-style `status` codes cover and lyrics payloads carry.
pub mod status {
    /// The V4 broadcast marker: a cover is ready for the client to request.
    pub const READY: i32 = 1;
    pub const OK: i32 = 200;
    /// The client's hash still matches, so the cover is not sent again.
    pub const NOT_MODIFIED: i32 = 304;
    pub const BAD_REQUEST: i32 = 400;
    pub const NOT_FOUND: i32 = 404;
}

/// Cover payload (FFI query `CoverData`). `cover` is omitted on the wire when
/// empty, with a [`status`] saying why.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Cover {
    #[serde(default)]
    pub status: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cover: String,
}

/// Lyrics payload (FFI query `Lyrics`). `lyrics` is always present (empty when
/// status is 404).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Lyrics {
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub lyrics: String,
}

/// Paginated envelope shared by every list endpoint (now playing, browse,
/// playlists, radio).
///
/// Field order matches the shipped C# plugin exactly:
/// `{total,offset,limit,data}` (with preserve_order, declaration order is the
/// wire order).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page<T> {
    pub total: i32,
    pub offset: i32,
    pub limit: i32,
    #[serde(default)]
    pub data: Vec<T>,
}

impl<T> Page<T> {
    /// The page of `all` starting at `offset`, reporting the full count.
    ///
    /// `offset` and `limit` are echoed as asked; a negative `offset` starts
    /// at the first item, and a `limit` of zero or less takes the rest.
    pub fn of(all: Vec<T>, offset: i32, limit: i32) -> Self {
        let total = i32::try_from(all.len()).unwrap_or(i32::MAX);
        Self {
            total,
            offset,
            limit,
            data: slice(all, offset.into(), limit.into()),
        }
    }
}

/// The items of `all` from `offset`, `limit` of them; zero or less takes the rest.
pub fn slice<T>(all: Vec<T>, offset: i64, limit: i64) -> Vec<T> {
    let start = usize::try_from(offset.max(0))
        .unwrap_or(usize::MAX)
        .min(all.len());
    let take = if limit > 0 {
        usize::try_from(limit).unwrap_or(usize::MAX)
    } else {
        all.len()
    };
    all.into_iter().skip(start).take(take).collect()
}

// Manual Default so it doesn't require `T: Default`.
impl<T> Default for Page<T> {
    fn default() -> Self {
        Self {
            offset: 0,
            limit: 0,
            total: 0,
            data: Vec::new(),
        }
    }
}

/// A now-playing-list item.
///
/// Canonical shape carries every field; the V4 wire codec decides per platform
/// whether `album`/`album_artist` are emitted (iOS yes even when empty, Android
/// no) - see `wire::v4::now_playing_list`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NowPlayingListTrack {
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub album_artist: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub path: String,
    /// The track's index in MusicBee's now-playing list, its storage order.
    ///
    /// Not a rank in any view of the list: an up-next walk carries the index of
    /// each track it reaches. V4 and the host call it `position`.
    #[serde(default, rename = "position")]
    pub index: i32,
}

/// Library browse/search items. `count` is the number of tracks under the entry.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GenreData {
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub count: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArtistData {
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub count: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AlbumData {
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub count: i32,
}

/// A library track. `album`/`genre` are omitted when empty - the iOS
/// `libraryalbumtracks` items carry neither, while flat `browsetracks` do.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Track {
    #[serde(default)]
    pub src: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub trackno: i32,
    #[serde(default)]
    pub disc: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(default)]
    pub album_artist: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub genre: String,
}

/// One track's V6 tags for a path (`LibraryTrackTags`).
///
/// The base browse fields plus the extended tags MusicBee ships as raw strings.
/// The V6 `track` schema derives its typed `year`/`original_year`/`duration_ms`/
/// `rating`/`date_added` from these (`server::commands_v6::track`). Kept separate from
/// [`Track`], which V4 `browsetracks` serializes byte-identically and so cannot
/// grow fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrackTags {
    #[serde(default)]
    pub src: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub album_artist: String,
    #[serde(default)]
    pub track_no: i32,
    #[serde(default)]
    pub disc_no: i32,
    #[serde(default)]
    pub genre: String,
    /// The individual artists (`MultiArtist`), NUL separated. `artist` is the
    /// display string, which may be prose such as `"A feat. B"`.
    #[serde(default)]
    pub multi_artist: String,
    /// The individual composers (`MultiComposer`), NUL separated.
    #[serde(default)]
    pub multi_composer: String,
    /// Raw MusicBee Year tag - may be a full date (e.g. `"12/03/2007"`); the core
    /// extracts the 4-digit year.
    #[serde(default)]
    pub year: String,
    /// Raw MusicBee Original Year tag, the first release; parsed as [`Self::year`].
    #[serde(default)]
    pub original_year: String,
    /// Formatted duration (`"m:ss"` / `"h:mm:ss"`); parsed to ms core-side (#112).
    #[serde(default)]
    pub duration: String,
    /// Raw rating tag (`"3.5"` / `"3,5"` / `"0"`); parsed to a float core-side.
    #[serde(default)]
    pub rating: String,
    /// Date added, ISO-8601 UTC - formatted C#-side to avoid the locale ambiguity
    /// of MusicBee's display string (#114). Empty when unknown.
    #[serde(default)]
    pub date_added: String,
}

/// Single-cover response (`libraryalbumcover`).
///
/// Field order matches the shipped C# `AlbumCoverPayload` (album, artist,
/// cover, status, hash); everything but `status` is omitted when empty, so a
/// typical single-cover reply is `{cover, status, hash}` and a miss is
/// `{status:404}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AlbumCover {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artist: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cover: String,
    #[serde(default)]
    pub status: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hash: String,
}

/// One album's cache identity from the host's single-pass library scan
/// (`AlbumIdentifiers`).
///
/// The representative track `path` (artwork source), its `artist`/`album` tags,
/// and the file's modification time as unix seconds. The core derives the cache
/// key via `cover_identifier(artist, album)`, so the host does no hashing and
/// identity stays in one place.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AlbumIdentifier {
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub modified: i64,
}

/// One track's display `{artist, album}` for the paginated cover grid
/// (`BatchMetadata`), keyed back by its `path`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrackMetadata {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
}

/// Library changes since a watermark (`LibrarySyncDelta`).
///
/// Each list holds track paths. The background Scanner drops `added`/`updated`
/// paths from the path-keyed tag cache (they are re-read lazily on next serve)
/// and can use `deleted` directly; adds/reorders are also caught by re-fetching
/// the ordinal path index, so `deleted` is a convenience, not the sole delete
/// source. Not wire-visible - an internal FFI DTO, so field names are chosen
/// for clarity (Rust cannot name a field `new`), not protocol compat.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncDelta {
    #[serde(default)]
    pub added: Vec<String>,
    #[serde(default)]
    pub updated: Vec<String>,
    #[serde(default)]
    pub deleted: Vec<String>,
}

/// One item of a paginated album-cover page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AlbumCoverItem {
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub hash: String,
}

/// A playlist (`playlistlist` item).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Playlist {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub name: String,
}

/// A playlist as the V6 catalog lists it: the V4 fields plus its format.
///
/// Its own type because `Playlist` is serialized straight into V4
/// `playlistlist`, whose frames must not grow a field. `kind` is the host's
/// `PlaylistFormat` name (`Mbp`, `M3u`, `Auto`, ...).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaylistEntry {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
}

/// A podcast subscription, as MusicBee's `SubscriptionMetaDataType` describes it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PodcastSubscription {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub grouping: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub downloaded_count: i32,
    /// How many episodes the feed holds, from the host's URL enumeration.
    #[serde(default)]
    pub episode_count: i32,
}

/// One episode of a subscription.
///
/// `index` is its place in the subscription and the only key MusicBee accepts;
/// `id` is the feed's own and is carried for a client that wants to recognise an
/// episode across a re-read. `url` both plays the episode and names it outside
/// MusicBee, so it travels as a field rather than being kept host-side.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PodcastEpisode {
    #[serde(default)]
    pub index: i32,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// ISO-8601 UTC, formatted host-side, or empty when the feed gave no date.
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub description: String,
    /// The feed's own spelling (`h:mm:ss` / `mm:ss`); parsed to ms in the core.
    #[serde(default)]
    pub duration: String,
    #[serde(default)]
    pub is_downloaded: bool,
    #[serde(default)]
    pub has_been_played: bool,
    #[serde(default)]
    pub url: String,
    /// Who made it, read from the episode's own tags rather than the podcast
    /// API, which has no such field. Empty when the host cannot resolve the url.
    #[serde(default)]
    pub author: String,
}

/// The queue's play order from the current track, as indices and paths.
///
/// The same forward walk the ordered page makes, without reading a tag: how long
/// the walk is, which storage slot each step lands on, and what is filed there.
/// Every question about the play order as a whole is answered from this, so none
/// of them costs a walk that reads tags it will not use.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NowPlayingOrder {
    /// Storage slot per step, in play order (`slots[0]` is the current track).
    /// Named `positions` across FFI.
    #[serde(default, rename = "positions")]
    pub slots: Vec<i32>,
    #[serde(default)]
    pub paths: Vec<String>,
}

/// A playlist's files in playlist order, with the playlist's own name.
///
/// Paths only: tags are read for the served page alone, so the size of this
/// answer does not grow with what a client is looking at.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaylistFiles {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub paths: Vec<String>,
    /// The host's `PlaylistFormat` name, as on [`PlaylistEntry`].
    #[serde(default)]
    pub kind: String,
}

/// A radio station (`radiostations` item).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RadioStation {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: String,
}

#[cfg(test)]
mod page_tests {
    use super::Page;

    /// The page a client asked for, with the count of the whole list, as the
    /// host's own paging reported it.
    #[test]
    fn a_page_reports_the_whole_count_and_echoes_what_was_asked() {
        let page = Page::of((0..10).collect(), 4, 3);
        assert_eq!((page.total, page.offset, page.limit), (10, 4, 3));
        assert_eq!(page.data, vec![4, 5, 6]);
    }

    #[test]
    fn no_limit_takes_the_rest_and_a_negative_offset_starts_at_the_top() {
        assert_eq!(Page::of((0..5).collect(), 3, 0).data, vec![3, 4]);
        assert_eq!(Page::of((0..3).collect(), -2, 2).data, vec![0, 1]);
        assert_eq!(
            Page::of((0..3).collect::<Vec<i32>>(), 9, 2).data,
            Vec::<i32>::new()
        );
    }
}
