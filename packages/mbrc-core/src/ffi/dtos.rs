//! MessagePack parameter DTOs crossing the FFI boundary (Rust -> C#).
//!
//! Field names ARE the MessagePack keys (the C# side uses a contractless
//! resolver). Every field name here must match the matching C# property name
//! in `plugin/Ffi/Generated/NativeBridgeDtos.Generated.cs`; the `schema_drift`
//! tests fail if
//! either side renames a field. Serialize with `rmp_serde::to_vec_named` so
//! these become name-keyed maps, not positional arrays.

use serde::{Deserialize, Serialize};

use crate::protocol::messages::{ExclusionStatus, LastfmStatus, QueueType, RepeatMode};

#[derive(Debug, Serialize, Deserialize)]
pub struct RatingWriteParams {
    pub path: String,
    pub value: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LfmWriteParams {
    pub path: String,
    pub status: LastfmStatus,
}

/// Single-boolean command payload: `SetMute`, `SetShuffle`, `SetScrobble`.
#[derive(Debug, Serialize, Deserialize)]
pub struct SetBoolParams {
    pub value: bool,
}

/// `SetRepeat`. `mode` is the canonical `RepeatMode` (serialized as its variant
/// name, e.g. `"None"`); C# maps it to its own `RepeatMode`.
#[derive(Debug, Serialize, Deserialize)]
pub struct SetRepeatParams {
    pub mode: RepeatMode,
}

/// Single free-form string payload: `SetRating` (digit 0-5 or empty),
/// `OutputSwitch` (device name), `PlaylistPlay` (playlist URL).
#[derive(Debug, Serialize, Deserialize)]
pub struct StringValueParams {
    pub value: String,
}

/// `SetLfmRating`. `status` is the canonical `LastfmStatus` (variant name);
/// the `"toggle"` action is resolved to a concrete status by the handler.
#[derive(Debug, Serialize, Deserialize)]
pub struct SetLfmRatingParams {
    pub status: LastfmStatus,
}

/// Single integer index: `NowPlayingListRemove`, `NowPlayingListPlay`.
#[derive(Debug, Serialize, Deserialize)]
pub struct IndexParams {
    pub index: i32,
}

/// Single integer value: `SetVolume` (0-100), `SetPosition` (milliseconds).
#[derive(Debug, Serialize, Deserialize)]
pub struct SetIntParams {
    pub value: i32,
}

/// `NowPlayingListMove`.
#[derive(Debug, Serialize, Deserialize)]
pub struct MoveParams {
    pub from: i32,
    pub to: i32,
}

/// `PlaylistCreate` query. An empty `folder` is the playlists root.
#[derive(Debug, Serialize, Deserialize)]
pub struct PlaylistCreateParams {
    pub folder: String,
    pub name: String,
    pub files: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PlaylistFilesParams {
    pub expected_kind: Option<String>,
    pub expected_paths: Option<Vec<String>>,
    pub url: String,
    pub files: Vec<String>,
}

/// Pagination payload for `NowPlayingList` / `RadioStations` queries.
#[derive(Debug, Serialize, Deserialize)]
pub struct PaginationParams {
    pub offset: i32,
    pub limit: i32,
}

/// A page of one subscription's episodes.
#[derive(Debug, Serialize, Deserialize)]
pub struct PodcastEpisodesParams {
    pub id: String,
    pub offset: i32,
    pub limit: i32,
}

/// One episode of one subscription, by its place in it.
#[derive(Debug, Serialize, Deserialize)]
pub struct PodcastEpisodeParams {
    pub id: String,
    pub index: i32,
}

/// Single-string-query payload for hierarchical navigation queries
/// (`LibraryGenreArtists`, `LibraryArtistAlbums`, `LibraryAlbumTracks`).
#[derive(Debug, Serialize, Deserialize)]
pub struct QueryParams {
    pub query: String,
}

/// `MediaPaths`: the category to list, as its `LibrarySource` flag.
#[derive(Debug, Serialize, Deserialize)]
pub struct SourceParams {
    pub source: i32,
}

/// `LibraryBrowseArtists`: album artists rather than track artists.
#[derive(Debug, Serialize, Deserialize)]
pub struct BrowseParams {
    #[serde(default)]
    pub album_artists: bool,
}

/// `NowPlayingQueue`.
///
/// `queue_type` is the canonical `QueueType` (the client's
/// `"now"`/`"next"`/`"last"`/`"add-all"` is parsed to it by the codec); `files`
/// are the URLs to enqueue; `play` is the file to start from for `AddAndPlay`
/// (empty otherwise).
#[derive(Debug, Serialize, Deserialize)]
pub struct NowPlayingQueueParams {
    pub queue_type: QueueType,
    pub files: Vec<String>,
    pub play: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct QueueExclusions {
    pub status: ExclusionStatus,
    pub paths: Vec<String>,
}

/// The payload of a library notification: the file MusicBee says changed.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct NotificationParams {
    pub path: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TagChangeParams {
    pub field: i32,
    pub value: String,
}

/// `AlbumCover` query. `client_hash` is the hash the client already cached
/// (empty = none); C# returns a 304-shaped response when it matches.
#[derive(Debug, Serialize, Deserialize)]
pub struct AlbumCoverParams {
    pub artist: String,
    pub album: String,
    #[serde(default)]
    pub client_hash: String,
}

/// A query naming one track path: `ArtworkRawForPath` (the host answers the
/// artwork's raw bytes) and `ArtworkLocationForPath` (it answers where they are).
#[derive(Debug, Serialize, Deserialize)]
pub struct PathParams {
    pub path: String,
}

/// `TagFieldNames` and `NowPlayingTags`: MusicBee field ids to read.
#[derive(Debug, Serialize, Deserialize)]
pub struct FieldsParams {
    pub fields: Vec<i32>,
}

/// `TagsForPaths`: the same fields of every path, one host call per path.
#[derive(Debug, Serialize, Deserialize)]
pub struct TagsForPathsParams {
    pub fields: Vec<i32>,
    pub paths: Vec<String>,
}

/// One file's values for the fields asked for, in the order they were asked.
///
/// For `NowPlayingTags` the path is the playing file's, empty when nothing
/// plays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathTags {
    pub path: String,
    pub values: Vec<String>,
}

/// `NowPlayingTagWrite`: set one field of the playing file, if it is `path`.
///
/// `field` is written and `read_field` read back, before and after: they
/// differ where MusicBee reads a field's individual values through another id.
#[derive(Debug, Serialize, Deserialize)]
pub struct TagWriteParams {
    pub path: String,
    pub field: i32,
    pub read_field: i32,
    pub value: String,
}

/// How a `NowPlayingTagWrite` ended, spelled in snake case across FFI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagWriteOutcome {
    Written,
    /// Another file is playing, so nothing was written.
    StaleTrack,
    /// The host refused or failed, saying why in `reason`; also any outcome
    /// this build does not know, which must not read as written.
    #[default]
    #[serde(other)]
    Failed,
}

/// What a `NowPlayingTagWrite` did.
///
/// `value` is the field read back after the commit and `previous` before the write.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagWriteResult {
    pub outcome: TagWriteOutcome,
    pub value: String,
    pub previous: String,
    pub reason: String,
}

