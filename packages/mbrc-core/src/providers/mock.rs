//! `MockProviders`: the test fixture behind the handler unit tests.

use super::{
    HostError, HostResult, LibraryHost, PlayerHost, PlaylistHost, PodcastHost, SystemHost,
    TrackHost,
};
use crate::ffi::dtos::{ArtworkLocation, PathTags, TagWriteOutcome, TagWriteResult};
use crate::ffi::types::LibrarySource;
use crate::protocol::messages::{
    AlbumCover, AlbumCoverItem, AlbumData, AlbumIdentifier, ArtistData, Cover, GenreData,
    LastfmStatus, Lyrics, NowPlayingListTrack, NowPlayingOrder, OutputDevices, Page,
    PlaybackPositionResponse, PlayerState, Playlist, PlaylistEntry, PlaylistFiles, PodcastEpisode,
    PodcastSubscription, RadioStation, RepeatMode, SyncDelta, Track, TrackDetails, TrackInfo,
    TrackMetadata, TrackTags,
};

/// Test double: returns configurable canned data and records the calls made.
#[derive(Default)]
pub struct MockProviders {
    pub queue_error: Option<HostError>,
    /// How long `output_devices` takes, standing in for a slow host call.
    pub output_devices_stall: Option<std::time::Duration>,
    pub player_state: PlayerState,
    pub output_devices: OutputDevices,
    pub position: PlaybackPositionResponse,
    pub track_info: TrackInfo,
    pub read_track: Option<Box<dyn Fn() -> HostResult<TrackInfo> + Send + Sync>>,
    pub track_details: TrackDetails,
    pub cover: Cover,
    pub lyrics: Lyrics,
    pub rating: String,
    pub lfm_rating: LastfmStatus,
    pub now_playing_list: Page<NowPlayingListTrack>,
    pub now_playing_list_ordered: Page<NowPlayingListTrack>,
    pub now_playing_list_paths: Vec<String>,
    pub on_list_paths: Option<Box<dyn Fn() + Send + Sync>>,
    pub now_playing_list_order: NowPlayingOrder,
    /// The storage index whose removal the host refuses, if any.
    pub refuse_remove_at: Option<i32>,
    pub podcast_subscriptions: Page<PodcastSubscription>,
    pub podcast_episodes: Page<PodcastEpisode>,
    pub podcast_artwork: String,
    /// Artist name -> the thumbnail path `artist_picture_thumb` answers.
    pub artist_thumbs: std::collections::HashMap<String, String>,
    /// Makes `artist_picture_thumb` take this long, as MusicBee does when it downloads.
    pub artist_thumb_stall: Option<std::time::Duration>,
    pub browse_genres: Page<GenreData>,
    pub browse_artists: Page<ArtistData>,
    pub browse_albums: Page<AlbumData>,
    pub browse_tracks: Page<Track>,
    pub genre_artists: Vec<ArtistData>,
    pub artist_albums: Vec<AlbumData>,
    pub album_tracks: Vec<Track>,
    pub genre_tracks: Vec<Track>,
    pub album_cover: AlbumCover,
    pub album_cover_page: Page<AlbumCoverItem>,
    pub cover_cache_status: bool,
    pub has_lastfm_account: bool,
    pub album_identifiers: Vec<AlbumIdentifier>,
    pub artwork_raw: Vec<u8>,
    pub batch_metadata: Vec<TrackMetadata>,
    pub track_paths: Vec<String>,
    pub excluded_paths: Vec<String>,
    pub read_exclusions: Option<Box<dyn Fn() -> HostResult<Vec<String>> + Send + Sync>>,
    /// Each category's listing, keyed by its `LibrarySource` flag.
    pub media_paths: std::sync::Mutex<std::collections::HashMap<i32, Vec<String>>>,
    pub tracks_for_paths: Vec<Track>,
    pub tracks_detailed: Vec<TrackTags>,
    pub sync_delta: SyncDelta,
    pub radio_stations: Page<RadioStation>,
    pub playlists: Page<Playlist>,
    pub playlist_files: PlaylistFiles,
    pub playlist_catalog: Page<PlaylistEntry>,
    /// What the last playlist write left, read back in place of
    /// `playlist_files` once set, as the host would.
    pub written_playlist: std::sync::Mutex<Option<Vec<String>>>,
    /// Refuse every playlist write, as a host would for a read-only file.
    pub refuse_playlist_writes: bool,
    pub playlist_write_limit: Option<usize>,
    pub fail_playlist_reads: bool,
    pub stored_playlist_separator: Option<char>,
    pub plugin_version: String,
    pub calls: std::sync::Mutex<Vec<String>>,
    /// The user's field names, by MusicBee field id.
    pub field_names: std::collections::HashMap<i32, String>,
    /// Fields whose writes MusicBee accepts and does not keep, the way a custom
    /// field with no tag set up behaves: the field keeps its previous value.
    pub dropped_fields: Vec<i32>,
    /// Every file's field values by MusicBee field id; tag writes land here.
    pub file_tags:
        std::sync::Mutex<std::collections::HashMap<String, std::collections::HashMap<i32, String>>>,
}

