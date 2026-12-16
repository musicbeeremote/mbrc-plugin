//! Maps a MusicBee notification to the V6 event frames a subscriber receives.
//!
//! Parallel to [`notifications`](super::notifications), which builds the V4
//! frames; both are fed from the SAME cache snapshot per notification, so the
//! write side still queries MusicBee once.
//!
//! The player events are the three MusicBee actually notifies -
//! `play_state_changed`, `volume_changed`, `mute_changed` - the same live set as
//! V4. Track / now-playing / library events arrive with their own
//! later domains.
//!
//! `StopAfterCurrentChanged` is the exception: it refreshes the cache but
//! broadcasts nothing here, because the poll in [`monitor`](super::monitor) is
//! the only thing that also sees MusicBee clear the mode silently once it has
//! fired, and one event is better served by one source.

use serde_json::json;

use super::commands_v6::spelling::V6Name;
use super::commands_v6::track;
use crate::ffi::types::NotificationType;
use crate::nowplaying::NowPlaying;
use crate::protocol::messages::status;

/// Builds the V6 event frames for `ntype` from a cache snapshot.
///
/// Empty means there is nothing to send. Pure - no FFI - so it is unit-tested
/// against a `NowPlaying` literal, and an event carries only a marker or a light
/// summary: the client re-queries for the full typed state.
pub fn build(ntype: NotificationType, snap: &NowPlaying) -> Vec<String> {
    match ntype {
        NotificationType::PlayStateChanged => vec![
            crate::server::commands_v6::Event::PlayStateChanged
                .frame(json!({ "play_state": snap.player.play_state.v6_name() })),
        ],
        NotificationType::VolumeLevelChanged => {
            vec![
                crate::server::commands_v6::Event::VolumeChanged
                    .frame(json!({ "volume": snap.player.volume })),
            ]
        }
        NotificationType::VolumeMuteChanged => {
            vec![
                crate::server::commands_v6::Event::MuteChanged
                    .frame(json!({ "muted": snap.player.mute })),
            ]
        }
        NotificationType::TrackChanged => {
            vec![crate::server::commands_v6::Event::NowPlayingChanged.frame(
                super::commands_v6::to_json(&TrackChanged::of(&snap.track_info)),
            )]
        }
        // Lyrics load asynchronously; re-querying does the synced fetch + parse.
        NotificationType::NowPlayingLyricsReady => {
            vec![crate::server::commands_v6::Event::NowPlayingLyricsChanged.frame(json!({}))]
        }
        NotificationType::NowPlayingListChanged => {
            vec![crate::server::commands_v6::Event::NowPlayingListChanged.frame(json!({}))]
        }
        // A stream's artwork arrives after the track changes, so this is the
        // only signal that `cover_hash` now has something to say.
        NotificationType::NowPlayingArtworkReady if snap.cover.status == status::OK => {
            vec![crate::server::commands_v6::Event::NowPlayingCoverChanged.frame(json!({}))]
        }
        // `library_changed` and `cover_cache_changed` are emitted imperatively,
        // from the dispatch and reconcile paths, which own the `Arc<Core>`.
        NotificationType::NowPlayingArtworkReady
        | NotificationType::FileAddedToLibrary
        | NotificationType::TagsChanged
        | NotificationType::RatingChanged
        | NotificationType::FileDeleted
        | NotificationType::InboxChanged
        | NotificationType::LibrarySwitched
        | NotificationType::StopAfterCurrentChanged
        | NotificationType::ShuffleChanged
        | NotificationType::RepeatChanged => Vec::new(),
    }
}

/// The `now_playing_changed` summary: enough to draw at once, named as on the track.
#[derive(serde::Serialize)]
struct TrackChanged<'a> {
    artist: Vec<String>,
    artist_display: &'a str,
    title: &'a str,
    album: &'a str,
    src: &'a str,
}