/// Where a track's artwork is (`ArtworkLocationForPath`), as MusicBee reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtworkLocation {
    /// MusicBee's `PictureLocations` flags: 1 embedded, 2 organised copy,
    /// 4 linked to source, 8 folder thumbnail; 0 when it knows of none.
    pub location: i32,
    /// The image file's path for linked artwork; empty for embedded.
    pub url: String,
}

/// `BatchMetadata` query: the track paths to resolve to `{artist, album}` in one
/// host call (the paginated cover grid needs a display artist/album per cover).
#[derive(Debug, Serialize, Deserialize)]
pub struct BatchMetadataParams {
    pub paths: Vec<String>,
}

/// `LibraryTracksForPaths` query: one browse page's track paths.
///
/// The host reads the slice's 7 browse tags in one batch, so the core fills its
/// path-keyed tag cache for that page and never materializes the whole library.
/// One `Library_GetFileTags` per path on the C# side. Distinct from
/// `BatchMetadataParams` despite the identical shape: that resolves 2 cover
/// fields, this the full 7.
#[derive(Debug, Serialize, Deserialize)]
pub struct PathsParams {
    pub paths: Vec<String>,
}

/// `LibrarySyncDelta` query: the watermark (unix seconds) the
/// host lists library changes after.
///
/// C# maps it to a `DateTime` for `Library_GetSyncDelta`. The core stores this
/// as `tracks:synced_at` and passes it back each scan to pull only what
/// changed.
#[derive(Debug, Serialize, Deserialize)]
pub struct SyncDeltaParams {
    pub updated_since: i64,
}

