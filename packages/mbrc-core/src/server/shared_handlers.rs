//! What the V4 and V6 handlers both serve, kept apart from either so neither
//! imports the other: the flat browse lists' cache keys, the rows built from
//! the tag index's counts, and the output switch.

use crate::protocol::messages::{ArtistData, GenreData, OutputDevices, ShuffleMode};

pub(crate) fn apply_shuffle(
    p: &dyn crate::providers::Providers,
    mode: ShuffleMode,
) -> crate::providers::HostResult<()> {
    match mode {
        ShuffleMode::Off => {
            p.set_shuffle(false)?;
            p.set_auto_dj(false)?;
        }
        ShuffleMode::Shuffle => {
            p.set_auto_dj(false)?;
            p.set_shuffle(true)?;
        }
        ShuffleMode::AutoDj => {
            p.set_shuffle(true)?;
            p.set_auto_dj(true)?;
        }
    }
    Ok(())
}

/// Metadata-cache key for the flat genre list.
///
/// Shared by the handler, the eager prewarm and the V6 library domain, so the
/// three cannot drift or store the same list twice. Tracks has no key here: it
/// is the one list large enough to OOM the 32-bit core as a blob, so it lives in
/// the ordinal index instead.
pub(crate) const KEY_BROWSE_GENRES: &str = "browse_genres";
/// Metadata-cache key for the flat album list. See [`KEY_BROWSE_GENRES`].
pub(crate) const KEY_BROWSE_ALBUMS: &str = "browse_albums";
pub(crate) fn key_browse_artists(album_artists: bool) -> String {
    format!("browse_artists:aa={album_artists}")
}

/// Genres counted from the cached tags, in the shape the host's lookup returns.
pub(crate) fn genre_data(counts: Vec<(String, u32)>) -> Vec<GenreData> {
    counts
        .into_iter()
        .map(|(genre, count)| GenreData {
            genre,
            count: i32::try_from(count).unwrap_or(i32::MAX),
        })
        .collect()
}

/// A genre's artists counted from the cached tags, in the host's shape.
pub(crate) fn artist_data(counts: Vec<(String, u32)>) -> Vec<ArtistData> {
    counts
        .into_iter()
        .map(|(artist, count)| ArtistData {
            artist,
            count: i32::try_from(count).unwrap_or(i32::MAX),
        })
        .collect()
}

/// Switches the output to `device` and reads the devices back.
///
/// MusicBee re-opens the audio device on every switch, which took over 800ms
/// in a measured run, so a switch to the device already active
/// is answered without asking. An empty name only reads.
///
/// # Errors
/// A provider call failed.
pub(crate) fn switch_output_to(
    p: &dyn crate::providers::Providers,
    device: &str,
) -> Result<OutputDevices, String> {
    let devices = p.output_devices()?;
    if device.is_empty() || device == devices.active {
        return Ok(devices);
    }
    p.switch_output(device)?;
    p.output_devices().map_err(String::from)
}

/// The playing track's index in the now-playing list, when the host can say.
pub(crate) fn playing_index(p: &dyn crate::providers::Providers) -> Option<i32> {
    p.now_playing_list_ordered(0, 1)
        .ok()?
        .data
        .first()
        .map(|track| track.index)
}

/// The host moves that land each of `moves` (`(from, to)`, `to` the slot it
/// ends in) without handing MusicBee the playing track's index.
///
/// MusicBee takes a moved track for the playing one when its move call names
/// the playing index, which a track landing right after the playing one always
/// does; Next then skips it. Such a move lands one slot further, and the track
/// it passed moves back below it, so the list ends the same.
pub(crate) fn moves_around_playing(
    moves: &[(i32, i32)],
    playing: Option<i32>,
    len: i32,
) -> Vec<(i32, i32)> {
    let mut out = Vec::with_capacity(moves.len());
    let mut playing = playing;
    for &(from, to) in moves {
        let host_index = if from > to { to - 1 } else { to };
        if playing == Some(host_index) && to + 1 < len {
            if from != to + 1 {
                out.push((from, to + 1));
            }
            out.push((to, to + 1));
        } else {
            out.push((from, to));
        }
        playing = playing.map(|p| after_move(p, from, to));
    }
    out
}

/// Where the slot `at` ends up once the track at `from` moves to slot `to`.
fn after_move(at: i32, from: i32, to: i32) -> i32 {
    if at == from {
        to
    } else if from < at && to >= at {
        at - 1
    } else if from > at && to <= at {
        at + 1
    } else {
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list `moves` leave, applied one at a time as MusicBee does.
    fn applied(len: i32, moves: &[(i32, i32)]) -> Vec<i32> {
        let mut list: Vec<i32> = (0..len).collect();
        for &(from, to) in moves {
            let item = list.remove(from as usize);
            list.insert(to as usize, item);
        }
        list
    }

    /// The index MusicBee's move call receives for `(from, to)`.
    fn host_index(from: i32, to: i32) -> i32 {
        if from > to { to - 1 } else { to }
    }

    #[test]
    fn a_track_moved_up_to_play_next_never_names_the_playing_index() {
        let moves = moves_around_playing(&[(8, 3)], Some(2), 9);
        assert_eq!(applied(9, &moves), applied(9, &[(8, 3)]));
        assert!(
            moves.iter().all(|&(f, t)| host_index(f, t) != 2),
            "{moves:?}"
        );
    }

    #[test]
    fn a_track_moved_down_to_play_next_never_names_the_playing_index() {
        let moves = moves_around_playing(&[(0, 5)], Some(5), 9);
        assert_eq!(applied(9, &moves), applied(9, &[(0, 5)]));
        let mut playing = 5;
        for &(f, t) in &moves {
            assert_ne!(host_index(f, t), playing, "{moves:?}");
            playing = after_move(playing, f, t);
        }
    }

    #[test]
    fn a_move_elsewhere_is_left_alone() {
        assert_eq!(moves_around_playing(&[(8, 5)], Some(2), 9), [(8, 5)]);
        assert_eq!(moves_around_playing(&[(0, 3)], Some(5), 9), [(0, 3)]);
        assert_eq!(moves_around_playing(&[(8, 3)], None, 9), [(8, 3)]);
    }

    #[test]
    fn with_nothing_after_the_playing_track_the_move_stays_as_asked() {
        assert_eq!(moves_around_playing(&[(0, 8)], Some(8), 9), [(0, 8)]);
    }

    #[test]
    fn the_playing_index_is_followed_across_several_moves() {
        let asked = [(7, 3), (8, 4)];
        let moves = moves_around_playing(&asked, Some(2), 9);
        assert_eq!(applied(9, &moves), applied(9, &asked));
        let mut playing = 2;
        for &(f, t) in &moves {
            assert_ne!(host_index(f, t), playing, "{moves:?}");
            playing = after_move(playing, f, t);
        }
    }
}
