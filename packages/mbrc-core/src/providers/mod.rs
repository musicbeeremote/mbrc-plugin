//! The provider boundary: the traits every command handler depends on, so
//! handlers can be unit-tested with zero C ABI, zero MusicBee, zero sockets.
//!
//! The surface is one trait per host domain, mirroring the C# provider
//! interfaces in `packages/plugin/Providers/`: [`PlayerHost`], [`TrackHost`],
//! [`LibraryHost`], [`PlaylistHost`], [`PodcastHost`] and [`SystemHost`].
//! [`Providers`] is their union and what handlers take; bring the domain
//! traits into scope with `use crate::providers::prelude::*`.
//!
//! Implementations:
//! - [`FfiProviders`] wraps [`SafeCallbacks`](crate::ffi::callbacks::SafeCallbacks)
//!   and talks to the real C# shim.
//! - [`NullProviders`] is a benign no-op placeholder (returns defaults), usable
//!   wherever a real provider isn't needed (e.g. the handshake integration test).
//! - `MockProviders` (test-only) returns configurable canned data + records calls.
//!
//! Every call answers a [`HostResult`], so a client can be told whether MusicBee
//! declined, could not be reached, or failed.

mod rating;
pub use rating::TrackRating;

pub enum RatingEdit {
    Stars(TrackRating),
    Lastfm(LastfmStatus),
}

mod ffi;
#[cfg(test)]
mod mock;
mod null;

pub use ffi::FfiProviders;
#[cfg(test)]
pub use mock::MockProviders;
pub use null::NullProviders;

use crate::ffi::dtos::{ArtworkLocation, PathTags, TagWriteResult};
use crate::ffi::types::LibrarySource;
use crate::protocol::messages::{
    AlbumCover, AlbumCoverItem, AlbumData, AlbumIdentifier, ArtistData, Cover, GenreData,
    LastfmStatus, Lyrics, NowPlayingListTrack, NowPlayingOrder, OutputDevices, Page,
    PlaybackPositionResponse, PlayerState, Playlist, PlaylistEntry, PlaylistFiles, PodcastEpisode,
    PodcastSubscription, RadioStation, RepeatMode, SyncDelta, Track, TrackDetails, TrackInfo,
    TrackMetadata, TrackTags,
};

/// The provider traits, for a `use crate::providers::prelude::*`.
pub mod prelude {
    pub use super::{
        LibraryHost, PlayerHost, PlaylistHost, PodcastHost, Providers, SystemHost, TrackHost,
    };
}

/// Why a call into MusicBee did not answer.
///
/// The kind decides what a V6 client is told; the detail is for the log, and
/// is what the error displays as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    QueueUncertain,
    StalePlaylist,
    /// MusicBee declined: a command it answered `false` to, such as playing a
    /// playlist that is gone or tagging a file it cannot write.
    Refused(String),
    /// The core cannot reach MusicBee, because its callbacks are not registered.
    Unreachable(String),
    /// MusicBee or the plugin failed: it threw, or its answer did not decode.
    Failed(String),
}

/// What every [`Providers`] call answers.
pub type HostResult<T> = Result<T, HostError>;

impl HostError {
    pub fn detail(&self) -> &str {
        match self {
            Self::StalePlaylist => "The playlist changed. Refresh before editing.",
            Self::QueueUncertain => {
                "Queue or playback may have changed. Refresh before choosing another action."
            }
            Self::Refused(detail) | Self::Unreachable(detail) | Self::Failed(detail) => detail,
        }
    }
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.detail())
    }
}

impl std::error::Error for HostError {}

/// A failure the core describes in its own words.
impl From<String> for HostError {
    fn from(detail: String) -> Self {
        Self::Failed(detail)
    }
}

impl From<&str> for HostError {
    fn from(detail: &str) -> Self {
        Self::Failed(detail.to_owned())
    }
}

/// For callers that only report the error as text.
impl From<HostError> for String {
    fn from(e: HostError) -> Self {
        match e {
            HostError::StalePlaylist | HostError::QueueUncertain => e.to_string(),
            HostError::Refused(detail)
            | HostError::Unreachable(detail)
            | HostError::Failed(detail) => detail,
        }
    }
}