/// A rejected inbound connection attempt, surfaced to the settings panel's
/// "Blocked connections" view (result of the `RecentBlocked` host query).
///
/// Unlike the params above this is a Rust -> C# *result*; the C# side reads a
/// `List<BlockedConnection>`. In-memory only (see [`crate::server::blocked`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockedConnection {
    /// When the attempt was rejected, Unix epoch milliseconds (UTC). C# renders
    /// it in local time.
    pub unix_ms: i64,
    /// The rejected peer's IP address (textual form).
    pub ip: String,
    /// The rejected peer's source port.
    pub port: u16,
    /// Human-readable reason (e.g. "Address not allowed", "Too many connections
    /// from this address").
    pub reason: String,
}

/// Where the update flow stands, surfaced to the settings panel's Updates group
/// (result of the `UpdateStatus` host query).
///
/// A Rust -> C# *result*; the C# side reads an `UpdateStatus`. The state
/// machine that produces it, and the `STATE_*` spellings `state` carries, live
/// in [`crate::updates::service`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatus {
    /// One of the `STATE_*` constants: `unknown`, `checking`, `up_to_date`,
    /// `available`, `downloading`, `staged`, `skipped`, `disabled`, `error`.
    pub state: String,
    /// The version the state is about: the available or staged release, or the
    /// latest published one when up to date. Empty when there is nothing to name.
    pub version: String,
    /// Where the release notes live, for the panel's link.
    pub notes_url: String,
    /// The MusicBee build the release requires. The core cannot see MusicBee's
    /// version, so the gate is enforced by the host, which can.
    pub min_musicbee_build: u32,
    /// Why a check or download failed. Empty otherwise - a status line that only
    /// ever carries errors is one the panel can render without interpreting it.
    pub message: String,
    /// When the last check that actually reached github.com completed (RFC3339),
    /// or empty if none ever has.
    pub checked_at: String,
}

/// The addresses a client can reach the server on (`ListeningAddresses`).
///
/// Surfaced to the settings panel so the user knows what to point the phone at,
/// the way the shipped C# 1.4.1 panel listed the candidate IPs. A Rust -> C#
/// *result*; the C# side reads a `ListeningInfo`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListeningInfo {
    /// The TCP port the command server is bound to (the configured port; the
    /// listener binds `0.0.0.0`, so every address below is reachable on it).
    pub port: u16,
    /// Candidate interface IPv4 addresses (textual), loopback/link-local
    /// dropped. Empty when the host has no reachable non-loopback interface.
    pub addresses: Vec<String>,
}

/// Whether networking has to restart for the saved settings to apply (`RestartStatus`).
///
/// A Rust -> C# *result*.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestartStatus {
    pub needed: bool,
}

/// The QR code that points the Android app at this server (`ConnectQr`).
///
/// Built on each query, so it always carries the current addresses. A Rust -> C#
/// *result*.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectQr {
    /// The `https://mbrc.kelsos.net/connect#...` link the code encodes; empty
    /// when the host has no address a phone could reach.
    pub link: String,
    /// The code as a PNG; empty with `link`.
    pub png: Vec<u8>,
    /// The addresses in the link, in the order the app tries them.
    pub addresses: Vec<String>,
    /// The TCP port in the link.
    pub port: u16,
}

/// Where the diagnostics capture stands, surfaced to the settings panel's
/// Diagnostics group (result of the `CaptureStatus` host query).
///
/// A Rust -> C# *result*. The state machine that produces it, and the
/// `CAPTURE_*` spellings `state` carries, live in
/// [`crate::diagnostics::capture`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureStatus {
    /// One of the `CAPTURE_*` constants: `idle`, `capturing`, `writing`,
    /// `done`, `error`.
    pub state: String,
    /// When the running capture began, Unix epoch milliseconds (UTC), or 0 when
    /// none is running. C# renders it in local time.
    pub started_unix_ms: i64,
    /// Seconds left before the safety auto-stop ends a running capture; 0 when
    /// none is running. The panel counts the user down rather than letting a
    /// forgotten capture sit at debug level.
    pub seconds_remaining: i32,
    /// The last bundle written (full path), so the panel can name the file it
    /// just produced. Empty until one has been.
    pub bundle_path: String,
    /// Why the capture failed. Empty otherwise - a status line that only ever
    /// carries errors is one the panel can render without interpreting it.
    pub message: String,
}

