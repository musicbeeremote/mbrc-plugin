use std::collections::HashSet;

use serde_json::Value;

use crate::media::{MediaLibrary, MediaSource};
use crate::metadata_cache::MetadataCache;
use crate::providers::prelude::*;

fn is_slash(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Whether `path` is a URL for something other than a file, such as a radio stream.
fn is_non_file_url(path: &str) -> bool {
    path.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.chars().all(|c| c.is_ascii_alphanumeric())
            && !scheme.eq_ignore_ascii_case("file")
    })
}

/// The path with `.` and `..` resolved and each part as Windows would match it.
///
/// Windows ignores case and trailing dots and spaces, so `WINDOWS. \a` is the Windows
/// folder. `..` stops at the root, as it does on disk.
fn resolved(segments: &[&str]) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for segment in segments {
        match *segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => {
                let part = part.trim_end_matches(['.', ' ']);
                if !part.is_empty() {
                    parts.push(part.to_ascii_lowercase());
                }
            }
        }
    }
    parts
}

/// A share that exposes the machine rather than files someone chose to share.
fn is_system_share(share: &str) -> bool {
    matches!(share, "admin$" | "ipc$" | "print$" | "pipe" | "mailslot")
        || (share.len() == 2 && share.ends_with('$'))
}

/// A device name, which Windows reserves in every folder and with any extension.
fn is_reserved_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || numbered("com")
        || numbered("lpt")
}

/// Whether a path names a Windows system location rather than a file of the user's.
pub(crate) fn is_system_path(path: &str) -> bool {
    let path = path.trim_start();
    if is_non_file_url(path) {
        return false;
    }
    let (rest, mut network) = match path.get(..5) {
        Some(scheme) if scheme.eq_ignore_ascii_case("file:") => {
            let rest = &path[5..];
            let slashes = rest.len() - rest.trim_start_matches(is_slash).len();
            (rest, slashes >= 2 && slashes != 3)
        }
        _ => (
            path,
            path.starts_with(r"\??\") || path.chars().take(2).all(is_slash) && path.len() >= 2,
        ),
    };
    let segments: Vec<&str> = rest.split(is_slash).filter(|s| !s.is_empty()).collect();
    let mut tail = segments.as_slice();

    if network && matches!(tail.first(), Some(&"?" | &"??" | &".")) {
        let device = tail.get(1).copied().unwrap_or_default();
        if device.eq_ignore_ascii_case("unc") {
            tail = &tail[2..];
        } else if device.len() == 2 && device.ends_with(':') {
            tail = &tail[1..];
            network = false;
        } else {
            return true;
        }
    }

    let parts = if network {
        resolved(tail.get(1..).unwrap_or_default())
    } else {
        resolved(tail)
    };
    let mut after_root = parts.as_slice();
    if network {
        if parts.first().is_some_and(|share| is_system_share(share)) {
            return true;
        }
    } else if parts
        .first()
        .is_some_and(|part| part.len() == 2 && part.ends_with(':'))
    {
        after_root = &parts[1..];
    }
    if after_root
        .first()
        .is_some_and(|part| part == "windows" || part.starts_with("window~"))
    {
        return true;
    }
    after_root.iter().any(|part| {
        part.contains(':')
            || is_reserved_name(part)
            || part == "$recycle.bin"
            || part == "system volume information"
    })
}

pub(crate) fn allows_playlist(path: &str, p: &dyn Providers) -> bool {
    !path.is_empty()
        && !is_system_path(path)
        && p.playlists()
            .is_ok_and(|lists| lists.iter().any(|list| list.url == path))
}

pub(crate) fn first_refused<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
) -> Option<&'a str> {
    let paths: Vec<_> = paths.into_iter().collect();
    if paths.is_empty() {
        return None;
    }
    if let Some(system) = paths
        .iter()
        .find(|path| path.is_empty() || is_system_path(path))
    {
        return Some(system);
    }
    let mut missing: HashSet<_> = paths.iter().copied().collect();
    if let Some(live) = cache.and_then(|cache| cache.indexed_tracks(&paths)) {
        for path in live {
            missing.remove(path);
        }
    } else {
        for path in p.track_paths().unwrap_or_default() {
            missing.remove(path.as_str());
        }
    }
    if missing.is_empty() {
        return None;
    }
    let uncached = MediaLibrary::default();
    let media = cache.map_or(&uncached, MetadataCache::media);
    for source in MediaSource::ALL {
        if let Ok(listing) = media.membership_paths(p, source) {
            for path in listing.iter() {
                missing.remove(path.as_str());
                if missing.is_empty() {
                    return None;
                }
            }
        }
    }
    for queued in p.now_playing_list_paths().unwrap_or_default() {
        missing.remove(queued.as_str());
        if missing.is_empty() {
            return None;
        }
    }
    paths.into_iter().find(|path| missing.contains(path))
}