/// The MusicBee data/command surface, as the core sees it. Handlers take
/// `&dyn Providers` (or `&impl Providers`) and never touch the raw FFI.
///
/// Implemented for every type that implements all six domain traits.
pub trait Providers:
    PlayerHost + TrackHost + LibraryHost + PlaylistHost + PodcastHost + SystemHost + Send + Sync
{
}

impl<T> Providers for T where
    T: PlayerHost + TrackHost + LibraryHost + PlaylistHost + PodcastHost + SystemHost + Send + Sync
{
}

/// Transport, modes and output devices; the C# `IPlayerDataProvider`.
pub trait PlayerHost {
    // Player transport.
    fn play(&self) -> HostResult<()>;
    fn pause(&self) -> HostResult<()>;
    fn play_pause(&self) -> HostResult<()>;
    fn stop(&self) -> HostResult<()>;
    fn next(&self) -> HostResult<()>;
    fn previous(&self) -> HostResult<()>;
    fn set_volume(&self, volume: i32) -> HostResult<()>;
    fn set_position(&self, position_ms: i32) -> HostResult<()>;

    // Player state + modes.
    fn player_state(&self) -> HostResult<PlayerState>;
    fn set_mute(&self, value: bool) -> HostResult<()>;
    fn set_shuffle(&self, value: bool) -> HostResult<()>;
    /// Enable/disable AutoDJ. Used by the shuffle command's AutoDJ cycle
    /// (off -> shuffle -> autodj -> off), which all V4 clients negotiate.
    fn set_auto_dj(&self, value: bool) -> HostResult<()>;
    fn set_repeat(&self, mode: RepeatMode) -> HostResult<()>;
    fn set_scrobble(&self, value: bool) -> HostResult<()>;
    fn set_stop_after_current(&self, value: bool) -> HostResult<()>;
    /// Whether a last.fm account is configured, so the core can reject scrobbling /
    /// love / ban with a proper `unavailable` error rather than a generic failure.
    fn has_lastfm_account(&self) -> HostResult<bool>;

    // Output devices.
    fn output_devices(&self) -> HostResult<OutputDevices>;
    fn switch_output(&self, device: &str) -> HostResult<()>;
}

/// The now-playing track, its tags, and the now-playing list's reads; the C#
/// `ITrackDataProvider`.
pub trait TrackHost {
    // Now playing - track.
    fn playback_position(&self) -> HostResult<PlaybackPositionResponse>;
    fn track_info(&self) -> HostResult<TrackInfo>;
    fn track_details(&self) -> HostResult<TrackDetails>;
    fn cover(&self) -> HostResult<Cover>;
    fn lyrics(&self) -> HostResult<Lyrics>;
    fn rating(&self) -> HostResult<String>;
    fn write_rating(&self, path: String, edit: RatingEdit) -> HostResult<TagWriteResult>;
    fn set_rating(&self, value: &str) -> HostResult<()>;
    fn lfm_rating(&self) -> HostResult<LastfmStatus>;
    fn set_lfm_rating(&self, status: LastfmStatus) -> HostResult<()>;
    fn set_tag(&self, field: i32, value: &str) -> HostResult<()>;
    /// Synchronized lyrics for the now-playing track (synced-preferred, #113). The
    /// raw text may carry LRC timestamps; the V6 codec parses them.
    fn now_playing_synced_lyrics(&self) -> HostResult<Lyrics>;
    /// The fields of the playing file, with its path.
    fn now_playing_tags(&self, fields: Vec<i32>) -> HostResult<PathTags>;
    /// Sets one field of the playing file, if `path` is still what plays,
    /// reading `read_field` before and after.
    fn write_now_playing_tag(
        &self,
        path: String,
        field: i32,
        read_field: i32,
        value: String,
    ) -> HostResult<TagWriteResult>;

