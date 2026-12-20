//! V6 op -> [`Action`] map.

use super::{Action, Capability};

/// The action a V6 request performs. `None` for an op the map does not know.
pub fn action(op: &str) -> Option<Action> {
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
        | "now_playing_list_play_match" => change(Playback),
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
        | "library_folder"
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

#[cfg(test)]
mod tests {
    use super::Action;
    use crate::protocol::messages::QueueType;
    use crate::server::commands_v6::{Request, capabilities};
    use crate::server::permissions::Role;
    use serde_json::{Value, json};

    fn action(op: &str, data: &Value) -> Option<Action> {
        Request::parse(op, data).ok()?.action()
    }

    #[test]
    fn every_advertised_op_has_a_permission_or_a_dedicated_power_handler() {
        let caps = capabilities();
        let data = json!({"mode":"last", "srcs":["a"], "source":"audiobooks", "id":"p", "index":0, "folder_id":"f", "version":"v", "scope":"direct"});
        for op in caps["ops"].as_array().unwrap() {
            let op = op.as_str().unwrap();
            let request = match op {
                "playlist_play" => json!({"playlist_id":"p"}),
                "library_play_all" => json!({}),
                _ => data.clone(),
            };
            assert!(
                action(op, &request).is_some() || crate::power::OPS.contains(&op),
                "{op}"
            );
        }
    }

    #[test]
    fn setting_a_timer_is_never_a_read_only_operation() {
        assert_eq!(super::action("system_set_auto_shutdown"), None);
    }

    #[test]
    fn an_unknown_op_is_not_mapped() {
        assert_eq!(action("player_self_destruct", &json!({})), None);
    }

    #[test]
    fn the_queue_mode_decides_the_capability() {
        let q = |mode| action("now_playing_queue", &json!({ "srcs": ["a"], "mode": mode }));
        assert_eq!(q("last"), Some(Action::queue(QueueType::Last, Some(1))));
        assert_eq!(q("next"), Some(Action::queue(QueueType::Next, Some(1))));
        assert_eq!(q("now"), Some(Action::queue(QueueType::PlayNow, Some(1))));
        assert_eq!(
            q("add_all"),
            Some(Action::queue(QueueType::AddAndPlay, Some(1)))
        );
    }

    #[test]
    fn scope_queue_permissions_use_the_parsed_placement() {
        for op in ["library_queue", "library_folder_queue", "media_queue"] {
            for (name, mode) in [
                ("last", QueueType::Last),
                ("next", QueueType::Next),
                ("now", QueueType::PlayNow),
                ("add_all", QueueType::AddAndPlay),
            ] {
                assert_eq!(
                    action(
                        op,
                        &json!({"mode":name,"source":"audiobooks","folder_id":"f","scope":"direct","version":"v"})
                    ),
                    Some(Action::queue(mode, None))
                );
            }
        }
    }

    #[test]
    fn malformed_modes_fail_before_authorization() {
        for op in [
            "now_playing_queue",
            "library_queue",
            "library_folder_queue",
            "media_queue",
            "podcast_episode_play",
        ] {
            for data in [json!({}), json!({"mode":"bad"}), json!({"mode":3})] {
                let error = Request::parse(op, &data).err().unwrap();
                assert_eq!(error.field.as_deref(), Some("mode"));
            }
        }
    }

    #[test]
    fn a_guest_may_append_one_path_or_one_episode_and_nothing_wider() {
        let guest = |op, data| Role::Guest.permits(&action(op, &data).unwrap());
        assert!(guest(
            "now_playing_queue",
            json!({ "srcs": ["a"], "mode": "last" })
        ));
        assert!(guest(
            "podcast_episode_play",
            json!({ "id": "p", "index": 0, "mode": "last" })
        ));
        assert!(!guest(
            "now_playing_queue",
            json!({ "srcs": ["a", "b"], "mode": "last" })
        ));
        assert!(action("now_playing_queue", &json!({ "mode": "last" })).is_none());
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
        assert!(!guest("playlist_play", json!({ "playlist_id": "p" })));
    }
}
