//! [`NullProviders`]: every call succeeds with an empty answer.

use super::{
    HostResult, LibraryHost, PlayerHost, PlaylistHost, PodcastHost, SystemHost, TrackHost,
};
use crate::ffi::dtos::{ArtworkLocation, PathTags, TagWriteResult};
use crate::ffi::types::LibrarySource;
use crate::protocol::messages::{
    AlbumCover, AlbumCoverItem, AlbumData, AlbumIdentifier, ArtistData, Cover, GenreData,
    LastfmStatus, Lyrics, NowPlayingListTrack, NowPlayingOrder, OutputDevices, Page,
    PlaybackPositionResponse, PlayerState, Playlist, PlaylistEntry, PlaylistFiles, PodcastEpisode,
    PodcastSubscription, QueueType, RadioStation, RepeatMode, SyncDelta, Track, TrackDetails,
    TrackInfo, TrackMetadata, TrackTags,
};

/// A no-op provider: queries return defaults, commands succeed.
///
/// A benign placeholder for contexts that don't drive MusicBee (handshake-only
/// tests, future stand-ins). Grows with the trait so callers don't have to.
pub struct NullProviders;

impl PlayerHost for NullProviders {
    fn play(&self) -> HostResult<()> {
        Ok(())
    }
    fn pause(&self) -> HostResult<()> {
        Ok(())
    }
    fn play_pause(&self) -> HostResult<()> {
        Ok(())
    }
    fn stop(&self) -> HostResult<()> {
        Ok(())
    }
    fn next(&self) -> HostResult<()> {
        Ok(())
    }
    fn previous(&self) -> HostResult<()> {
        Ok(())
    }
    fn set_volume(&self, _volume: i32) -> HostResult<()> {
        Ok(())
    }
    fn set_position(&self, _position_ms: i32) -> HostResult<()> {
        Ok(())
    }
    fn player_state(&self) -> HostResult<PlayerState> {
        Ok(PlayerState::default())
    }
    fn set_mute(&self, _value: bool) -> HostResult<()> {
        Ok(())
    }
    fn set_shuffle(&self, _value: bool) -> HostResult<()> {
        Ok(())
    }
    fn set_auto_dj(&self, _value: bool) -> HostResult<()> {
        Ok(())
    }
    fn set_repeat(&self, _mode: RepeatMode) -> HostResult<()> {
        Ok(())
    }
    fn set_scrobble(&self, _value: bool) -> HostResult<()> {
        Ok(())
    }
    fn set_stop_after_current(&self, _value: bool) -> HostResult<()> {
        Ok(())
    }
    fn output_devices(&self) -> HostResult<OutputDevices> {
        Ok(OutputDevices::default())
    }
    fn switch_output(&self, _device: &str) -> HostResult<()> {
        Ok(())
    }
    fn has_lastfm_account(&self) -> HostResult<bool> {
        Ok(true)
    }
}

impl TrackHost for NullProviders {
    fn playback_position(&self) -> HostResult<PlaybackPositionResponse> {
        Ok(PlaybackPositionResponse::default())
    }
    fn track_info(&self) -> HostResult<TrackInfo> {
        Ok(TrackInfo::default())
    }
    fn track_details(&self) -> HostResult<TrackDetails> {
        Ok(TrackDetails::default())
    }
    fn cover(&self) -> HostResult<Cover> {
        Ok(Cover::default())
    }
    fn lyrics(&self) -> HostResult<Lyrics> {
        Ok(Lyrics::default())
    }
    fn rating(&self) -> HostResult<String> {
        Ok(String::new())
    }
    fn set_rating(&self, _value: &str) -> HostResult<()> {
        Ok(())
    }
    fn lfm_rating(&self) -> HostResult<LastfmStatus> {
        Ok(LastfmStatus::default())
    }
    fn set_lfm_rating(&self, _status: LastfmStatus) -> HostResult<()> {
        Ok(())
    }
    fn set_tag(&self, _tag: &str, _value: &str) -> HostResult<()> {
        Ok(())
    }
    fn now_playing_synced_lyrics(&self) -> HostResult<Lyrics> {
        Ok(Lyrics::default())
    }
    fn now_playing_list(&self, _offset: i32, _limit: i32) -> HostResult<Page<NowPlayingListTrack>> {
        Ok(Page::default())
    }
    fn now_playing_list_ordered(
        &self,
        _offset: i32,
        _limit: i32,
    ) -> HostResult<Page<NowPlayingListTrack>> {
        Ok(Page::default())
    }
    fn now_playing_list_paths(&self) -> HostResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn now_playing_list_order(&self) -> HostResult<NowPlayingOrder> {
        Ok(NowPlayingOrder::default())
    }
    fn now_playing_tags(&self, _fields: Vec<i32>) -> HostResult<PathTags> {
        Ok(PathTags::default())
    }
    fn write_now_playing_tag(
        &self,
        _path: String,
        _field: i32,
        _read_field: i32,
        _value: String,
    ) -> HostResult<TagWriteResult> {
        Ok(TagWriteResult {
            outcome: "failed".into(),
            reason: "no host".into(),
            ..TagWriteResult::default()
        })
    }
}

