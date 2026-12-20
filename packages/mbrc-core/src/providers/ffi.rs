//! [`FfiProviders`]: every provider call routed through the frozen C ABI.

use super::{
    HostResult, LibraryHost, PlayerHost, PlaylistHost, PodcastHost, SystemHost, TrackHost,
};
use crate::ffi::callbacks::SafeCallbacks;
use crate::ffi::dtos::{
    AlbumCoverParams, ArtworkLocation, BatchMetadataParams, BrowseParams, FieldsParams,
    IndexParams, MoveParams, NowPlayingQueueParams, PaginationParams, PathParams, PathTags,
    PathsParams, PlaylistCreateParams, PlaylistFilesParams, PodcastEpisodeParams,
    PodcastEpisodesParams, QueryParams, QueueExclusions, SetBoolParams, SetIntParams,
    SetLfmRatingParams, SetRepeatParams, SourceParams, StringValueParams, SyncDeltaParams,
    TagChangeParams, TagWriteParams, TagWriteResult, TagsForPathsParams,
};
use crate::ffi::types::{CommandType, LibrarySource, QueryType};
use crate::protocol::messages::{
    AlbumCover, AlbumCoverItem, AlbumData, AlbumIdentifier, ArtistData, Cover, GenreData,
    LastfmStatus, Lyrics, NowPlayingListTrack, NowPlayingOrder, OutputDevices, Page,
    PlaybackPositionResponse, PlayerState, Playlist, PlaylistEntry, PlaylistFiles, PodcastEpisode,
    PodcastSubscription, QueueType, RadioStation, RepeatMode, SyncDelta, Track, TrackDetails,
    TrackInfo, TrackMetadata, TrackTags,
};

/// Production implementation: every method routes through the frozen C ABI.
pub struct FfiProviders {
    callbacks: SafeCallbacks,
}

impl QueueExclusions {
    fn into_paths(self) -> HostResult<Vec<String>> {
        use crate::protocol::messages::ExclusionStatus;
        match self.status {
            ExclusionStatus::Complete => Ok(self.paths),
            ExclusionStatus::Unavailable => {
                Err(super::HostError::Unreachable("QueueExclusions".into()))
            }
        }
    }
}

impl FfiProviders {
    pub fn new(callbacks: SafeCallbacks) -> Self {
        Self { callbacks }
    }
}

/// A MessagePack `bin` payload, read as bytes.
///
/// `Vec<u8>` alone deserializes from an array of integers and refuses `bin`,
/// which is what the host's `byte[]` becomes.
struct Bytes(Vec<u8>);

impl<'de> serde::Deserialize<'de> for Bytes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Bytes;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a byte array")
            }
            fn visit_bytes<E: serde::de::Error>(self, bytes: &[u8]) -> Result<Bytes, E> {
                Ok(Bytes(bytes.to_vec()))
            }
            fn visit_byte_buf<E: serde::de::Error>(self, bytes: Vec<u8>) -> Result<Bytes, E> {
                Ok(Bytes(bytes))
            }
        }
        deserializer.deserialize_bytes(Visitor)
    }
}