/// What the host passes with a capture command (`StartCapture` /
/// `StopCapture`).
///
/// A C# -> Rust *params* payload; both fields are optional in the sense that
/// the command that does not need one sends it empty.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CaptureRequest {
    /// Where `StopCapture` writes the zip. The host resolves it (the CLR's
    /// known-folder lookup handles a redirected Desktop; `%USERPROFILE%\Desktop`
    /// does not), and the core writes straight to a file there rather than
    /// handing a multi-megabyte buffer back across the FFI boundary in a 32-bit
    /// process.
    #[serde(default)]
    pub destination_dir: String,
    /// What only the host can see, recorded verbatim in the report: MusicBee's
    /// build number, the Windows version, and the CLR version. Free-form
    /// key/value pairs so adding one never needs an ABI change.
    #[serde(default)]
    pub host_environment: Vec<CaptureEnvEntry>,
}

/// One host-supplied environment fact for the report (see
/// [`CaptureRequest::host_environment`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CaptureEnvEntry {
    /// The fact's name, e.g. `musicbee_build`.
    pub key: String,
    /// Its value, already rendered as text by the host.
    pub value: String,
}

/// What the settings panel needs to render the Web remote group.
///
/// The outstanding pairing code is included rather than returned by the command
/// that mints it: the panel then has one way to learn core state, and a dialog
/// reopened while a code is still live shows it instead of a blank box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebStatus {
    /// Whether the command port also answers HTTP.
    pub enabled: bool,
    /// Whether a browser must present a paired token.
    pub auth_required: bool,
    /// The pairing code still inside its window, or empty when none is.
    pub pairing_code: String,
    /// Seconds left on that code, so the panel can count it down and say when
    /// it lapsed rather than showing one that stopped working a minute ago.
    pub pairing_code_expires_in: i32,
    /// How many browsers hold a token.
    pub paired_count: i32,
    /// The paired browsers themselves, for a panel that lets one be dropped.
    pub paired: Vec<PairedBrowser>,
}

/// One paired browser, as the panel lists it. The token itself never crosses
/// this boundary: `id` is what names a browser for unpairing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedBrowser {
    pub id: String,
    pub label: String,
    /// Unix seconds.
    pub paired_at: i64,
    /// Unix seconds of the last request this browser was admitted on.
    pub last_seen: i64,
}

/// Names the browser a `RevokeWebPairing` command drops.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PairedBrowserRef {
    pub id: String,
}

/// Names a browser and what it should be called instead.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PairedBrowserName {
    pub id: String,
    pub label: String,
}

/// What the setup wizard asks the core.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupStatus {
    /// The stored setup version is below the current one.
    pub needed: bool,
    /// Settings existed before this start, so the wizard says they carried over.
    pub upgrade: bool,
    /// App connections from other machines; the last step waits for one.
    pub connected_devices: i32,
}

/// The wizard's choices, saved with the setup version in one write.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupChoices {
    pub web_enabled: bool,
    pub web_auth_required: bool,
    pub update_check_enabled: bool,
    /// `stable` or `testing`.
    pub update_channel: String,
    /// Whether to download artist pictures (#116). Defaulted, so a host that
    /// predates it still completes setup.
    #[serde(default)]
    pub artist_images_enabled: bool,
}

/// The port a firewall query is about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallRequest {
    pub migrate: i32,
    pub mdns_enabled: bool,
    pub allow_public: bool,
    pub remove: bool,
    pub port: i32,
}

/// Whether our firewall rule lets the port in, as `mbrc-helper firewall --check` prints it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallStatus {
    pub legacy_port: i32,
    pub discovery: String,
    pub mdns: String,
    pub managed: bool,
    /// `missing`, `disabled`, `blocking`, `other_port`, `other_profile` or `open`.
    pub rule: String,
    /// `on`, `off` or `unknown`: the firewall on any active profile.
    pub firewall: String,
    /// `on`, `off` or `unknown`: the Public profile among the active ones.
    pub public_network: String,
}

