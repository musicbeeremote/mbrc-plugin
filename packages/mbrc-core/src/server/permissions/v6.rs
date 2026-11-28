//! V6 op -> [`Action`] map.

use serde_json::Value;

use super::{Action, Capability};
use crate::protocol::messages::QueueType;
use crate::server::commands_v6::nowplaying_list::parse_queue_type;

/// The action a V6 request performs. `None` for an op the map does not know.
pub fn action(op: &str, data: &Value) -> Option<Action> {
    use Capability::*;
    let change = Action::Change;
    Some(match op {
        "player_play"
        | "player_pause"
        | "player_play_pause"
        | "player_stop"
        | "player_next"
        | "player_previous"
        | "now_playing_seek"
        | "now_playing_list_play"
        | "now_playing_list_search" => change(Playback),
        "now_playing_queue" => queueing(
            data,
            data.get("paths").and_then(Value::as_array).map(Vec::len),
        ),
        "library_queue" | "media_queue" => queueing(data, None),
        "podcast_episode_play" => queueing(data, Some(1)),
        "library_play_all" | "playlist_play" => change(QueueReplace),
        "now_playing_list_remove" | "now_playing_list_move" | "now_playing_list_clear" => {
            change(QueueEdit)
        }
        "player_set_volume" | "player_set_mute" => change(Volume),
        "player_set_shuffle"
        | "player_set_repeat"
        | "player_set_stop_after_current"
        | "player_set_scrobbling" => change(Modes),
        "now_playing_set_rating" | "now_playing_set_lfm" | "now_playing_set_tag" => {
            change(LibraryEdit)
        }
        "playlist_create"
        | "playlist_delete"
        | "playlist_add_tracks"
        | "playlist_remove_tracks"
        | "playlist_move_tracks"
        | "playlist_set_tracks" => change(PlaylistEdit),
        "player_set_output" => change(Output),
        // `Power::handle` checks cancel and the three power actions against the
        // device permission, and asks this gate about a stop timer it cancels.
        "system_set_auto_shutdown" => match data.get("action").and_then(Value::as_str) {
            Some("close" | "sleep" | "shutdown" | "cancel") => Action::Read,
            _ => change(Playback),
        },
        "handshake"
        | "ping"
        | "pair"
        | "player_status"
        | "player_output"
        | "system_info"
        | "system_auto_shutdown"
        | "track_get"
        | "cover_get"
        | "library_genres"
        | "library_artists"
        | "library_artist_images"
        | "library_albums"
        | "library_tracks"
        | "library_radio"
        | "library_changes"
        | "playlist_list"
        | "playlist_tracks"
        | "now_playing_state"
        | "now_playing_details"
        | "now_playing_position"
        | "now_playing_lyrics"
        | "now_playing_list"
        | "podcast_subscriptions"
        | "podcast_subscription"
        | "podcast_episodes"
        | "podcast_episode"
        | "media_sources"
        | "media_albums"
        | "media_tracks"
        | "tag_fields"
        | "tag_values"
        | "now_playing_tags" => Action::Read,
        _ => return None,
    })
}

/// What a queueing request needs, `tracks` of them at most when it names a count.
///
/// One with no `mode` is [`Action::Incomplete`]: its handler refuses it as
/// `missing_field` before queueing anything, which tells the client what it
/// left out where `forbidden` would send it looking for a missing permission.
fn queueing(data: &Value, tracks: Option<usize>) -> Action {
    if data.get("mode").is_none() {
        return Action::Incomplete;
    }
    Action::queue(placement(data), tracks)
}

/// Where a queueing request puts its tracks.
///
/// A `mode` the handler would reject counts as replacing the queue, the most
/// privileged placement, so a malformed request never passes as an append.
fn placement(data: &Value) -> QueueType {
    data.get("mode")
        .and_then(Value::as_str)
        .and_then(|mode| parse_queue_type(mode).ok())
        .unwrap_or(QueueType::PlayNow)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::server::commands_v6::capabilities;
    use crate::server::permissions::Role;

    #[test]
    fn every_advertised_op_has_a_place_in_the_map() {
        let caps = capabilities();
        for op in caps["ops"].as_array().unwrap() {
            let op = op.as_str().unwrap();
            assert!(action(op, &json!({})).is_some(), "{op} has no capability");
        }
    }

    #[test]
    fn an_unknown_op_is_not_mapped() {
        assert_eq!(action("player_self_destruct", &json!({})), None);
    }

    #[test]
    fn the_queue_mode_decides_the_capability() {
        let q = |mode| {
            action(
                "now_playing_queue",
                &json!({ "paths": ["a"], "mode": mode }),
            )
        };
        assert_eq!(q("last"), Some(Action::queue(QueueType::Last, Some(1))));
        assert_eq!(q("next"), Some(Action::queue(QueueType::Next, Some(1))));
        assert_eq!(q("now"), Some(Action::queue(QueueType::PlayNow, Some(1))));
        assert_eq!(
            q("add_all"),
            Some(Action::queue(QueueType::AddAndPlay, Some(1)))
        );
    }

    #[test]
    fn a_queueing_op_without_a_mode_is_left_to_its_handler() {
        for (op, data) in [
            ("now_playing_queue", json!({ "paths": ["a"] })),
            ("library_queue", json!({ "artist": "x" })),
            ("media_queue", json!({ "source": "audiobooks" })),
            ("podcast_episode_play", json!({ "id": "p", "index": 0 })),
        ] {
            assert_eq!(action(op, &data), Some(Action::Incomplete), "{op}");
        }
        assert_eq!(
            action("now_playing_queue", &json!({ "paths": ["a"], "mode": 5 })),
            Some(Action::queue(QueueType::PlayNow, Some(1)))
        );
    }

    #[test]
    fn a_malformed_mode_counts_as_replacing_the_queue() {
        for mode in [json!("sideways"), json!(3), json!(["last"])] {
            let got = action(
                "now_playing_queue",
                &json!({ "paths": ["a"], "mode": mode }),
            );
            assert_eq!(
                got,
                Some(Action::queue(QueueType::PlayNow, Some(1))),
                "{mode}"
            );
        }
    }

    #[test]
    fn a_guest_may_append_one_path_or_one_episode_and_nothing_wider() {
        let guest = |op, data| Role::Guest.permits(&action(op, &data).unwrap());
        assert!(guest(
            "now_playing_queue",
            json!({ "paths": ["a"], "mode": "last" })
        ));
        assert!(guest(
            "podcast_episode_play",
            json!({ "id": "p", "index": 0, "mode": "last" })
        ));
        assert!(!guest(
            "now_playing_queue",
            json!({ "paths": ["a", "b"], "mode": "last" })
        ));
        assert!(!guest("now_playing_queue", json!({ "mode": "last" })));
        assert!(!guest(
            "library_queue",
            json!({ "album": "x", "mode": "last" })
        ));
        assert!(!guest(
            "media_queue",
            json!({ "source": "audiobooks", "album": "x", "mode": "last" })
        ));
        assert!(!guest(
            "podcast_episode_play",
            json!({ "id": "p", "index": 0, "mode": "now" })
        ));
        assert!(!guest("playlist_play", json!({ "url": "p" })));
    }
}