impl PlayerHost for FfiProviders {
    fn play(&self) -> HostResult<()> {
        self.callbacks.execute_command(CommandType::Play, &())
    }
    fn pause(&self) -> HostResult<()> {
        self.callbacks.execute_command(CommandType::Pause, &())
    }
    fn play_pause(&self) -> HostResult<()> {
        self.callbacks.execute_command(CommandType::PlayPause, &())
    }
    fn stop(&self) -> HostResult<()> {
        self.callbacks.execute_command(CommandType::Stop, &())
    }
    fn next(&self) -> HostResult<()> {
        self.callbacks.execute_command(CommandType::Next, &())
    }
    fn previous(&self) -> HostResult<()> {
        self.callbacks.execute_command(CommandType::Previous, &())
    }
    fn set_volume(&self, volume: i32) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::SetVolume, &SetIntParams { value: volume })
    }
    fn set_position(&self, position_ms: i32) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::SetPosition,
            &SetIntParams { value: position_ms },
        )
    }
    fn player_state(&self) -> HostResult<PlayerState> {
        self.callbacks.query_no_params(QueryType::PlayerState)
    }
    fn set_mute(&self, value: bool) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::SetMute, &SetBoolParams { value })
    }
    fn set_shuffle(&self, value: bool) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::SetShuffle, &SetBoolParams { value })
    }
    fn set_auto_dj(&self, value: bool) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::SetAutoDj, &SetBoolParams { value })
    }
    fn set_repeat(&self, mode: RepeatMode) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::SetRepeat, &SetRepeatParams { mode })
    }
    fn set_scrobble(&self, value: bool) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::SetScrobble, &SetBoolParams { value })
    }
    fn set_stop_after_current(&self, value: bool) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::SetStopAfterCurrent, &SetBoolParams { value })
    }
    fn output_devices(&self) -> HostResult<OutputDevices> {
        self.callbacks.query_no_params(QueryType::OutputDevices)
    }
    fn switch_output(&self, device: &str) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::OutputSwitch,
            &StringValueParams {
                value: device.to_string(),
            },
        )
    }
    fn has_lastfm_account(&self) -> HostResult<bool> {
        self.callbacks.query_no_params(QueryType::HasLastFmAccount)
    }
}

impl TrackHost for FfiProviders {
    fn playback_position(&self) -> HostResult<PlaybackPositionResponse> {
        self.callbacks.query_no_params(QueryType::PlaybackPosition)
    }
    fn track_info(&self) -> HostResult<TrackInfo> {
        self.callbacks.query_no_params(QueryType::TrackInfo)
    }
    fn track_details(&self) -> HostResult<TrackDetails> {
        self.callbacks.query_no_params(QueryType::NowPlayingDetails)
    }
    fn cover(&self) -> HostResult<Cover> {
        self.callbacks.query_no_params(QueryType::CoverData)
    }
    fn lyrics(&self) -> HostResult<Lyrics> {
        self.callbacks.query_no_params(QueryType::Lyrics)
    }
    fn rating(&self) -> HostResult<String> {
        self.callbacks.query_no_params(QueryType::NowPlayingRating)
    }
    fn write_rating(&self, path: String, edit: super::RatingEdit) -> HostResult<TagWriteResult> {
        match edit {
            super::RatingEdit::Stars(value) => self.callbacks.query(
                QueryType::NowPlayingRatingWrite,
                &crate::ffi::dtos::RatingWriteParams { path, value },
            ),
            super::RatingEdit::Lastfm(status) => self.callbacks.query(
                QueryType::NowPlayingLfmWrite,
                &crate::ffi::dtos::LfmWriteParams { path, status },
            ),
        }
    }
    fn set_rating(&self, value: &str) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::SetRating,
            &StringValueParams {
                value: value.to_string(),
            },
        )
    }
    fn lfm_rating(&self) -> HostResult<LastfmStatus> {
        self.callbacks
            .query_no_params(QueryType::NowPlayingLfmRating)
    }
    fn set_lfm_rating(&self, status: LastfmStatus) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::SetLfmRating, &SetLfmRatingParams { status })
    }
    fn set_tag(&self, field: i32, value: &str) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::NowPlayingTagChange,
            &TagChangeParams {
                field,
                value: value.to_string(),
            },
        )
    }
    fn now_playing_synced_lyrics(&self) -> HostResult<Lyrics> {
        self.callbacks
            .query_no_params(QueryType::NowPlayingLyricsSynced)
    }
    fn now_playing_list(&self, offset: i32, limit: i32) -> HostResult<Page<NowPlayingListTrack>> {
        self.callbacks.query(
            QueryType::NowPlayingList,
            &PaginationParams { offset, limit },
        )
    }
    fn now_playing_list_ordered(
        &self,
        offset: i32,
        limit: i32,
    ) -> HostResult<Page<NowPlayingListTrack>> {
        self.callbacks.query(
            QueryType::NowPlayingListOrdered,
            &PaginationParams { offset, limit },
        )
    }
    fn now_playing_list_paths(&self) -> HostResult<Vec<String>> {
        self.callbacks
            .query_no_params(QueryType::NowPlayingListPaths)
    }
    fn now_playing_list_order(&self) -> HostResult<NowPlayingOrder> {
        self.callbacks
            .query_no_params(QueryType::NowPlayingListOrder)
    }
    fn now_playing_tags(&self, fields: Vec<i32>) -> HostResult<PathTags> {
        self.callbacks
            .query(QueryType::NowPlayingTags, &FieldsParams { fields })
    }
    fn write_now_playing_tag(
        &self,
        path: String,
        field: i32,
        read_field: i32,
        value: String,
    ) -> HostResult<TagWriteResult> {
        self.callbacks.query(
            QueryType::NowPlayingTagWrite,
            &TagWriteParams {
                path,
                field,
                read_field,
                value,
            },
        )
    }
}