    // Now playing - list. `now_playing_list` is the sequential page (Android);
    // `now_playing_list_ordered` anchors at the current track and carries
    // album/album_artist (iOS). The handler picks by platform.
    fn now_playing_list(&self, offset: i32, limit: i32) -> HostResult<Page<NowPlayingListTrack>>;
    fn now_playing_list_ordered(
        &self,
        offset: i32,
        limit: i32,
    ) -> HostResult<Page<NowPlayingListTrack>>;
    /// Every path in the queue, in list order, without reading a tag.
    ///
    /// The page queries read tags for the window they serve, so neither can
    /// answer a question about the whole queue.
    fn now_playing_list_paths(&self) -> HostResult<Vec<String>>;
    /// The whole play order from the current track, without reading a tag.
    ///
    /// The ordered page reports the length of the window it served, so it cannot
    /// say how much is left to play.
    fn now_playing_list_order(&self) -> HostResult<NowPlayingOrder>;
}

/// Library browse, covers, the cache's leaves, tags by path and radio; the C#
/// `ILibraryDataProvider`.
pub trait LibraryHost {
    // Library - flat browse (paginated).
    fn browse_genres(&self) -> HostResult<Vec<GenreData>>;
    fn browse_artists(&self, album_artists: bool) -> HostResult<Vec<ArtistData>>;
    fn browse_albums(&self) -> HostResult<Vec<AlbumData>>;
    fn browse_tracks(&self) -> HostResult<Vec<Track>>;

    // Library - hierarchical navigation (iOS; non-paginated).
    fn genre_artists(&self, genre: &str) -> HostResult<Vec<ArtistData>>;
    fn artist_albums(&self, artist: &str) -> HostResult<Vec<AlbumData>>;
    fn album_tracks(&self, album: &str) -> HostResult<Vec<Track>>;
    /// Every track filed under one genre, which walking its albums cannot give.
    fn genre_tracks(&self, genre: &str) -> HostResult<Vec<Track>>;
    /// The file MusicBee keeps its thumbnail of `artist` in, fetching it first
    /// when it has none cached. Empty, or an empty file, when MusicBee found none.
    fn artist_picture_thumb(&self, artist: &str) -> HostResult<String>;

    // Library - covers.
    fn album_cover(&self, artist: &str, album: &str, hash: &str) -> HostResult<AlbumCover>;
    fn album_cover_page(&self, offset: i32, limit: i32) -> HostResult<Page<AlbumCoverItem>>;
    fn cover_cache_status(&self) -> HostResult<bool>;

    // Cover-cache leaves feeding the core's `CoverStore`, which owns resize,
    // hash and cache. `album_identifiers` folds one library scan into per-album
    // identities.
    fn album_identifiers(&self) -> HostResult<Vec<AlbumIdentifier>>;
    /// A track's artwork as the image bytes MusicBee holds; empty when it has none.
    fn artwork_raw(&self, path: &str) -> HostResult<Vec<u8>>;
    /// Where a track's artwork is, without its bytes.
    fn artwork_location(&self, path: &str) -> HostResult<ArtworkLocation>;
    fn batch_metadata(&self, paths: Vec<String>) -> HostResult<Vec<TrackMetadata>>;

    // Library cache. `track_paths` returns every track path in
    // browse order (the ordinal index, source of truth). `tracks_for_paths`
    // batch-reads the 7 browse tags for just a page's paths (bounded to O(page)).
    // `sync_delta` lists library changes since a watermark for the Scanner.
    fn track_paths(&self) -> HostResult<Vec<String>>;
    /// The music library tracks MusicBee's filtered queries leave out: banned ones.
    fn excluded_paths(&self) -> HostResult<Vec<String>>;
    /// Every file of one non-music category, in MusicBee's order.
    fn media_paths(&self, source: LibrarySource) -> HostResult<Vec<String>>;
    fn tracks_for_paths(&self, paths: Vec<String>) -> HostResult<Vec<Track>>;
    /// V6 typed tags per path: the base browse fields plus the raw extended tags
    /// (Year/Duration/Rating/DateAdded) the V6 `track` schema derives its typed
    /// fields from. Separate from `tracks_for_paths` (the thin V4 browse track).
    fn tracks_detailed_for_paths(&self, paths: Vec<String>) -> HostResult<Vec<TrackTags>>;
    fn sync_delta(&self, updated_since: i64) -> HostResult<SyncDelta>;