impl<'a> TrackChanged<'a> {
    fn of(info: &'a crate::protocol::messages::TrackInfo) -> Self {
        Self {
            artist: track::artists(&info.multi_artist, &info.artist, track::Credits::Lead).0,
            artist_display: &info.artist,
            title: &info.title,
            album: &info.album,
            src: &info.path,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::messages::{Cover, PlayState, PlayerState};
    use serde_json::Value;

    fn snap(player: PlayerState) -> NowPlaying {
        NowPlaying {
            player,
            ..Default::default()
        }
    }

    fn one(frames: &[String]) -> Value {
        assert_eq!(frames.len(), 1, "expected exactly one event frame");
        serde_json::from_str(&frames[0]).unwrap()
    }

    /// MusicBee clears stop-after-current when it fires and says nothing, so the
    /// poll owns the event. Emitting it here as well would put two sources a
    /// second apart on the same name.
    #[test]
    fn the_stop_after_current_notification_broadcasts_nothing_itself() {
        let frames = build(
            NotificationType::StopAfterCurrentChanged,
            &snap(PlayerState {
                stop_after_current: true,
                ..Default::default()
            }),
        );
        assert!(frames.is_empty());
    }

    #[test]
    fn play_state_event_is_typed_string() {
        let frames = build(
            NotificationType::PlayStateChanged,
            &snap(PlayerState {
                play_state: PlayState::Paused,
                ..Default::default()
            }),
        );
        let v = one(&frames);
        assert_eq!(v["kind"], "event");
        assert_eq!(v["event"], "play_state_changed");
        assert_eq!(v["data"]["play_state"], "paused");
    }

    #[test]
    fn volume_and_mute_events_are_typed() {
        let s = snap(PlayerState {
            volume: 33,
            mute: true,
            ..Default::default()
        });
        let vol = one(&build(NotificationType::VolumeLevelChanged, &s));
        assert_eq!(vol["event"], "volume_changed");
        assert_eq!(vol["data"]["volume"], 33); // int, not stringified

        let mute = one(&build(NotificationType::VolumeMuteChanged, &s));
        assert_eq!(mute["event"], "mute_changed");
        assert_eq!(mute["data"]["muted"], true);
    }

    #[test]
    fn track_changed_emits_now_playing_summary() {
        use crate::protocol::messages::TrackInfo;
        let s = NowPlaying {
            track_info: TrackInfo {
                artist: "A feat. B".into(),
                multi_artist: "A\0B".into(),
                title: "T".into(),
                album: "Al".into(),
                path: "p.mp3".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let v = one(&build(NotificationType::TrackChanged, &s));
        assert_eq!(v["event"], "now_playing_changed");
        assert_eq!(v["data"]["artist"], json!(["A", "B"]));
        assert_eq!(v["data"]["artist_display"], "A feat. B");
        assert_eq!(v["data"]["title"], "T");
        assert_eq!(v["data"]["src"], "p.mp3");
    }

    #[test]
    fn lyrics_ready_emits_marker() {
        let s = NowPlaying::default();
        let v = one(&build(NotificationType::NowPlayingLyricsReady, &s));
        assert_eq!(v["event"], "now_playing_lyrics_changed");
    }

    #[test]
    fn list_changed_emits_marker() {
        let s = NowPlaying::default();
        let v = one(&build(NotificationType::NowPlayingListChanged, &s));
        assert_eq!(v["event"], "now_playing_list_changed");
    }

    #[test]
    fn still_silent_notifications_emit_nothing() {
        // FileAdded/LibrarySwitched emit `library_changed` imperatively from the
        // dispatch path, not from this pure builder.
        let s = NowPlaying::default();
        assert!(build(NotificationType::FileAddedToLibrary, &s).is_empty());
        assert!(build(NotificationType::LibrarySwitched, &s).is_empty());
    }

    #[test]
    fn artwork_ready_with_artwork_emits_marker() {
        let s = NowPlaying {
            cover: Cover {
                status: 200,
                cover: "aGk=".into(),
            },
            ..Default::default()
        };
        let v = one(&build(NotificationType::NowPlayingArtworkReady, &s));
        assert_eq!(v["event"], "now_playing_cover_changed");
    }

    #[test]
    fn artwork_ready_without_artwork_emits_nothing() {
        let s = NowPlaying::default();
        assert!(build(NotificationType::NowPlayingArtworkReady, &s).is_empty());
    }
}