pub(crate) fn named_paths(data: &Value) -> Vec<(&'static str, &str)> {
    let mut named: Vec<(&'static str, &str)> = ["src", "play"]
        .into_iter()
        .filter_map(|field| Some((field, data.get(field)?.as_str()?)))
        .filter(|(field, path)| *field != "play" || !path.is_empty())
        .collect();
    if let Some(srcs) = data.get("srcs").and_then(Value::as_array) {
        named.extend(srcs.iter().filter_map(Value::as_str).map(|p| ("srcs", p)));
    }
    named
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::providers::MockProviders;

    #[test]
    fn ordinary_music_paths_are_not_system_paths() {
        for path in [
            r"C:\Music\a.mp3",
            "C:/Users/me/Music/a.flac",
            r"D:\Windows Music\a.mp3",
            r"D:\Windowsill\a.mp3",
            r"E:\Console Games\Conan.mp3",
            r"\\nas\music\a.mp3",
            r"\\nas\music$\a.mp3",
            r"\\?\UNC\nas\music\a.mp3",
            r"\\?\C:\Music\a.mp3",
            "file:///C:/Music/a.mp3",
            "a.mp3",
            "",
            "http://radio.example:8000/stream",
            "playlist://x",
            r"C:\Music\Nullsleep - COMA.mp3",
        ] {
            assert!(!is_system_path(path), "{path}");
        }
    }

    #[test]
    fn device_paths_are_system_paths() {
        for path in [
            r"\\.\pipe\x",
            r"\\.\PhysicalDrive0",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\a",
            r"\\?\Volume{1234}\a.mp3",
            r"\??\pipe\x",
            "//./pipe/x",
        ] {
            assert!(is_system_path(path), "{path}");
        }
    }

    #[test]
    fn machine_shares_are_system_paths_on_any_server() {
        for path in [
            r"\\nas\c$\a.mp3",
            r"\\localhost\C$\Users\a.mp3",
            r"\\127.0.0.1\ADMIN$\a",
            r"\\nas\IPC$",
            r"\\nas\pipe\x",
            r"\\nas\music\..\c$\a.mp3",
            r"\\?\UNC\nas\admin$\a",
            "file://nas/c$/a.mp3",
        ] {
            assert!(is_system_path(path), "{path}");
        }
    }

    #[test]
    fn reserved_names_and_data_streams_are_system_paths() {
        for path in [
            "CON",
            r"C:\Music\nul",
            r"C:\Music\NUL.mp3",
            r"C:\Music\com1.flac",
            r"\\nas\music\LPT9.txt",
            r"C:\Music\a.mp3:hidden",
            r"C:\Music\a.mp3::$DATA",
            r"C:\$Recycle.Bin\a.mp3",
            r"C:\System Volume Information\a",
        ] {
            assert!(is_system_path(path), "{path}");
        }
    }

    #[test]
    fn every_way_of_naming_the_windows_folder_is_a_system_path() {
        for path in [
            r"C:\Windows\win.ini",
            "c:/windows/win.ini",
            r"C:\Music\..\Windows\win.ini",
            r"C:\..\..\Windows\win.ini",
            r"C:\.\WINDOWS.\win.ini",
            r"C:\WINDOW~1\win.ini",
            r"\\?\C:\Windows\win.ini",
            "file:///C:/Windows/win.ini",
            r"\Windows\win.ini",
        ] {
            assert!(is_system_path(path), "{path}");
        }
    }

    /// A known server opens no exception for its machine shares.
    #[test]
    fn a_known_server_does_not_excuse_a_system_share() {
        let host = MockProviders {
            track_paths: vec![r"\\nas\music\a.mp3".into()],
            ..Default::default()
        };
        let share = r"\\nas\c$\a.mp3";
        assert_eq!(first_refused([share], &host, None), Some(share));
    }

    #[test]
    fn only_exact_library_and_queue_tracks_are_allowed() {
        let local = r"C:\Music\a.mp3";
        let nas = r"\\nas\music\a.mp3";
        let host = MockProviders {
            track_paths: vec![local.into(), nas.into()],
            now_playing_list_paths: vec!["queued.mp3".into()],
            ..Default::default()
        };
        assert_eq!(first_refused([local, "queued.mp3", nas], &host, None), None);
        for other in [
            r"C:\Music\b.mp3",
            r"C:\Music\..\b.mp3",
            r"\\nas\music\b.mp3",
            r"\\nas\other\a.mp3",
            "other.mp3",
            "file:///C:/Music/a.mp3",
            "",
        ] {
            assert_eq!(first_refused([local, other, nas], &host, None), Some(other));
        }
    }

    #[test]
    fn queue_only_access_tracks_current_membership_even_with_a_warm_library() {
        let path = r"\\nas\incoming\single.mp3";
        let mut host = MockProviders::default();
        let known = indexed(&host);
        assert_eq!(lookup(path, &host, &known).0, Some(path));
        host.now_playing_list_paths.push(path.into());
        assert_eq!(lookup(path, &host, &known), (None, 1));
        assert!(
            dispatch(
                "now_playing_queue",
                &json!({"srcs":[path],"mode":"last"}),
                &host
            )
            .is_ok()
        );
        host.now_playing_list_paths.clear();
        assert_eq!(lookup(path, &host, &known), (Some(path), 1));
    }

    #[test]
    fn mixed_queue_requests_require_every_track_before_any_edit() {
        let library = r"C:\Music\a.mp3";
        let queued = r"C:\Downloads\b.mp3";
        let other = r"C:\Downloads\c.mp3";
        let host = MockProviders {
            track_paths: vec![library.into()],
            now_playing_list_paths: vec![queued.into()],
            ..Default::default()
        };
        let request = json!({"srcs":[library, queued, other], "mode":"last"});
        let error = dispatch("now_playing_queue", &request, &host).unwrap_err();
        assert_eq!(error.field.as_deref(), Some("srcs"));
        assert!(
            !host
                .recorded()
                .iter()
                .any(|call| call.starts_with("queue("))
        );
        let allowed = json!({"srcs":[library, queued], "mode":"last"});
        assert!(dispatch("now_playing_queue", &allowed, &host).is_ok());
    }

    #[test]
    fn track_membership_does_not_authorize_playlist_operations() {
        let path = r"C:\Music\song.mp3";
        let host = MockProviders {
            track_paths: vec![path.into()],
            ..Default::default()
        };
        let error = dispatch("playlist_delete", &json!({"playlist_id":path}), &host).unwrap_err();
        assert_eq!(error.field.as_deref(), Some("playlist_id"));
        assert_eq!(host.recorded(), ["playlists"]);
    }

    fn lookup<'a>(
        path: &'a str,
        host: &MockProviders,
        known: &MetadataCache,
    ) -> (Option<&'a str>, usize) {
        let before = host.recorded().len();
        let answer = first_refused([path], host, Some(known));
        (answer, host.recorded().len() - before)
    }

    fn indexed(host: &MockProviders) -> crate::test_dir::InTestDir<MetadataCache> {
        let dir = crate::test_dir::TestDir::new("guard-index");
        let cache = MetadataCache::new(crate::store::Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        crate::server::commands::library::build_track_index(&cache, host);
        dir.holding(cache)
    }

    #[test]
    fn indexed_tracks_avoid_host_walks_and_pending_deletions_recheck_musicbee() {
        let path = r"\\nas\music\a.mp3";
        let mut host = MockProviders {
            track_paths: vec![path.into()],
            ..Default::default()
        };
        let cache = indexed(&host);
        assert_eq!(lookup(path, &host, &cache), (None, 0));
        let old = cache.membership_revision();
        host.track_paths.clear();
        cache.membership_changed();
        cache.publish_listing(old, &[path.into()], &[]);
        assert_eq!(lookup(path, &host, &cache).0, Some(path));
        crate::server::commands::library::build_track_index(&cache, &host);
        assert_eq!(lookup(path, &host, &cache), (Some(path), 1));
    }

    #[test]
    fn disabled_storage_checks_musicbee_without_a_second_permanent_index() {
        let host = MockProviders {
            track_paths: vec!["song".into()],
            ..Default::default()
        };
        let cache = MetadataCache::new(crate::store::Db::disabled());
        cache.reconcile(&[], 1);
        crate::server::commands::library::build_track_index(&cache, &host);
        assert_eq!(lookup("song", &host, &cache), (None, 1));
        assert_eq!(lookup("unknown", &host, &cache).0, Some("unknown"));
    }

    #[test]
    fn a_switch_does_not_authorize_the_previous_library_before_the_new_scan() {
        let mut host = MockProviders {
            track_paths: vec!["old".into()],
            ..Default::default()
        };
        let cache = indexed(&host);
        cache.invalidate();
        host.track_paths = vec!["new".into()];
        assert_eq!(lookup("old", &host, &cache).0, Some("old"));
        cache.reconcile(&[], 2);
        assert_eq!(lookup("old", &host, &cache).0, Some("old"));
        assert_eq!(lookup("new", &host, &cache).0, None);
    }

    #[test]
    fn a_repeated_miss_rechecks_only_the_queue() {
        let host = MockProviders::default();
        let known = indexed(&host);
        let evil = r"\\attacker\share\a.mp3";
        let (answer, walked) = lookup(evil, &host, &known);
        assert_eq!(answer, Some(evil));
        assert!(walked > 0, "the first lookup asks the host");
        assert_eq!(lookup(evil, &host, &known), (Some(evil), 1));
    }

    #[test]
    fn named_paths_reads_each_field_and_ignores_other_shapes() {
        let data = json!({
            "src": "a", "play": "c", "playlist_id": "d",
            "srcs": ["e", 5, "f"], "query": r"\\not\a\path",
        });
        let named = named_paths(&data);
        let fields: Vec<_> = named.iter().map(|(_, path)| *path).collect();
        assert_eq!(fields, ["a", "c", "e", "f"]);
        assert!(named_paths(&json!({"play": true, "srcs": "x"})).is_empty());
    }

    fn dispatch(
        op: &str,
        data: &Value,
        host: &MockProviders,
    ) -> crate::server::commands_v6::OpResult {
        use crate::server::commands_v6;
        commands_v6::dispatch(op, data, &commands_v6::Ctx::new(host)).expect("a known op")
    }

    /// Each op the guard exists for, refused before the host is handed the path.
    #[test]
    fn v6_ops_refuse_an_unknown_server_and_name_the_field() {
        let evil = r"\\attacker\share\a.mp3";
        for (op, data, field) in [
            (
                "now_playing_queue",
                json!({"srcs": [evil], "mode": "last"}),
                "srcs",
            ),
            (
                "now_playing_queue",
                json!({"srcs": ["a.mp3"], "play": evil}),
                "play",
            ),
            ("track_get", json!({"src": evil}), "src"),
            (
                "playlist_tracks",
                json!({"playlist_id": evil}),
                "playlist_id",
            ),
            (
                "playlist_delete",
                json!({"playlist_id": evil}),
                "playlist_id",
            ),
        ] {
            let host = MockProviders {
                track_paths: vec!["a.mp3".into()],
                ..Default::default()
            };
            let refused = dispatch(op, &data, &host).expect_err(op);
            assert_eq!(refused.code, mbrc_wire::v6::ErrorCode::InvalidField, "{op}");
            assert_eq!(refused.field.as_deref(), Some(field), "{op}");
        }
    }

    #[test]
    fn a_nas_library_keeps_queueing_its_own_files() {
        let host = MockProviders {
            track_paths: vec![r"\\nas\music\a.mp3".into()],
            ..Default::default()
        };
        let data = json!({"srcs": [r"\\nas\music\a.mp3"], "mode": "last"});
        assert!(dispatch("now_playing_queue", &data, &host).is_ok());
    }

    proptest::proptest! {
        #[test]
        fn any_path_is_judged_without_panicking(path in "(?s).{0,60}") {

            let _ = is_system_path(&path);
        }
    }
}