    /// The names the user gave MusicBee's fields, in the order asked.
    fn field_names(&self, fields: Vec<i32>) -> HostResult<Vec<String>>;
    /// The same fields of each path, raw as MusicBee holds them.
    fn tags_for_paths(&self, fields: Vec<i32>, paths: Vec<String>) -> HostResult<Vec<PathTags>>;

    fn radio_stations(&self) -> HostResult<Vec<RadioStation>>;
}

pub enum PlaylistChange<'a> {
    Delete,
    Append(&'a [String]),
    Replace(&'a [String]),
}

/// Playlists and the now-playing list's mutations; the C# `IPlaylistDataProvider`.
pub trait PlaylistHost {
    // Now playing - list mutations.
    fn play_list_item(&self, index: i32) -> HostResult<()>;
    fn remove_list_item(&self, index: i32) -> HostResult<()>;
    fn move_list_item(&self, from: i32, to: i32) -> HostResult<()>;
    fn search_list(&self, query: &str) -> HostResult<()>;
    fn clear_list(&self) -> HostResult<()>;
    fn queue(&self, plan: crate::queue::QueuePlan<'_>) -> HostResult<()>;
    fn play_all(&self, shuffle: bool) -> HostResult<()>;

    // Playlists.
    fn playlists(&self) -> HostResult<Vec<Playlist>>;
    fn play_playlist(&self, url: &str) -> HostResult<()>;
    /// A playlist's files in playlist order, with its name.
    fn playlist_files(&self, url: &str) -> HostResult<PlaylistFiles>;
    /// Every playlist with its format, for V6.
    fn playlist_catalog(&self) -> HostResult<Vec<PlaylistEntry>>;
    /// Creates a playlist holding `paths` and returns its url.
    fn create_playlist(&self, folder: &str, name: &str, paths: Vec<String>) -> HostResult<String>;
    fn apply_playlist_change(
        &self,
        url: &str,
        expected: Option<&PlaylistFiles>,
        change: PlaylistChange<'_>,
    ) -> HostResult<()>;
}

/// Podcast subscriptions and episodes (#37); the C# `IPodcastDataProvider`.
///
/// Read-mostly and event-free: MusicBee announces nothing about them, so a
/// client re-reads rather than waiting to be told. The single-item reads
/// answer with an empty list when nothing is there.
pub trait PodcastHost {
    fn podcast_subscriptions(
        &self,
        offset: i32,
        limit: i32,
    ) -> HostResult<Page<PodcastSubscription>>;
    fn podcast_subscription(&self, id: &str) -> HostResult<Vec<PodcastSubscription>>;
    fn podcast_episodes(
        &self,
        id: &str,
        offset: i32,
        limit: i32,
    ) -> HostResult<Page<PodcastEpisode>>;
    fn podcast_episode(&self, id: &str, index: i32) -> HostResult<Vec<PodcastEpisode>>;
    /// A subscription's artwork as raw bytes (base64), empty when it has none.
    fn podcast_artwork(&self, id: &str) -> HostResult<String>;
}

/// MusicBee itself and the host UI; the C# `ISystemOperations`.
pub trait SystemHost {
    /// Closes MusicBee as its window's close button does.
    fn close_musicbee(&self) -> HostResult<()>;
    fn plugin_version(&self) -> HostResult<String>;
    /// Sets MusicBee's status-bar background-task message (host-only UI). Used to
    /// surface cover-cache build progress. Fire-and-forget.
    fn set_background_task_message(&self, message: &str) -> HostResult<()>;

    /// Pushes a core -> host UI event (fire-and-forget) so an open panel can
    /// refresh. Defaults to a no-op; only the FFI provider forwards it to the
    /// host's `on_event` callback. See [`HostEventType`](crate::ffi::types::HostEventType).
    fn emit_event(&self, _event_type: crate::ffi::types::HostEventType, _payload: &[u8]) {}
}
