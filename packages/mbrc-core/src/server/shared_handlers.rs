//! What the V4 and V6 handlers both serve, kept apart from either so neither
//! imports the other: the flat browse lists' cache keys, the rows built from
//! the tag index's counts, and the output switch.

use crate::protocol::messages::{ArtistData, GenreData, OutputDevices};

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
