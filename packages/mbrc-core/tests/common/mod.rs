//! Shared test fixtures: a fully-populated `Providers` returning representative
//! data so every response field of every domain is observable. Used by both the
//! V4 golden-replay schema test and the V6 golden-snapshot test.
//!
//! `tracks_detailed_for_paths` returns a populated `TrackTags` (the V6 canonical
//! track source); the V4 golden path does not use it, so this is additive.

#![allow(dead_code)]

use mbrc_core::protocol::messages::*;
use mbrc_core::providers::HostResult;
use mbrc_core::providers::prelude::*;

/// A provider returning fully-populated representative data so every field of
/// every response schema is observable.
#[derive(Default)]
pub struct FixtureProviders {
    pub extra_tracks: Vec<String>,
    playlist: std::sync::Mutex<Option<Vec<String>>>,
}

fn track() -> Track {
    Track {
        src: "C:\\Music\\s.mp3".into(),
        artist: "Artist".into(),
        title: "Title".into(),
        trackno: 1,
        disc: 1,
        album: "Album".into(),
        album_artist: "AlbumArtist".into(),
        genre: "Rock".into(),
    }
}

fn subscription() -> PodcastSubscription {
    PodcastSubscription {
        id: "sub-1".into(),
        title: "A Podcast".into(),
        grouping: "Grouping".into(),
        genre: "Technology".into(),
        description: "About things".into(),
        downloaded_count: 2,
        episode_count: 3,
    }
}

fn episode() -> PodcastEpisode {
    PodcastEpisode {
        index: 0,
        id: "ep-1".into(),
        title: "An Episode".into(),
        date: "2026-01-15T00:00:00Z".into(),
        description: "What happens".into(),
        duration: "1:23:45".into(),
        is_downloaded: true,
        has_been_played: false,
        url: "https://feed/1.mp3".into(),
        author: "The Hosts".into(),
    }
}

/// The fixture's value for a MusicBee field id: two genres, a custom score and
/// two instruments, every other field empty.
fn fixture_field(field: i32) -> String {
    match field {
        59 => "Rock; Jazz".into(),
        46 => "8".into(),
        47 => "Bass; Cello".into(),
        _ => String::new(),
    }
}

impl PlayerHost for FixtureProviders {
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
    fn set_volume(&self, _v: i32) -> HostResult<()> {
        Ok(())
    }
    fn set_position(&self, _v: i32) -> HostResult<()> {
        Ok(())
    }
    fn player_state(&self) -> HostResult<PlayerState> {
        Ok(PlayerState {
            play_state: PlayState::Playing,
            volume: 75,
            mute: false,
            shuffle: ShuffleMode::Off,
            repeat: RepeatMode::None,
            position: 1000,
            scrobble: true,
            stop_after_current: false,
        })
    }
    fn set_mute(&self, _v: bool) -> HostResult<()> {
        Ok(())
    }
    fn set_shuffle(&self, _v: bool) -> HostResult<()> {
        Ok(())
    }
    fn set_auto_dj(&self, _v: bool) -> HostResult<()> {
        Ok(())
    }
    fn set_repeat(&self, _m: RepeatMode) -> HostResult<()> {
        Ok(())
    }
    fn set_scrobble(&self, _v: bool) -> HostResult<()> {
        Ok(())
    }
    fn set_stop_after_current(&self, _v: bool) -> HostResult<()> {
        Ok(())
    }
    fn output_devices(&self) -> HostResult<OutputDevices> {
        Ok(OutputDevices {
            active: "Speakers".into(),
            devices: vec!["Speakers".into(), "Headphones".into()],
        })
    }
    fn switch_output(&self, _d: &str) -> HostResult<()> {
        Ok(())
    }
    fn has_lastfm_account(&self) -> HostResult<bool> {
        Ok(true)
    }
}