/// How a firewall fix ended: `done`, `declined`, `not_elevated`, `pending` or `failed`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallFixResult {
    pub outcome: String,
}

/// Party Mode as the panel's group shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyModeStatus {
    pub enabled: bool,
    /// The pairing code still inside its window, or empty when none is.
    pub pairing_code: String,
    pub pairing_code_expires_in: i32,
    /// The role that code grants, or empty with no code.
    pub pairing_code_role: String,
    /// Whether the last code was voided by too many wrong attempts.
    pub pairing_code_voided: bool,
    pub devices: Vec<PartyDevice>,
    /// Newest first.
    pub refusals: Vec<PartyRefusal>,
}

/// How a device listed in the settings windows is known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    /// A V6 app or a browser, proven by its pairing.
    #[default]
    Paired,
    /// A legacy Android client, known by a plain-text id.
    Android,
}

/// One client the host can give a role to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyDevice {
    /// What `SetPartyRole` names it by.
    pub key: String,
    pub kind: DeviceKind,
    pub label: String,
    /// Unix seconds, or zero when not seen since MusicBee started.
    pub last_seen: i64,
    /// Where it was last seen from; empty when unknown.
    pub address: String,
    pub role: crate::server::permissions::Role,
    /// Known by a plain-text id with no token, so anyone who reads it off the
    /// network can claim its role.
    pub weaker_trust: bool,
}

/// The devices allowed to close MusicBee, sleep or shut down the PC, and the
/// auto-shutdown timer (#108).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerPanelStatus {
    /// Only proven identities: V6 apps and paired browsers.
    pub devices: Vec<PowerDevice>,
    pub timer_active: bool,
    /// `stop`, `close`, `sleep` or `shutdown`; empty with no timer.
    pub action: String,
    pub remaining_ms: i64,
    /// Whether this is the warning before closing MusicBee, sleeping or shutting down.
    pub final_countdown: bool,
}

/// One device the user can allow to close MusicBee, sleep or shut down the PC.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerDevice {
    /// What `SetPowerAllowed` names it by.
    pub key: String,
    pub kind: DeviceKind,
    pub label: String,
    /// Unix seconds, or zero when not seen since MusicBee started.
    pub last_seen: i64,
    pub address: String,
    pub allowed: bool,
}

/// `SetPowerAllowed`'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerPermission {
    pub key: String,
    pub allowed: bool,
}

/// One request Party Mode refused.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyRefusal {
    pub unix_ms: i64,
    pub client: String,
    pub op: String,
    /// The capability it needed, or empty for an op the map does not know.
    pub capability: String,
    pub message: String,
}

/// Switches Party Mode (`SetPartyMode`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartyModeSwitch {
    pub enabled: bool,
}

/// The role a new pairing code grants (`GenerateWebPairingCode`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartyRoleChoice {
    pub role: String,
}

/// Gives one device a role (`SetPartyRole`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartyRoleAssignment {
    pub key: String,
    pub role: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// C# fills `positions`; the Rust name says what the numbers are.
    #[test]
    fn the_play_order_keeps_its_ffi_key() {
        let order = crate::protocol::messages::NowPlayingOrder {
            slots: vec![3, 0],
            paths: vec![],
        };
        let named: serde_json::Value =
            rmp_serde::from_slice(&rmp_serde::to_vec_named(&order).unwrap()).unwrap();
        assert_eq!(named["positions"], serde_json::json!([3, 0]));
    }

    /// C# writes the outcome as text, so the spellings are the contract.
    #[test]
    fn a_tag_write_outcome_reads_from_the_text_the_host_writes() {
        let read = |text: &str| -> TagWriteOutcome {
            rmp_serde::from_slice(&rmp_serde::to_vec(text).unwrap()).unwrap()
        };
        assert_eq!(read("written"), TagWriteOutcome::Written);
        assert_eq!(read("stale_track"), TagWriteOutcome::StaleTrack);
        assert_eq!(read("failed"), TagWriteOutcome::Failed);
        assert_eq!(
            read("deferred"),
            TagWriteOutcome::Failed,
            "an outcome this build does not know is never a write"
        );
    }
}