impl LibraryHost for NullProviders {
    fn artist_picture_thumb(&self, _artist: &str) -> HostResult<String> {
        Ok(String::new())
    }
    fn browse_genres(&self, _offset: i32, _limit: i32) -> HostResult<Page<GenreData>> {
        Ok(Page::default())
    }
    fn browse_artists(
        &self,
        _offset: i32,
        _limit: i32,
        _album_artists: bool,
    ) -> HostResult<Page<ArtistData>> {
        Ok(Page::default())
    }
    fn browse_albums(&self, _offset: i32, _limit: i32) -> HostResult<Page<AlbumData>> {
        Ok(Page::default())
    }
    fn browse_tracks(&self, _offset: i32, _limit: i32) -> HostResult<Page<Track>> {
        Ok(Page::default())
    }
    fn genre_artists(&self, _genre: &str) -> HostResult<Vec<ArtistData>> {
        Ok(Vec::new())
    }
    fn artist_albums(&self, _artist: &str) -> HostResult<Vec<AlbumData>> {
        Ok(Vec::new())
    }
    fn album_tracks(&self, _album: &str) -> HostResult<Vec<Track>> {
        Ok(Vec::new())
    }
    fn genre_tracks(&self, _genre: &str) -> HostResult<Vec<Track>> {
        Ok(Vec::new())
    }
    fn album_cover(&self, _artist: &str, _album: &str, _hash: &str) -> HostResult<AlbumCover> {
        Ok(AlbumCover::default())
    }
    fn album_cover_page(&self, _offset: i32, _limit: i32) -> HostResult<Page<AlbumCoverItem>> {
        Ok(Page::default())
    }
    fn cover_cache_status(&self) -> HostResult<bool> {
        Ok(false)
    }
    fn album_identifiers(&self) -> HostResult<Vec<AlbumIdentifier>> {
        Ok(Vec::new())
    }
    fn artwork_raw(&self, _path: &str) -> HostResult<Vec<u8>> {
        Ok(Vec::new())
    }
    fn artwork_location(&self, _path: &str) -> HostResult<ArtworkLocation> {
        Ok(ArtworkLocation::default())
    }
    fn batch_metadata(&self, _paths: Vec<String>) -> HostResult<Vec<TrackMetadata>> {
        Ok(Vec::new())
    }
    fn track_paths(&self) -> HostResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn excluded_paths(&self) -> HostResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn media_paths(&self, _source: LibrarySource) -> HostResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn tracks_for_paths(&self, _paths: Vec<String>) -> HostResult<Vec<Track>> {
        Ok(Vec::new())
    }
    fn tracks_detailed_for_paths(&self, _paths: Vec<String>) -> HostResult<Vec<TrackTags>> {
        Ok(Vec::new())
    }
    fn sync_delta(&self, _updated_since: i64) -> HostResult<SyncDelta> {
        Ok(SyncDelta::default())
    }
    fn field_names(&self, fields: Vec<i32>) -> HostResult<Vec<String>> {
        Ok(vec![String::new(); fields.len()])
    }
    fn tags_for_paths(&self, _fields: Vec<i32>, _paths: Vec<String>) -> HostResult<Vec<PathTags>> {
        Ok(Vec::new())
    }
    fn radio_stations(&self, _offset: i32, _limit: i32) -> HostResult<Page<RadioStation>> {
        Ok(Page::default())
    }
}

impl PlaylistHost for NullProviders {
    fn play_list_item(&self, _index: i32) -> HostResult<()> {
        Ok(())
    }
    fn remove_list_item(&self, _index: i32) -> HostResult<()> {
        Ok(())
    }
    fn move_list_item(&self, _from: i32, _to: i32) -> HostResult<()> {
        Ok(())
    }
    fn search_list(&self, _query: &str) -> HostResult<()> {
        Ok(())
    }
    fn clear_list(&self) -> HostResult<()> {
        Ok(())
    }
    fn queue(&self, _queue_type: QueueType, _files: Vec<String>, _play: &str) -> HostResult<()> {
        Ok(())
    }
    fn play_all(&self, _shuffle: bool) -> HostResult<()> {
        Ok(())
    }
    fn playlists(&self, _offset: i32, _limit: i32) -> HostResult<Page<Playlist>> {
        Ok(Page::default())
    }
    fn play_playlist(&self, _url: &str) -> HostResult<()> {
        Ok(())
    }
    fn playlist_files(&self, _url: &str) -> HostResult<PlaylistFiles> {
        Ok(PlaylistFiles::default())
    }
    fn playlist_catalog(&self, _offset: i32, _limit: i32) -> HostResult<Page<PlaylistEntry>> {
        Ok(Page::default())
    }
    fn create_playlist(
        &self,
        _folder: &str,
        _name: &str,
        _paths: Vec<String>,
    ) -> HostResult<String> {
        Err("no host".into())
    }
    fn delete_playlist(&self, _url: &str) -> HostResult<()> {
        Ok(())
    }
    fn append_to_playlist(&self, _url: &str, _paths: Vec<String>) -> HostResult<()> {
        Ok(())
    }
    fn set_playlist_files(&self, _url: &str, _paths: Vec<String>) -> HostResult<()> {
        Ok(())
    }
}

impl PodcastHost for NullProviders {
    fn podcast_subscriptions(
        &self,
        _offset: i32,
        _limit: i32,
    ) -> HostResult<Page<PodcastSubscription>> {
        Ok(Page::default())
    }
    fn podcast_subscription(&self, _id: &str) -> HostResult<Vec<PodcastSubscription>> {
        Ok(Vec::new())
    }
    fn podcast_episodes(
        &self,
        _id: &str,
        _offset: i32,
        _limit: i32,
    ) -> HostResult<Page<PodcastEpisode>> {
        Ok(Page::default())
    }
    fn podcast_episode(&self, _id: &str, _index: i32) -> HostResult<Vec<PodcastEpisode>> {
        Ok(Vec::new())
    }
    fn podcast_artwork(&self, _id: &str) -> HostResult<String> {
        Ok(String::new())
    }
}

impl SystemHost for NullProviders {
    fn close_musicbee(&self) -> HostResult<()> {
        Ok(())
    }
    fn plugin_version(&self) -> HostResult<String> {
        Ok(String::new())
    }
    fn set_background_task_message(&self, _message: &str) -> HostResult<()> {
        Ok(())
    }
}