impl TrackHost for FixtureProviders {
    fn playback_position(&self) -> HostResult<PlaybackPositionResponse> {
        Ok(PlaybackPositionResponse {
            current: 1000,
            total: 240000,
        })
    }
    fn track_info(&self) -> HostResult<TrackInfo> {
        Ok(TrackInfo {
            artist: "Artist".into(),
            title: "Title".into(),
            album: "Album".into(),
            year: "2024".into(),
            path: "C:\\Music\\s.mp3".into(),
            multi_artist: "Artist".into(),
        })
    }
    fn track_details(&self) -> HostResult<TrackDetails> {
        Ok(TrackDetails {
            album_artist: "AlbumArtist".into(),
            genre: "Rock".into(),
            track_no: "1".into(),
            track_count: "10".into(),
            disc_no: "1".into(),
            disc_count: "1".into(),
            publisher: "Label".into(),
            composer: "Composer".into(),
            comment: "c".into(),
            grouping: "g".into(),
            rating_album: "5".into(),
            encoder: "LAME".into(),
            kind: "mp3".into(),
            format: "MPEG".into(),
            size: "1".into(),
            channels: "2".into(),
            sample_rate: "44100".into(),
            bitrate: "320".into(),
            date_modified: "2024".into(),
            date_added: "2024".into(),
            last_played: "2024".into(),
            play_count: "1".into(),
            skip_count: "0".into(),
            duration: "240000".into(),
            size_bytes: 1,
            date_modified_utc: "2024-01-02T03:04:05Z".into(),
            last_played_utc: "2024-01-02T03:04:05Z".into(),
        })
    }
    fn cover(&self) -> HostResult<Cover> {
        Ok(Cover {
            status: 200,
            cover: "base64".into(),
        })
    }
    fn lyrics(&self) -> HostResult<Lyrics> {
        Ok(Lyrics {
            status: 200,
            lyrics: "la la".into(),
        })
    }
    fn rating(&self) -> HostResult<String> {
        Ok("4".into())
    }
    fn write_rating(
        &self,
        path: String,
        edit: mbrc_core::providers::RatingEdit,
    ) -> HostResult<mbrc_core::ffi::dtos::TagWriteResult> {
        use mbrc_core::ffi::dtos::{TagWriteOutcome, TagWriteResult};
        if path != r"C:\Music\s.mp3" {
            return Ok(TagWriteResult {
                outcome: TagWriteOutcome::StaleTrack,
                ..Default::default()
            });
        }
        let value = match edit {
            mbrc_core::providers::RatingEdit::Stars(_) => self.rating()?,
            mbrc_core::providers::RatingEdit::Lastfm(_) => format!("{:?}", self.lfm_rating()?),
        };
        Ok(TagWriteResult {
            outcome: TagWriteOutcome::Written,
            value,
            ..Default::default()
        })
    }
    fn set_rating(&self, _v: &str) -> HostResult<()> {
        Ok(())
    }
    fn lfm_rating(&self) -> HostResult<LastfmStatus> {
        Ok(LastfmStatus::Love)
    }
    fn set_lfm_rating(&self, _s: LastfmStatus) -> HostResult<()> {
        Ok(())
    }
    fn set_tag(&self, _field: i32, _v: &str) -> HostResult<()> {
        Ok(())
    }
    fn now_playing_synced_lyrics(&self) -> HostResult<Lyrics> {
        Ok(Lyrics {
            status: 200,
            lyrics: "la la".into(),
        })
    }
    fn now_playing_list(&self, o: i32, l: i32) -> HostResult<Page<NowPlayingListTrack>> {
        Ok(Page {
            offset: o,
            limit: l,
            total: 1,
            data: vec![NowPlayingListTrack {
                artist: "Artist".into(),
                album: "Album".into(),
                album_artist: "AlbumArtist".into(),
                title: "Title".into(),
                path: "C:\\Music\\s.mp3".into(),
                index: 0,
            }],
        })
    }
    fn now_playing_list_ordered(&self, o: i32, l: i32) -> HostResult<Page<NowPlayingListTrack>> {
        self.now_playing_list(o, l)
    }
    fn now_playing_list_paths(&self) -> HostResult<Vec<String>> {
        Ok(self
            .now_playing_list(0, 0)?
            .data
            .into_iter()
            .map(|t| t.path)
            .collect())
    }
    fn now_playing_list_order(&self) -> HostResult<NowPlayingOrder> {
        let data = self.now_playing_list(0, 0)?.data;
        Ok(NowPlayingOrder {
            slots: data.iter().map(|t| t.index).collect(),
            paths: data.into_iter().map(|t| t.path).collect(),
        })
    }
    fn now_playing_tags(&self, fields: Vec<i32>) -> HostResult<mbrc_core::ffi::dtos::PathTags> {
        Ok(mbrc_core::ffi::dtos::PathTags {
            path: r"C:\Music\s.mp3".into(),
            values: fields.iter().map(|f| fixture_field(*f)).collect(),
        })
    }
    fn write_now_playing_tag(
        &self,
        path: String,
        _field: i32,
        read_field: i32,
        value: String,
    ) -> HostResult<mbrc_core::ffi::dtos::TagWriteResult> {
        let playing = path == r"C:\Music\s.mp3";
        Ok(mbrc_core::ffi::dtos::TagWriteResult {
            outcome: if playing {
                mbrc_core::ffi::dtos::TagWriteOutcome::Written
            } else {
                mbrc_core::ffi::dtos::TagWriteOutcome::StaleTrack
            },
            value: if playing { value } else { String::new() },
            previous: fixture_field(read_field),
            reason: String::new(),
        })
    }
}