impl LibraryHost for FfiProviders {
    fn artist_picture_thumb(&self, artist: &str) -> HostResult<String> {
        self.callbacks.query(
            QueryType::ArtistPictureThumb,
            &QueryParams {
                query: artist.to_string(),
            },
        )
    }
    fn browse_genres(&self) -> HostResult<Vec<GenreData>> {
        self.callbacks
            .query_no_params(QueryType::LibraryBrowseGenres)
    }
    fn browse_artists(&self, album_artists: bool) -> HostResult<Vec<ArtistData>> {
        self.callbacks.query(
            QueryType::LibraryBrowseArtists,
            &BrowseParams { album_artists },
        )
    }
    fn browse_albums(&self) -> HostResult<Vec<AlbumData>> {
        self.callbacks
            .query_no_params(QueryType::LibraryBrowseAlbums)
    }
    fn browse_tracks(&self) -> HostResult<Vec<Track>> {
        self.callbacks
            .query_no_params(QueryType::LibraryBrowseTracks)
    }
    fn genre_artists(&self, genre: &str) -> HostResult<Vec<ArtistData>> {
        self.callbacks.query(
            QueryType::LibraryGenreArtists,
            &QueryParams {
                query: genre.to_string(),
            },
        )
    }
    fn artist_albums(&self, artist: &str) -> HostResult<Vec<AlbumData>> {
        self.callbacks.query(
            QueryType::LibraryArtistAlbums,
            &QueryParams {
                query: artist.to_string(),
            },
        )
    }
    fn album_tracks(&self, album: &str) -> HostResult<Vec<Track>> {
        self.callbacks.query(
            QueryType::LibraryAlbumTracks,
            &QueryParams {
                query: album.to_string(),
            },
        )
    }
    fn genre_tracks(&self, genre: &str) -> HostResult<Vec<Track>> {
        self.callbacks.query(
            QueryType::LibraryGenreTracks,
            &QueryParams {
                query: genre.to_string(),
            },
        )
    }
    fn album_cover(&self, artist: &str, album: &str, hash: &str) -> HostResult<AlbumCover> {
        self.callbacks.query(
            QueryType::AlbumCover,
            &AlbumCoverParams {
                artist: artist.to_string(),
                album: album.to_string(),
                client_hash: hash.to_string(),
            },
        )
    }
    fn album_cover_page(&self, offset: i32, limit: i32) -> HostResult<Page<AlbumCoverItem>> {
        self.callbacks.query(
            QueryType::AlbumCoverBatch,
            &PaginationParams { offset, limit },
        )
    }
    fn cover_cache_status(&self) -> HostResult<bool> {
        self.callbacks
            .query_no_params(QueryType::CoverCacheBuildStatus)
    }
    fn album_identifiers(&self) -> HostResult<Vec<AlbumIdentifier>> {
        self.callbacks.query_no_params(QueryType::AlbumIdentifiers)
    }
    fn artwork_raw(&self, path: &str) -> HostResult<Vec<u8>> {
        self.callbacks
            .query::<_, Bytes>(
                QueryType::ArtworkRawForPath,
                &PathParams {
                    path: path.to_string(),
                },
            )
            .map(|bytes| bytes.0)
    }
    fn artwork_location(&self, path: &str) -> HostResult<ArtworkLocation> {
        self.callbacks.query(
            QueryType::ArtworkLocationForPath,
            &PathParams {
                path: path.to_string(),
            },
        )
    }
    fn batch_metadata(&self, paths: Vec<String>) -> HostResult<Vec<TrackMetadata>> {
        self.callbacks
            .query(QueryType::BatchMetadata, &BatchMetadataParams { paths })
    }
    fn track_paths(&self) -> HostResult<Vec<String>> {
        self.callbacks.query_no_params(QueryType::LibraryTrackPaths)
    }
    fn excluded_paths(&self) -> HostResult<Vec<String>> {
        let result: QueueExclusions = self.callbacks.query_no_params(QueryType::QueueExclusions)?;
        result.into_paths()
    }
    fn media_paths(&self, source: LibrarySource) -> HostResult<Vec<String>> {
        self.callbacks.query(
            QueryType::MediaPaths,
            &SourceParams {
                source: source as i32,
            },
        )
    }
    fn tracks_for_paths(&self, paths: Vec<String>) -> HostResult<Vec<Track>> {
        self.callbacks
            .query(QueryType::LibraryTracksForPaths, &PathsParams { paths })
    }
    fn tracks_detailed_for_paths(&self, paths: Vec<String>) -> HostResult<Vec<TrackTags>> {
        self.callbacks
            .query(QueryType::LibraryTrackTags, &PathsParams { paths })
    }
    fn sync_delta(&self, updated_since: i64) -> HostResult<SyncDelta> {
        self.callbacks.query(
            QueryType::LibrarySyncDelta,
            &SyncDeltaParams { updated_since },
        )
    }
    fn field_names(&self, fields: Vec<i32>) -> HostResult<Vec<String>> {
        self.callbacks
            .query(QueryType::TagFieldNames, &FieldsParams { fields })
    }
    fn tags_for_paths(&self, fields: Vec<i32>, paths: Vec<String>) -> HostResult<Vec<PathTags>> {
        self.callbacks.query(
            QueryType::TagsForPaths,
            &TagsForPathsParams { fields, paths },
        )
    }
    fn radio_stations(&self) -> HostResult<Vec<RadioStation>> {
        self.callbacks.query_no_params(QueryType::RadioStations)
    }
}