impl MockProviders {
    fn record(&self, name: impl Into<String>) {
        self.calls.lock().unwrap().push(name.into());
    }
    pub fn recorded(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl PlayerHost for MockProviders {
    fn play(&self) -> HostResult<()> {
        self.record("play");
        Ok(())
    }
    fn pause(&self) -> HostResult<()> {
        self.record("pause");
        Ok(())
    }
    fn play_pause(&self) -> HostResult<()> {
        self.record("play_pause");
        Ok(())
    }
    fn stop(&self) -> HostResult<()> {
        self.record("stop");
        Ok(())
    }
    fn next(&self) -> HostResult<()> {
        self.record("next");
        Ok(())
    }
    fn previous(&self) -> HostResult<()> {
        self.record("previous");
        Ok(())
    }
    fn set_volume(&self, volume: i32) -> HostResult<()> {
        self.record(format!("set_volume({volume})"));
        Ok(())
    }
    fn set_position(&self, position_ms: i32) -> HostResult<()> {
        self.record(format!("set_position({position_ms})"));
        Ok(())
    }
    fn player_state(&self) -> HostResult<PlayerState> {
        self.record("player_state");
        Ok(self.player_state.clone())
    }
    fn set_mute(&self, value: bool) -> HostResult<()> {
        self.record(format!("set_mute({value})"));
        Ok(())
    }
    fn set_shuffle(&self, value: bool) -> HostResult<()> {
        self.record(format!("set_shuffle({value})"));
        Ok(())
    }
    fn set_auto_dj(&self, value: bool) -> HostResult<()> {
        self.record(format!("set_auto_dj({value})"));
        Ok(())
    }
    fn set_repeat(&self, mode: RepeatMode) -> HostResult<()> {
        self.record(format!("set_repeat({mode:?})"));
        Ok(())
    }
    fn set_scrobble(&self, value: bool) -> HostResult<()> {
        self.record(format!("set_scrobble({value})"));
        Ok(())
    }
    fn set_stop_after_current(&self, value: bool) -> HostResult<()> {
        self.record(format!("set_stop_after_current({value})"));
        Ok(())
    }
    fn output_devices(&self) -> HostResult<OutputDevices> {
        self.record("output_devices");
        if let Some(stall) = self.output_devices_stall {
            std::thread::sleep(stall);
        }
        Ok(self.output_devices.clone())
    }
    fn switch_output(&self, device: &str) -> HostResult<()> {
        self.record(format!("switch_output({device})"));
        Ok(())
    }
    fn has_lastfm_account(&self) -> HostResult<bool> {
        self.record("has_lastfm_account");
        Ok(self.has_lastfm_account)
    }
}

impl TrackHost for MockProviders {
    fn playback_position(&self) -> HostResult<PlaybackPositionResponse> {
        self.record("playback_position");
        Ok(self.position.clone())
    }
    fn track_info(&self) -> HostResult<TrackInfo> {
        self.record("track_info");
        self.read_track
            .as_ref()
            .map_or_else(|| Ok(self.track_info.clone()), |read| read())
    }
    fn track_details(&self) -> HostResult<TrackDetails> {
        self.record("track_details");
        Ok(self.track_details.clone())
    }
    fn cover(&self) -> HostResult<Cover> {
        self.record("cover");
        Ok(self.cover.clone())
    }
    fn lyrics(&self) -> HostResult<Lyrics> {
        self.record("lyrics");
        Ok(self.lyrics.clone())
    }
    fn rating(&self) -> HostResult<String> {
        self.record("rating");
        Ok(self.rating.clone())
    }
    fn write_rating(&self, path: String, edit: super::RatingEdit) -> HostResult<TagWriteResult> {
        if path != self.track_info.path {
            return Ok(TagWriteResult {
                outcome: TagWriteOutcome::StaleTrack,
                ..Default::default()
            });
        }
        let value = match edit {
            super::RatingEdit::Stars(value) => value.tag(),
            super::RatingEdit::Lastfm(status) => format!("{status:?}"),
        };
        self.record(format!("write_rating({path},{value})"));
        Ok(TagWriteResult {
            outcome: TagWriteOutcome::Written,
            value,
            ..Default::default()
        })
    }
    fn set_rating(&self, value: &str) -> HostResult<()> {
        self.record(format!("set_rating({value})"));
        Ok(())
    }
    fn lfm_rating(&self) -> HostResult<LastfmStatus> {
        self.record("lfm_rating");
        Ok(self.lfm_rating)
    }
    fn set_lfm_rating(&self, status: LastfmStatus) -> HostResult<()> {
        self.record(format!("set_lfm_rating({status:?})"));
        Ok(())
    }
    fn set_tag(&self, field: i32, value: &str) -> HostResult<()> {
        self.record(format!("set_tag({field},{value})"));
        Ok(())
    }
    fn now_playing_synced_lyrics(&self) -> HostResult<Lyrics> {
        self.record("now_playing_synced_lyrics");
        Ok(self.lyrics.clone())
    }
    fn now_playing_list(&self, _offset: i32, _limit: i32) -> HostResult<Page<NowPlayingListTrack>> {
        self.record("now_playing_list");
        Ok(self.now_playing_list.clone())
    }
    fn now_playing_list_ordered(
        &self,
        _offset: i32,
        _limit: i32,
    ) -> HostResult<Page<NowPlayingListTrack>> {
        self.record("now_playing_list_ordered");
        Ok(self.now_playing_list_ordered.clone())
    }
    fn now_playing_list_paths(&self) -> HostResult<Vec<String>> {
        self.record("now_playing_list_paths");
        if let Some(on_read) = &self.on_list_paths {
            on_read();
        }
        Ok(self.now_playing_list_paths.clone())
    }
    fn now_playing_list_order(&self) -> HostResult<NowPlayingOrder> {
        self.record("now_playing_list_order");
        Ok(self.now_playing_list_order.clone())
    }
    fn now_playing_tags(&self, fields: Vec<i32>) -> HostResult<PathTags> {
        self.record("now_playing_tags");
        let path = self.track_info.path.clone();
        if path.is_empty() {
            return Ok(PathTags::default());
        }
        let mut read = self.tags_for_paths(fields, vec![path])?;
        Ok(read.pop().unwrap_or_default())
    }
    /// Writes into `file_tags` under the read id, so a read after the write
    /// sees it.
    fn write_now_playing_tag(
        &self,
        path: String,
        field: i32,
        read_field: i32,
        value: String,
    ) -> HostResult<TagWriteResult> {
        self.record(format!("write_now_playing_tag({field},{value})"));
        if path != self.track_info.path {
            return Ok(TagWriteResult {
                outcome: TagWriteOutcome::StaleTrack,
                ..TagWriteResult::default()
            });
        }
        let previous = self
            .file_tags
            .lock()
            .unwrap()
            .get(&path)
            .and_then(|tags| tags.get(&read_field).cloned())
            .unwrap_or_default();
        let kept = if self.dropped_fields.contains(&field) {
            previous.clone()
        } else {
            value
        };
        self.file_tags
            .lock()
            .unwrap()
            .entry(path)
            .or_default()
            .insert(read_field, kept.clone());
        Ok(TagWriteResult {
            outcome: TagWriteOutcome::Written,
            value: kept,
            previous,
            reason: String::new(),
        })
    }
}

impl LibraryHost for MockProviders {
    fn artist_picture_thumb(&self, artist: &str) -> HostResult<String> {
        self.record(format!("artist_picture_thumb({artist})"));
        if let Some(stall) = self.artist_thumb_stall {
            std::thread::sleep(stall);
        }
        Ok(self.artist_thumbs.get(artist).cloned().unwrap_or_default())
    }
    fn browse_genres(&self) -> HostResult<Vec<GenreData>> {
        self.record("browse_genres");
        Ok(self.browse_genres.data.clone())
    }
    fn browse_artists(&self, album_artists: bool) -> HostResult<Vec<ArtistData>> {
        self.record(format!("browse_artists({album_artists})"));
        Ok(self.browse_artists.data.clone())
    }
    fn browse_albums(&self) -> HostResult<Vec<AlbumData>> {
        self.record("browse_albums");
        Ok(self.browse_albums.data.clone())
    }
    fn browse_tracks(&self) -> HostResult<Vec<Track>> {
        self.record("browse_tracks");
        Ok(self.browse_tracks.data.clone())
    }
    fn genre_artists(&self, genre: &str) -> HostResult<Vec<ArtistData>> {
        self.record(format!("genre_artists({genre})"));
        Ok(self.genre_artists.clone())
    }
    fn artist_albums(&self, artist: &str) -> HostResult<Vec<AlbumData>> {
        self.record(format!("artist_albums({artist})"));
        Ok(self.artist_albums.clone())
    }
    fn album_tracks(&self, album: &str) -> HostResult<Vec<Track>> {
        self.record(format!("album_tracks({album})"));
        Ok(self.album_tracks.clone())
    }
    fn genre_tracks(&self, genre: &str) -> HostResult<Vec<Track>> {
        self.record(format!("genre_tracks({genre})"));
        Ok(self.genre_tracks.clone())
    }
    fn album_cover(&self, artist: &str, album: &str, hash: &str) -> HostResult<AlbumCover> {
        self.record(format!("album_cover({artist},{album},{hash})"));
        Ok(self.album_cover.clone())
    }
    fn album_cover_page(&self, _offset: i32, _limit: i32) -> HostResult<Page<AlbumCoverItem>> {
        self.record("album_cover_page");
        Ok(self.album_cover_page.clone())
    }
    fn cover_cache_status(&self) -> HostResult<bool> {
        self.record("cover_cache_status");
        Ok(self.cover_cache_status)
    }
    fn album_identifiers(&self) -> HostResult<Vec<AlbumIdentifier>> {
        self.record("album_identifiers");
        Ok(self.album_identifiers.clone())
    }
    fn artwork_raw(&self, path: &str) -> HostResult<Vec<u8>> {
        self.record(format!("artwork_raw({path})"));
        Ok(self.artwork_raw.clone())
    }
    fn artwork_location(&self, path: &str) -> HostResult<ArtworkLocation> {
        self.record(format!("artwork_location({path})"));
        Ok(ArtworkLocation::default())
    }
    fn batch_metadata(&self, paths: Vec<String>) -> HostResult<Vec<TrackMetadata>> {
        self.record(format!("batch_metadata({})", paths.len()));
        Ok(self.batch_metadata.clone())
    }
    fn track_paths(&self) -> HostResult<Vec<String>> {
        self.record("track_paths");
        Ok(self.track_paths.clone())
    }
    fn excluded_paths(&self) -> HostResult<Vec<String>> {
        self.record("excluded_paths");
        if let Some(read) = &self.read_exclusions {
            return read();
        }
        Ok(self.excluded_paths.clone())
    }
    fn media_paths(&self, source: LibrarySource) -> HostResult<Vec<String>> {
        self.record(format!("media_paths({})", source as i32));
        Ok(self
            .media_paths
            .lock()
            .unwrap()
            .get(&(source as i32))
            .cloned()
            .unwrap_or_default())
    }
    fn tracks_for_paths(&self, paths: Vec<String>) -> HostResult<Vec<Track>> {
        self.record(format!("tracks_for_paths({})", paths.len()));
        Ok(self.tracks_for_paths.clone())
    }
    /// Only the paths asked for, as the host answers: a caller that sums what
    /// comes back must get the window it asked about, not the whole fixture.
    fn tracks_detailed_for_paths(&self, paths: Vec<String>) -> HostResult<Vec<TrackTags>> {
        self.record(format!("tracks_detailed_for_paths({})", paths.len()));
        Ok(self
            .tracks_detailed
            .iter()
            .filter(|t| paths.contains(&t.src))
            .cloned()
            .collect())
    }
    fn sync_delta(&self, updated_since: i64) -> HostResult<SyncDelta> {
        self.record(format!("sync_delta({updated_since})"));
        Ok(self.sync_delta.clone())
    }
    fn field_names(&self, fields: Vec<i32>) -> HostResult<Vec<String>> {
        self.record("field_names");
        Ok(fields
            .iter()
            .map(|f| self.field_names.get(f).cloned().unwrap_or_default())
            .collect())
    }
    fn tags_for_paths(&self, fields: Vec<i32>, paths: Vec<String>) -> HostResult<Vec<PathTags>> {
        self.record(format!("tags_for_paths({})", paths.len()));
        let files = self.file_tags.lock().unwrap();
        Ok(paths
            .into_iter()
            .map(|path| {
                let tags = files.get(&path);
                let values = fields
                    .iter()
                    .map(|f| tags.and_then(|t| t.get(f)).cloned().unwrap_or_default())
                    .collect();
                PathTags { path, values }
            })
            .collect())
    }
    fn radio_stations(&self) -> HostResult<Vec<RadioStation>> {
        self.record("radio_stations");
        Ok(self.radio_stations.data.clone())
    }
}

impl PlaylistHost for MockProviders {
    fn play_list_item(&self, index: i32) -> HostResult<()> {
        self.record(format!("play_list_item({index})"));
        Ok(())
    }
    fn remove_list_item(&self, index: i32) -> HostResult<()> {
        if self.refuse_remove_at == Some(index) {
            return Err(HostError::Refused(format!(
                "host refused to remove {index}"
            )));
        }
        self.record(format!("remove_list_item({index})"));
        Ok(())
    }
    fn move_list_item(&self, from: i32, to: i32) -> HostResult<()> {
        self.record(format!("move_list_item({from},{to})"));
        Ok(())
    }
    fn search_list(&self, query: &str) -> HostResult<()> {
        self.record(format!("search_list({query})"));
        Ok(())
    }
    fn clear_list(&self) -> HostResult<()> {
        self.record("clear_list()".to_owned());
        Ok(())
    }
    fn queue(&self, plan: crate::queue::QueuePlan<'_>) -> HostResult<()> {
        let crate::ffi::dtos::NowPlayingQueueParams {
            queue_type,
            files,
            play,
        } = plan.into();
        self.record(format!(
            "queue({queue_type:?},[{}],{play})",
            files.join(",")
        ));
        self.queue_error.clone().map_or(Ok(()), Err)
    }
    fn play_all(&self, shuffle: bool) -> HostResult<()> {
        self.record(format!("play_all({shuffle})"));
        Ok(())
    }
    fn playlists(&self) -> HostResult<Vec<Playlist>> {
        self.record("playlists");
        Ok(self.playlists.data.clone())
    }
    fn play_playlist(&self, url: &str) -> HostResult<()> {
        self.record(format!("play_playlist({url})"));
        Ok(())
    }
    fn playlist_files(&self, url: &str) -> HostResult<PlaylistFiles> {
        self.record(format!("playlist_files({url})"));
        if self.fail_playlist_reads {
            return Err(HostError::Failed("unreadable".into()));
        }
        let mut files = self.playlist_files.clone();
        if let Some(written) = self.written_playlist.lock().unwrap().clone() {
            files.paths = written;
        }
        Ok(files)
    }
    fn playlist_catalog(&self) -> HostResult<Vec<PlaylistEntry>> {
        self.record("playlist_catalog");
        Ok(self.playlist_catalog.data.clone())
    }
    fn create_playlist(&self, folder: &str, name: &str, paths: Vec<String>) -> HostResult<String> {
        self.record(format!(
            "create_playlist({folder}, {name}, {})",
            paths.len()
        ));
        if self.refuse_playlist_writes {
            return Err(HostError::Refused("refused".into()));
        }
        *self.written_playlist.lock().unwrap() = Some(paths);
        Ok(format!("{folder}/{name}.mbp"))
    }
    fn apply_playlist_change(
        &self,
        url: &str,
        expected: Option<&PlaylistFiles>,
        change: super::PlaylistChange<'_>,
    ) -> HostResult<()> {
        use super::PlaylistChange;
        let mut written = self.written_playlist.lock().unwrap();
        let paths = written.as_ref().unwrap_or(&self.playlist_files.paths);
        if expected
            .is_some_and(|files| files.kind != self.playlist_files.kind || files.paths != *paths)
        {
            return Err(HostError::StalePlaylist);
        }
        let mut next = match change {
            PlaylistChange::Delete => {
                self.record(format!("delete_playlist({url})"));
                None
            }
            PlaylistChange::Append(extra) => {
                self.record(format!("append_to_playlist({url}, {})", extra.len()));
                Some([paths.as_slice(), extra].concat())
            }
            PlaylistChange::Replace(files) => {
                self.record(format!("set_playlist_files({url})"));
                Some(files.to_vec())
            }
        };
        if self.refuse_playlist_writes {
            return Err(HostError::Refused("refused".into()));
        }
        if let (Some(limit), Some(files)) = (self.playlist_write_limit, &mut next) {
            files.truncate(limit);
        }
        if let (Some(separator), Some(files)) = (self.stored_playlist_separator, &mut next) {
            for file in files {
                *file = file.replace(['/', '\\'], &separator.to_string());
            }
        }
        *written = next;
        Ok(())
    }
}

impl PodcastHost for MockProviders {
    fn podcast_subscriptions(
        &self,
        _offset: i32,
        _limit: i32,
    ) -> HostResult<Page<PodcastSubscription>> {
        self.record("podcast_subscriptions");
        Ok(self.podcast_subscriptions.clone())
    }
    fn podcast_subscription(&self, id: &str) -> HostResult<Vec<PodcastSubscription>> {
        self.record(format!("podcast_subscription({id})"));
        Ok(self
            .podcast_subscriptions
            .data
            .iter()
            .filter(|s| s.id == id)
            .cloned()
            .collect())
    }
    fn podcast_episodes(
        &self,
        id: &str,
        _offset: i32,
        _limit: i32,
    ) -> HostResult<Page<PodcastEpisode>> {
        self.record(format!("podcast_episodes({id})"));
        Ok(self.podcast_episodes.clone())
    }
    fn podcast_episode(&self, id: &str, index: i32) -> HostResult<Vec<PodcastEpisode>> {
        self.record(format!("podcast_episode({id},{index})"));
        Ok(self
            .podcast_episodes
            .data
            .iter()
            .filter(|e| e.index == index)
            .cloned()
            .collect())
    }
    fn podcast_artwork(&self, id: &str) -> HostResult<String> {
        self.record(format!("podcast_artwork({id})"));
        Ok(self.podcast_artwork.clone())
    }
}

impl SystemHost for MockProviders {
    fn close_musicbee(&self) -> HostResult<()> {
        self.record("close_musicbee");
        Ok(())
    }
    fn plugin_version(&self) -> HostResult<String> {
        self.record("plugin_version");
        Ok(self.plugin_version.clone())
    }
    fn set_background_task_message(&self, message: &str) -> HostResult<()> {
        self.record(format!("set_background_task_message({message})"));
        Ok(())
    }
}