impl LibraryHost for FixtureProviders {
    fn artist_picture_thumb(&self, _artist: &str) -> HostResult<String> {
        Ok(String::new())
    }
    fn browse_genres(&self) -> HostResult<Vec<GenreData>> {
        Ok(vec![GenreData {
            genre: "Rock".into(),
            count: 5,
        }])
    }
    fn browse_artists(&self, _aa: bool) -> HostResult<Vec<ArtistData>> {
        Ok(vec![ArtistData {
            artist: "Artist".into(),
            count: 3,
        }])
    }
    fn browse_albums(&self) -> HostResult<Vec<AlbumData>> {
        Ok(vec![AlbumData {
            album: "Album".into(),
            artist: "Artist".into(),
            count: 12,
        }])
    }
    fn browse_tracks(&self) -> HostResult<Vec<Track>> {
        Ok(vec![track()])
    }
    fn genre_artists(&self, _g: &str) -> HostResult<Vec<ArtistData>> {
        Ok(vec![ArtistData {
            artist: "Artist".into(),
            count: 3,
        }])
    }
    fn artist_albums(&self, _a: &str) -> HostResult<Vec<AlbumData>> {
        Ok(vec![AlbumData {
            album: "Album".into(),
            artist: "Artist".into(),
            count: 12,
        }])
    }
    fn album_tracks(&self, _a: &str) -> HostResult<Vec<Track>> {
        // iOS libraryalbumtracks omits album/genre - leave them empty.
        Ok(vec![Track {
            src: "C:\\Music\\s.mp3".into(),
            artist: "Artist".into(),
            title: "Title".into(),
            trackno: 1,
            disc: 1,
            album_artist: "AlbumArtist".into(),
            ..Default::default()
        }])
    }
    fn genre_tracks(&self, genre: &str) -> HostResult<Vec<Track>> {
        Ok(vec![Track {
            src: "C:\\Music\\g.mp3".into(),
            artist: "Artist".into(),
            title: "Title".into(),
            trackno: 1,
            disc: 1,
            album_artist: "AlbumArtist".into(),
            genre: genre.into(),
            ..Default::default()
        }])
    }
    fn album_cover(&self, _ar: &str, _al: &str, _h: &str) -> HostResult<AlbumCover> {
        Ok(AlbumCover {
            status: 200,
            artist: "Artist".into(),
            album: "Album".into(),
            cover: "base64".into(),
            hash: "sha1".into(),
        })
    }
    fn album_cover_page(&self, o: i32, l: i32) -> HostResult<Page<AlbumCoverItem>> {
        Ok(Page {
            offset: o,
            limit: l,
            total: 1,
            data: vec![AlbumCoverItem {
                album: "Album".into(),
                artist: "Artist".into(),
                cover: "base64".into(),
                status: 200,
                hash: "sha1".into(),
            }],
        })
    }
    fn cover_cache_status(&self) -> HostResult<bool> {
        Ok(false)
    }
    fn album_identifiers(&self) -> HostResult<Vec<AlbumIdentifier>> {
        Ok(vec![AlbumIdentifier {
            artist: "AlbumArtist".into(),
            album: "Album".into(),
            path: "C:\\Music\\s.mp3".into(),
            modified: 0,
        }])
    }
    fn artwork_raw(&self, _path: &str) -> HostResult<Vec<u8>> {
        Ok(Vec::new())
    }
    fn artwork_location(&self, _path: &str) -> HostResult<mbrc_core::ffi::dtos::ArtworkLocation> {
        Ok(mbrc_core::ffi::dtos::ArtworkLocation::default())
    }
    fn batch_metadata(&self, _paths: Vec<String>) -> HostResult<Vec<TrackMetadata>> {
        Ok(vec![TrackMetadata {
            path: "C:\\Music\\s.mp3".into(),
            artist: "AlbumArtist".into(),
            album: "Album".into(),
        }])
    }
    fn track_paths(&self) -> HostResult<Vec<String>> {
        let mut paths = vec![track().src];
        paths.extend_from_slice(&self.extra_tracks);
        Ok(paths)
    }
    fn excluded_paths(&self) -> HostResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn media_paths(&self, source: mbrc_core::ffi::types::LibrarySource) -> HostResult<Vec<String>> {
        Ok(match source {
            mbrc_core::ffi::types::LibrarySource::Videos => vec![r"\\host\media\v.mp4".into()],
            _ => Vec::new(),
        })
    }
    fn tracks_for_paths(&self, _paths: Vec<String>) -> HostResult<Vec<Track>> {
        Ok(vec![track()])
    }
    /// One populated track per requested path, carrying the raw tag values the
    /// core parses: years inside full dates, an `m:ss` duration, a rating, and an
    /// ISO `date_added`.
    fn tracks_detailed_for_paths(&self, paths: Vec<String>) -> HostResult<Vec<TrackTags>> {
        Ok(paths
            .into_iter()
            .map(|src| TrackTags {
                src,
                artist: "Artist".into(),
                title: "Title".into(),
                album: "Album".into(),
                album_artist: "AlbumArtist".into(),
                track_no: 1,
                disc_no: 1,
                genres: String::new(),
                genre: "Rock".into(),
                multi_artist: "Artist".into(),
                multi_composer: "Composer".into(),
                year: "12/03/2007".into(),
                original_year: "1998-05-01".into(),
                duration: "4:00".into(),
                rating: "4.5".into(),
                date_added: "2024-01-02T03:04:05Z".into(),
            })
            .collect())
    }
    fn sync_delta(&self, _updated_since: i64) -> HostResult<SyncDelta> {
        Ok(SyncDelta::default())
    }
    fn field_names(&self, fields: Vec<i32>) -> HostResult<Vec<String>> {
        Ok(fields
            .iter()
            .map(|f| match f {
                46 => "Energy".into(),
                47 => "Instruments".into(),
                _ => String::new(),
            })
            .collect())
    }
    fn tags_for_paths(
        &self,
        fields: Vec<i32>,
        paths: Vec<String>,
    ) -> HostResult<Vec<mbrc_core::ffi::dtos::PathTags>> {
        Ok(paths
            .into_iter()
            .map(|path| mbrc_core::ffi::dtos::PathTags {
                path,
                values: fields.iter().map(|f| fixture_field(*f)).collect(),
            })
            .collect())
    }
    fn radio_stations(&self) -> HostResult<Vec<RadioStation>> {
        Ok(vec![RadioStation {
            name: "Radio".into(),
            url: "http://s".into(),
        }])
    }
}