impl PlaylistHost for FfiProviders {
    fn play_list_item(&self, index: i32) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::NowPlayingListPlay, &IndexParams { index })
    }
    fn remove_list_item(&self, index: i32) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::NowPlayingListRemove, &IndexParams { index })
    }
    fn move_list_item(&self, from: i32, to: i32) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::NowPlayingListMove, &MoveParams { from, to })
    }
    fn search_list(&self, query: &str) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::NowPlayingListSearch,
            &StringValueParams {
                value: query.to_string(),
            },
        )
    }
    fn clear_list(&self) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::NowPlayingListClear, &())
    }
    fn queue(&self, queue_type: QueueType, files: Vec<String>, play: &str) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::NowPlayingQueue,
            &NowPlayingQueueParams {
                queue_type,
                files,
                play: play.to_string(),
            },
        )
    }
    fn play_all(&self, shuffle: bool) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::LibraryPlayAll,
            &SetBoolParams { value: shuffle },
        )
    }
    fn playlists(&self) -> HostResult<Vec<Playlist>> {
        self.callbacks.query_no_params(QueryType::PlaylistList)
    }
    fn play_playlist(&self, url: &str) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::PlaylistPlay,
            &StringValueParams {
                value: url.to_string(),
            },
        )
    }
    fn playlist_files(&self, url: &str) -> HostResult<PlaylistFiles> {
        self.callbacks.query(
            QueryType::PlaylistTracks,
            &QueryParams {
                query: url.to_string(),
            },
        )
    }
    fn playlist_catalog(&self) -> HostResult<Vec<PlaylistEntry>> {
        self.callbacks.query_no_params(QueryType::PlaylistCatalog)
    }
    fn create_playlist(&self, folder: &str, name: &str, paths: Vec<String>) -> HostResult<String> {
        let url: String = self.callbacks.query(
            QueryType::PlaylistCreate,
            &PlaylistCreateParams {
                folder: folder.to_string(),
                name: name.to_string(),
                files: paths,
            },
        )?;
        if url.is_empty() {
            return Err("MusicBee did not create the playlist".into());
        }
        Ok(url)
    }
    fn delete_playlist(&self, url: &str) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::PlaylistDelete,
            &StringValueParams {
                value: url.to_string(),
            },
        )
    }
    fn append_to_playlist(&self, url: &str, paths: Vec<String>) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::PlaylistAppend,
            &PlaylistFilesParams {
                url: url.to_string(),
                files: paths,
            },
        )
    }
    fn set_playlist_files(&self, url: &str, paths: Vec<String>) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::PlaylistSetFiles,
            &PlaylistFilesParams {
                url: url.to_string(),
                files: paths,
            },
        )
    }
}