impl PlaylistHost for FixtureProviders {
    fn play_list_item(&self, _i: i32) -> HostResult<()> {
        Ok(())
    }
    fn remove_list_item(&self, _i: i32) -> HostResult<()> {
        Ok(())
    }
    fn move_list_item(&self, _f: i32, _t: i32) -> HostResult<()> {
        Ok(())
    }
    fn search_list(&self, _q: &str) -> HostResult<()> {
        Ok(())
    }
    fn clear_list(&self) -> HostResult<()> {
        Ok(())
    }
    fn queue(&self, _plan: mbrc_core::queue::QueuePlan<'_>) -> HostResult<()> {
        Ok(())
    }
    fn play_all(&self, _s: bool) -> HostResult<()> {
        Ok(())
    }
    fn playlists(&self) -> HostResult<Vec<Playlist>> {
        let mut lists = vec![Playlist {
            url: "playlist://x".into(),
            name: "X".into(),
        }];
        lists.extend([1, 2, 27].map(|id| Playlist {
            url: format!(r"\\host\media\item-{id}.mbp"),
            name: format!("Playlist {id}"),
        }));
        Ok(lists)
    }
    fn play_playlist(&self, _u: &str) -> HostResult<()> {
        Ok(())
    }
    fn playlist_files(&self, _u: &str) -> HostResult<mbrc_core::protocol::messages::PlaylistFiles> {
        Ok(PlaylistFiles {
            name: "X".into(),
            paths: self
                .playlist
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| vec!["C:\\Music\\a.mp3".into(), "C:\\Music\\b.mp3".into()]),
            kind: "Mbp".into(),
        })
    }
    fn playlist_catalog(&self) -> HostResult<Vec<PlaylistEntry>> {
        Ok(vec![PlaylistEntry {
            url: "playlist://x".into(),
            name: "X".into(),
            kind: "Mbp".into(),
        }])
    }
    fn create_playlist(&self, _f: &str, n: &str, paths: Vec<String>) -> HostResult<String> {
        *self.playlist.lock().unwrap() = Some(paths);
        Ok(format!("playlist://{n}"))
    }
    fn apply_playlist_change(
        &self,
        _url: &str,
        expected: Option<&PlaylistFiles>,
        change: mbrc_core::providers::PlaylistChange<'_>,
    ) -> HostResult<()> {
        use mbrc_core::providers::PlaylistChange;
        *self.playlist.lock().unwrap() = match change {
            PlaylistChange::Delete => None,
            PlaylistChange::Append(paths) => {
                Some([expected.unwrap().paths.as_slice(), paths].concat())
            }
            PlaylistChange::Replace(paths) => Some(paths.to_vec()),
        };
        Ok(())
    }
}

impl PodcastHost for FixtureProviders {
    fn podcast_subscriptions(&self, o: i32, l: i32) -> HostResult<Page<PodcastSubscription>> {
        Ok(Page {
            offset: o,
            limit: l,
            total: 1,
            data: vec![subscription()],
        })
    }
    fn podcast_subscription(&self, _id: &str) -> HostResult<Vec<PodcastSubscription>> {
        Ok(vec![subscription()])
    }
    fn podcast_episodes(&self, _id: &str, o: i32, l: i32) -> HostResult<Page<PodcastEpisode>> {
        Ok(Page {
            offset: o,
            limit: l,
            total: 1,
            data: vec![episode()],
        })
    }
    fn podcast_episode(&self, _id: &str, _index: i32) -> HostResult<Vec<PodcastEpisode>> {
        Ok(vec![episode()])
    }
    fn podcast_artwork(&self, _id: &str) -> HostResult<String> {
        Ok(String::new())
    }
}

impl SystemHost for FixtureProviders {
    fn close_musicbee(&self) -> HostResult<()> {
        Ok(())
    }
    fn plugin_version(&self) -> HostResult<String> {
        Ok("1.4.0".into())
    }
    fn set_background_task_message(&self, _message: &str) -> HostResult<()> {
        Ok(())
    }
}