impl PodcastHost for FfiProviders {
    fn podcast_subscriptions(
        &self,
        offset: i32,
        limit: i32,
    ) -> HostResult<Page<PodcastSubscription>> {
        self.callbacks.query(
            QueryType::PodcastSubscriptions,
            &PaginationParams { offset, limit },
        )
    }
    fn podcast_subscription(&self, id: &str) -> HostResult<Vec<PodcastSubscription>> {
        self.callbacks.query(
            QueryType::PodcastSubscription,
            &QueryParams {
                query: id.to_string(),
            },
        )
    }
    fn podcast_episodes(
        &self,
        id: &str,
        offset: i32,
        limit: i32,
    ) -> HostResult<Page<PodcastEpisode>> {
        self.callbacks.query(
            QueryType::PodcastEpisodes,
            &PodcastEpisodesParams {
                id: id.to_string(),
                offset,
                limit,
            },
        )
    }
    fn podcast_episode(&self, id: &str, index: i32) -> HostResult<Vec<PodcastEpisode>> {
        self.callbacks.query(
            QueryType::PodcastEpisode,
            &PodcastEpisodeParams {
                id: id.to_string(),
                index,
            },
        )
    }
    fn podcast_artwork(&self, id: &str) -> HostResult<String> {
        self.callbacks.query(
            QueryType::PodcastArtwork,
            &QueryParams {
                query: id.to_string(),
            },
        )
    }
}

impl SystemHost for FfiProviders {
    fn close_musicbee(&self) -> HostResult<()> {
        self.callbacks
            .execute_command(CommandType::CloseMusicBee, &())
    }
    fn plugin_version(&self) -> HostResult<String> {
        self.callbacks.query_no_params(QueryType::PluginVersion)
    }
    fn set_background_task_message(&self, message: &str) -> HostResult<()> {
        self.callbacks.execute_command(
            CommandType::SetBackgroundTaskMessage,
            &StringValueParams {
                value: message.to_string(),
            },
        )
    }
    fn emit_event(&self, event_type: crate::ffi::types::HostEventType, payload: &[u8]) {
        self.callbacks.emit_event(event_type, payload);
    }
}

#[cfg(test)]
mod bytes_tests {
    use super::Bytes;

    #[test]
    fn a_messagepack_bin_reads_as_its_bytes() {
        // bin8 holding three bytes, as MessagePack-CSharp writes a byte[].
        let bytes: Bytes = rmp_serde::from_slice(&[0xC4, 0x03, 0xFF, 0xD8, 0x01]).unwrap();
        assert_eq!(bytes.0, [0xFF, 0xD8, 0x01]);
        let empty: Bytes = rmp_serde::from_slice(&[0xC4, 0x00]).unwrap();
        assert!(empty.0.is_empty());
    }

    #[test]
    fn a_string_is_not_taken_for_bytes() {
        assert!(rmp_serde::from_slice::<Bytes>(&[0xA2, b'h', b'i']).is_err());
    }
}

#[cfg(test)]
mod exclusion_tests {
    use super::QueueExclusions;
    use crate::providers::HostError;

    #[test]
    fn only_a_complete_host_listing_can_authorize_an_empty_exclusion_set() {
        let decode = |status: &str| {
            let bytes =
                rmp_serde::to_vec_named(&serde_json::json!({"status":status,"paths":[]})).unwrap();
            rmp_serde::from_slice::<QueueExclusions>(&bytes)
        };
        assert!(decode("Complete").unwrap().into_paths().unwrap().is_empty());
        assert!(matches!(
            decode("Unavailable").unwrap().into_paths(),
            Err(HostError::Unreachable(_))
        ));
        assert!(decode("Unknown").is_err());
    }
}
