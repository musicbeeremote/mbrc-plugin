//! The C-ABI surface between the Rust core and the C# plugin shim.
//!
//! The `QueryType` / `CommandType` / `NotificationType` numeric values and the
//! `MbrcCallbacks` layout are the contract. `build.rs` generates the C# enums,
//! the `MbrcCallbacks` struct and `AbiContract.Version` from this file into
//! `plugin/Ffi/Generated/`; the callback delegates in `NativeBridge.cs` are
//! the one hand-written mirror. The contract is
//! additive-only: append enum variants, never renumber; and bump
//! [`MBRC_ABI_VERSION`] on any incompatible change so a stale DLL is rejected at
//! `mbrc_initialize` instead of decoding garbage.

/// The ABI contract version C# is compiled against and passes to
/// `mbrc_initialize`.
///
/// Bump this on ANY incompatible change to the exports, `MbrcCallbacks`, or the
/// enum numbering, so a mismatched `mbrc_core.dll` next to the shim (or a dev
/// build skew) is rejected up front.
pub const MBRC_ABI_VERSION: i32 = 3;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutcome {
    Applied = 0,
    Refused = 1,
    QueueUncertain = 2,
    StalePlaylist = 3,
}

/// Result codes for all FFI functions. `0` = success, negative = error.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum MbrcResult {
    Ok = 0,
    AlreadyInitialized = -1,
    NotInitialized = -2,
    AlreadyRunning = -3,
    NotRunning = -4,
    RuntimeError = -5,
    InvalidArgument = -6,
    CallbackError = -7,
    NullPointer = -8,
    /// C# passed an `abi_version` that does not match [`MBRC_ABI_VERSION`].
    AbiVersionMismatch = -9,
}

/// What happened when the panel asked for a staged update to be applied.
///
/// Its own enum rather than more [`MbrcResult`] variants: every value here is a
/// distinct thing to *tell the user*, and only one of them is an error. In
/// particular `Cancelled` is a normal outcome - the user declined the elevation
/// prompt, the staged download is untouched, and pressing the button again is
/// the obvious next move.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateLaunch {
    /// The helper was started. MusicBee is expected to exit next; the helper is
    /// waiting for exactly that.
    Launched = 0,
    /// No update is staged, so there was nothing to apply.
    NothingStaged = 1,
    /// The user declined the elevation prompt.
    Cancelled = 2,
    /// The staged helper is not what the release signed. Nothing was started,
    /// and this is the one outcome that should be reported loudly: it means the
    /// staged bundle was tampered with after it was downloaded.
    VerifyFailed = 3,
    /// Something else went wrong; the detail is in the log.
    Failed = 4,
    /// The staged bundle verified, but it is not newer than what is installed.
    /// Every release is public and signed, so a signature does not by itself
    /// make a bundle the right one to apply - this is what stops a stale one
    /// being used to roll the plugin back.
    NotAnUpgrade = 5,
}

/// A MusicBee library category, as its `<Source Type>` filter flag.
///
/// Podcasts (flag 2) are absent: they have their own API and V6 domain.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum LibrarySource {
    Library = 1,
    Inbox = 4,
    Audiobooks = 32,
    Videos = 64,
}

/// Notifications forwarded from MusicBee via `Plugin.ReceiveNotification`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationType {
    TrackChanged = 0,
    PlayStateChanged = 1,
    VolumeLevelChanged = 2,
    VolumeMuteChanged = 3,
    NowPlayingLyricsReady = 4,
    NowPlayingArtworkReady = 5,
    NowPlayingListChanged = 6,
    FileAddedToLibrary = 7,
    /// The active MusicBee library changed. The metadata + cover caches are
    /// keyed to a single library, so this invalidates and rebuilds them.
    LibrarySwitched = 8,
    /// Stop-after-current was turned on or off, including from MusicBee's own
    /// window. The only playback mode MusicBee announces rather than leaving to
    /// the poll in `server::monitor`.
    StopAfterCurrentChanged = 9,
    /// A library file's tags were edited. Carries the file's path.
    TagsChanged = 10,
    /// A library file's rating changed. Carries the file's path.
    RatingChanged = 11,
    /// A file was removed from the library. Carries the file's path.
    FileDeleted = 12,
    /// The shuffle mode changed, from a client or MusicBee's own window.
    ShuffleChanged = 13,
    /// The repeat mode changed, from a client or MusicBee's own window.
    RepeatChanged = 14,
    /// A file was added to or removed from MusicBee's Inbox. Carries the path.
    InboxChanged = 15,
}

impl NotificationType {
    /// Maps the raw i32 from the FFI boundary to a known notification.
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::TrackChanged),
            1 => Some(Self::PlayStateChanged),
            2 => Some(Self::VolumeLevelChanged),
            3 => Some(Self::VolumeMuteChanged),
            4 => Some(Self::NowPlayingLyricsReady),
            5 => Some(Self::NowPlayingArtworkReady),
            6 => Some(Self::NowPlayingListChanged),
            7 => Some(Self::FileAddedToLibrary),
            8 => Some(Self::LibrarySwitched),
            9 => Some(Self::StopAfterCurrentChanged),
            10 => Some(Self::TagsChanged),
            11 => Some(Self::RatingChanged),
            12 => Some(Self::FileDeleted),
            13 => Some(Self::ShuffleChanged),
            14 => Some(Self::RepeatChanged),
            15 => Some(Self::InboxChanged),
            _ => None,
        }
    }
}

/// Query types for the fat `query_data` callback (C# reads MusicBee data).
///
/// Numeric values are part of the FFI contract, mirrored to the generated C#
/// `QueryType`. Never renumber or reuse a value. Some variants (library
/// search/queue) are reserved for the C# side and are not issued by the
/// maintained V4 wire surface.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum QueryType {
    PlayerState = 1,
    TrackInfo = 2,
    CoverData = 3,
    Lyrics = 4,
    PlaylistList = 5,
    NowPlayingList = 6,
    RadioStations = 7,
    OutputDevices = 8,
    LibrarySearchGenre = 9,
    LibrarySearchArtist = 10,
    LibrarySearchAlbum = 11,
    LibrarySearchTitle = 12,
    LibraryBrowseGenres = 13,
    LibraryBrowseArtists = 14,
    LibraryBrowseAlbums = 15,
    LibraryBrowseTracks = 16,
    LibraryGenreArtists = 17,
    LibraryArtistAlbums = 18,
    LibraryAlbumTracks = 19,
    NowPlayingDetails = 20,
    AlbumCover = 21,
    CoverCacheBuildStatus = 22,
    PlaybackPosition = 23,
    AlbumCoverBatch = 24,
    NowPlayingRating = 25,
    NowPlayingLfmRating = 26,
    NowPlayingListOrdered = 27,
    // The plugin version string (C# `IUserSettings.CurrentVersion`).
    PluginVersion = 28,
    // Cover-cache leaves: the host supplies raw ingredients, the core owns
    // resize, hash, cache and serve. They replace the resized-cover queries kept
    // RESERVED above.
    AlbumIdentifiers = 29,
    ArtworkRawForPath = 30,
    BatchMetadata = 31,
    // Library cache: the core owns an ordinal path index plus a path-keyed tag
    // cache, so a browse page costs O(page) and never materializes the library.
    LibraryTrackPaths = 32,
    LibraryTracksForPaths = 33,
    LibrarySyncDelta = 34,
    // The extended tags MusicBee ships as strings (Year/Duration/Rating/
    // DateAdded), read per path and parsed into the typed V6 `track` schema.
    // Separate from `LibraryTracksForPaths = 33`, the V4 browse track, which must
    // stay byte-identical (#114/#112).
    LibraryTrackTags = 35,
    // V6 synchronized lyrics: `Library_GetLyrics(url, Synchronised)` (falling back
    // to unsynced then the paramless now-playing lyrics), so tracks whose synced
    // LRC the paramless `Lyrics = 4` call misses are covered (#113). The raw LRC
    // reaches the core; the V6 codec parses it into structured lines.
    NowPlayingLyricsSynced = 36,
    // Whether a last.fm account is configured (a non-empty user id). Lets the V6
    // core reject `player_set_scrobbling`(on)/love/ban with a proper `unavailable`
    // error instead of a generic command failure when scrobbling can't be enabled.
    HasLastFmAccount = 37,
    // Every track filed under one genre, as full tags. A genre scope cannot be
    // resolved by walking its artists' albums: `LibraryAlbumTracks` leaves the
    // genre field empty (it is V4's DTO, frozen), so the walk cannot tell an
    // artist's tracks in this genre from their tracks in another.
    LibraryGenreTracks = 38,
    // A playlist's files in playlist order, with its name. The host enumerates
    // them in one call; tags are read for the served page only, so a long
    // playlist costs a page of tag reads rather than all of them.
    PlaylistTracks = 39,
    // Every path in the now-playing list, in list order, from the host's
    // paths-only enumeration. The page query reads tags for its window, which
    // cannot answer how long the whole queue runs.
    NowPlayingListPaths = 40,
    // The play order from the current track, as indices and paths, without tag
    // reads. The ordered page walks the same sequence but reports the length of
    // the window it served, which cannot say how much is left to play.
    NowPlayingListOrder = 41,
    // Podcasts (#37). The host enumerates subscriptions and an episode list in
    // one call each and reads metadata for the served window alone, as the
    // library and playlist pages do. The single-item queries answer with an
    // empty list rather than an error, which is how the core spells not found.
    PodcastSubscriptions = 42,
    PodcastSubscription = 43,
    PodcastEpisodes = 44,
    PodcastEpisode = 45,
    // Subscription artwork as raw bytes (base64), ingested into the shared
    // content-addressed store under `podcast:{id}` and served by hash like any
    // other cover.
    PodcastArtwork = 46,
    // Every playlist with its format, for V6. `PlaylistList = 5` feeds V4's
    // `playlistlist` and keeps its two fields.
    PlaylistCatalog = 47,
    // Creates a playlist and answers its url; empty when the host refused.
    PlaylistCreate = 48,
    // Where a track's artwork is (embedded, or a linked image file and its
    // path), without its bytes: MusicBee answers this almost for free, and the
    // core reads the picture itself (#232).
    ArtworkLocationForPath = 49,
    // Tag editing by field (#225). Fields travel as MusicBee `MetaDataType`
    // ids from the core's key table, so the host matches no names. Only the
    // write changes a file, and only it runs one host call at a time.
    TagFieldNames = 50,
    TagsForPaths = 51,
    NowPlayingTags = 52,
    NowPlayingTagWrite = 53,
    // Music library tracks MusicBee's filtered queries leave out, which are the
    // banned ones. A scope queue drops them; browsing adds them back.
    LibraryExcludedPaths = 54,
    // Every file of one non-music category (audiobooks, videos, inbox), as
    // MusicBee lists it.
    MediaPaths = 55,
    // The path of MusicBee's artist thumbnail, which MusicBee downloads when
    // it has none cached (#116). Only the artist picture fetcher asks.
    ArtistPictureThumb = 56,
    QueueExclusions = 57,
    NowPlayingRatingWrite = 58,
    NowPlayingLfmWrite = 59,
}

/// Command types for the fat `execute_command` callback (C# mutates state).
///
/// Numeric values are part of the FFI contract, mirrored to the generated C#
/// `CommandType`. Never renumber or reuse a value.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum CommandType {
    _Reserved = 0,
    SetMute = 1,
    SetShuffle = 2,
    SetRepeat = 3,
    SetScrobble = 4,
    SetAutoDj = 5,
    SetRating = 6,
    SetLfmRating = 7,
    OutputSwitch = 8,
    PlaylistPlay = 9,
    LibraryPlayAll = 10,
    NowPlayingListPlay = 11,
    NowPlayingListMove = 12,
    NowPlayingListRemove = 13,
    NowPlayingListSearch = 14,
    LibraryQueueGenre = 15,
    LibraryQueueArtist = 16,
    LibraryQueueAlbum = 17,
    LibraryQueueTrack = 18,
    NowPlayingQueue = 19,
    NowPlayingTagChange = 20,
    // Player transport. Collapsed from the former thin callbacks so every
    // action flows through the single `execute_command` path.
    PlayPause = 21,
    Stop = 22,
    Next = 23,
    Previous = 24,
    SetVolume = 25,
    SetPosition = 26,
    // Explicit play/pause (distinct from the PlayPause toggle) - the Android
    // media session sends these separately.
    Play = 27,
    Pause = 28,
    // Set MusicBee's status-bar background-task text (host-only UI). The core
    // uses it to surface cover-cache build progress now that it owns the build.
    SetBackgroundTaskMessage = 29,
    // Empty the now-playing list. MusicBee offers no per-index bulk removal, so
    // clearing is its own command rather than a loop over NowPlayingListRemove.
    NowPlayingListClear = 30,
    // MusicBee's own call takes no argument and flips the flag, so the host
    // reads the current value and calls it only when it differs.
    SetStopAfterCurrent = 31,
    // Playlist edits (#115). Removal and reordering are computed by the core and
    // written whole: one host call per edit, where `Playlist_RemoveAt` costs one
    // per slot and `Playlist_MoveFiles` lands an upward move one slot short.
    PlaylistDelete = 32,
    PlaylistAppend = 33,
    PlaylistSetFiles = 34,
    // Closes MusicBee the way its window's close button does, for the
    // auto-shutdown timer (#108).
    CloseMusicBee = 35,
}

/// Host -> core queries (request/response), the mirror of [`QueryType`] in the
/// opposite direction: the C# host asks the core for data it owns and gets a
/// MessagePack buffer back (via `mbrc_query`).
///
/// Use this for app-level reads the UI needs - cache health, denied-client
/// history, diagnostics - instead of a bespoke export per call. Numeric values
/// are contract: additive, never renumbered; bump [`MBRC_ABI_VERSION`] on an
/// incompatible change.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum HostQueryType {
    /// Cache health for the settings panel (covers cached, building, ready).
    CacheStatus = 1,
    /// Recently rejected connection attempts (address filter / caps) for the
    /// settings panel's "Blocked connections" view. Returns a MessagePack array
    /// of `BlockedConnection`, newest first.
    RecentBlocked = 2,
    /// The addresses a client can reach the server on: candidate interface IPv4s
    /// plus the bound port. The settings panel shows these so the user knows what
    /// to point the phone at. Returns a MessagePack `ListeningInfo`.
    ListeningAddresses = 3,
    /// Where the update flow currently stands (never checked / checking /
    /// up to date / available / downloading / staged / failed), for the panel's
    /// Updates group. Returns a MessagePack `UpdateStatus`. Always answers, even
    /// before a check has ever run.
    UpdateStatus = 4,
    /// Where the diagnostics capture stands (idle / capturing / writing / done /
    /// error), for the panel's Diagnostics group. Returns a MessagePack
    /// `CaptureStatus`. Always answers, even when nothing has ever been captured.
    CaptureStatus = 5,
    /// Whether the web remote is on, whether it demands a paired token, the
    /// pairing code currently outstanding, and how many browsers are paired.
    /// Returns a MessagePack `WebStatus`.
    WebStatus = 6,
    /// Party Mode for the panel's group: the switch, the known devices with
    /// their roles, the outstanding pairing code and the role it grants, and the
    /// recent refusals. Returns a MessagePack `PartyModeStatus`.
    PartyModeStatus = 7,
    /// Whether the host should open its setup wizard, whether this start is an
    /// upgrade, and how many clients are connected, for the wizard's last step.
    /// Returns a MessagePack `SetupStatus`.
    SetupStatus = 8,
    /// Whether our firewall rule lets the port in, read by `mbrc-helper firewall
    /// --check`. The params are a MessagePack `FirewallRequest`. Returns a
    /// MessagePack `FirewallStatus`, or nothing when the helper could not tell.
    /// Blocks for up to ten seconds; call it off the UI thread.
    FirewallStatus = 9,
    /// Add or refresh our firewall rule through the elevated helper, and wait for
    /// it: a query rather than a command because the host needs the outcome. The
    /// params are a MessagePack `FirewallRequest`. Returns a MessagePack
    /// `FirewallFixResult`. Blocks while the permission prompt is up; call it off
    /// the UI thread.
    FixFirewall = 10,
    /// The QR code that points the Android app at this server, for the wizard's
    /// and the settings window's "Show a QR code" buttons. Built on each call.
    /// Returns a MessagePack `ConnectQr`.
    ConnectQr = 11,
    // The devices allowed to close MusicBee, sleep or shut down the PC, and the
    // auto-shutdown timer (#108).
    PowerStatus = 12,
    // Whether the saved settings change something networking reads only when it
    // starts, so the host knows to reload after a write. Returns a MessagePack
    // `RestartStatus`.
    RestartStatus = 13,
}

impl HostQueryType {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::CacheStatus),
            2 => Some(Self::RecentBlocked),
            3 => Some(Self::ListeningAddresses),
            4 => Some(Self::UpdateStatus),
            5 => Some(Self::CaptureStatus),
            6 => Some(Self::WebStatus),
            7 => Some(Self::PartyModeStatus),
            8 => Some(Self::SetupStatus),
            9 => Some(Self::FirewallStatus),
            10 => Some(Self::FixFirewall),
            11 => Some(Self::ConnectQr),
            12 => Some(Self::PowerStatus),
            13 => Some(Self::RestartStatus),
            _ => None,
        }
    }
}

/// Host -> core commands (fire-and-forget), the mirror of [`CommandType`]: the
/// C# host asks the core to perform an action, getting only a status back (via
/// `mbrc_command`).
///
/// Same numbering discipline as [`HostQueryType`].
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum HostCommandType {
    /// Rebuild only the metadata cache (browse lists: genres/artists/albums/
    /// tracks) in the background. Cheap - a few library scans, no cover work.
    RebuildMetadata = 1,
    /// Rebuild only the cover cache in the background. Expensive - re-fetches and
    /// re-resizes artwork per album.
    RebuildCovers = 2,
    /// Clear the in-memory blocked-connection log (the panel's "Clear" button).
    ClearBlockedLog = 3,
    /// Check github.com for a newer release, in the background. Forced: the
    /// panel's button is a direct instruction, so it ignores both the
    /// `update_check_enabled` preference and the interval. The result lands in
    /// [`HostQueryType::UpdateStatus`] and raises
    /// [`HostEventType::UpdateStatusChanged`].
    CheckForUpdate = 4,
    /// Download and stage the update the last check found, in the background.
    /// Rejected unless a check has actually produced one - there is nothing the
    /// host can name here, so it cannot ask for a different download.
    DownloadUpdate = 5,
    /// Record that the user does not want to be offered the currently available
    /// version again.
    SkipUpdate = 6,
    /// Begin a diagnostics capture: raise the log level to debug for the
    /// session only and start a window the bundle will slice out of the log.
    /// The params are a MessagePack [`crate::ffi::dtos::CaptureRequest`] whose
    /// `host_environment` carries what the core cannot see (MusicBee build, OS,
    /// CLR). Rejected while a capture is already running.
    StartCapture = 7,
    /// End the capture and write the bundle. The params are a MessagePack
    /// [`crate::ffi::dtos::CaptureRequest`] whose `destination_dir` says where
    /// the zip goes - the host resolves it, since a redirected Desktop is
    /// something only the CLR's known-folder lookup gets right. The resulting
    /// path lands in [`HostQueryType::CaptureStatus`].
    StopCapture = 8,
    /// Abandon the capture: restore the log level and write nothing.
    CancelCapture = 9,
    /// Mint a pairing code, replacing any code outstanding. The code itself
    /// comes back through [`HostQueryType::WebStatus`] and
    /// [`HostQueryType::PartyModeStatus`]. The params are an optional MessagePack
    /// [`crate::ffi::dtos::PartyRoleChoice`] naming the role the code grants;
    /// empty params grant Host.
    GenerateWebPairingCode = 10,
    /// Drop every browser session token, so each has to pair again.
    RevokeWebPairings = 11,
    /// Drop one paired browser, named by the id the panel lists.
    RevokeWebPairing = 12,
    /// Rename one paired browser, named by the id the panel lists.
    RenameWebPairing = 13,
    /// Switch Party Mode on or off, at once and for the next start. The params
    /// are a MessagePack [`crate::ffi::dtos::PartyModeSwitch`].
    SetPartyMode = 14,
    /// Give one device a role, named by the key the panel lists. The params are
    /// a MessagePack [`crate::ffi::dtos::PartyRoleAssignment`].
    SetPartyRole = 15,
    /// Clear the in-memory Party Mode refusal log.
    ClearPartyRefusals = 16,
    /// Record that the user finished or skipped the setup wizard, so it does
    /// not open again until a release adds a step. The params are an optional
    /// MessagePack `SetupChoices`, saved in the same write; empty for Skip.
    CompleteSetup = 17,
    // Ticks or unticks a device for closing MusicBee, sleeping or shutting down.
    SetPowerAllowed = 18,
    // Cancels the auto-shutdown timer, for the countdown window's Cancel button.
    CancelAutoShutdown = 19,
    /// Delete every artist picture and forget every lookup, so each artist is
    /// asked for again.
    ClearArtistImages = 20,
}

impl HostCommandType {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::RebuildMetadata),
            2 => Some(Self::RebuildCovers),
            3 => Some(Self::ClearBlockedLog),
            4 => Some(Self::CheckForUpdate),
            5 => Some(Self::DownloadUpdate),
            6 => Some(Self::SkipUpdate),
            7 => Some(Self::StartCapture),
            8 => Some(Self::StopCapture),
            9 => Some(Self::CancelCapture),
            10 => Some(Self::GenerateWebPairingCode),
            11 => Some(Self::RevokeWebPairings),
            12 => Some(Self::RevokeWebPairing),
            13 => Some(Self::RenameWebPairing),
            14 => Some(Self::SetPartyMode),
            15 => Some(Self::SetPartyRole),
            16 => Some(Self::ClearPartyRefusals),
            17 => Some(Self::CompleteSetup),
            18 => Some(Self::SetPowerAllowed),
            19 => Some(Self::CancelAutoShutdown),
            20 => Some(Self::ClearArtistImages),
            _ => None,
        }
    }
}

/// Core -> host push events, delivered through the `on_event` callback.
///
/// The core invokes it (from a background thread) when host-relevant state
/// changes so an open UI can refresh without polling. The payload is an
/// optional MessagePack buffer (empty when the host should just re-query). Same
/// numbering discipline as the other enums. Distinct from [`NotificationType`],
/// which flows the other way (MusicBee -> core).
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum HostEventType {
    /// The cache status changed (a reconcile/rebuild started or finished); the
    /// settings panel should re-query [`HostQueryType::CacheStatus`].
    CacheStatusChanged = 1,
    /// The update flow moved on (a check or a download finished); the settings
    /// panel should re-query [`HostQueryType::UpdateStatus`]. Raised from the
    /// background job's own thread, so the host marshals before touching UI.
    UpdateStatusChanged = 2,
    /// A diagnostics capture started, finished, failed, or hit its safety
    /// auto-stop; the panel should re-query [`HostQueryType::CaptureStatus`].
    /// The auto-stop fires from a timer thread, so the host marshals first.
    CaptureStatusChanged = 3,
    // The auto-shutdown timer was set, cancelled, began its final countdown or
    // fired; read `PowerStatus` for where it stands.
    AutoShutdownChanged = 4,
}

/// Callback table handed from C# to Rust at `mbrc_initialize`.
///
/// Two callbacks carry the in-process RPC: `query_data` reads MusicBee data
/// (see [`QueryType`]) and returns a MessagePack buffer through its out-params,
/// while `execute_command` mutates state one-way (see [`CommandType`]) and
/// returns only a status. `free_buffer` releases what `query_data` allocated.
///
/// # Status contract
///
/// `0` is success, and for `query_data` success must carry a non-empty
/// MessagePack buffer: a domain "not found" is encoded inside the payload
/// (`Cover{status:404}`), never as an empty one. A non-zero status means the C#
/// provider threw, and the core logs it and sends no reply. Success with a null
/// or empty buffer is a contract violation, treated as an error.
///
/// # Layout
///
/// Four pointers, 16 bytes on i686; the C# `MbrcCallbacks` must match.
#[repr(C)]
pub struct MbrcCallbacks {
    /// Read MusicBee data (request/response). See [`QueryType`].
    pub query_data: Option<
        extern "C" fn(
            query_type: i32,
            params_buf: *const u8,
            params_len: u32,
            out_result_buf: *mut *mut u8,
            out_result_len: *mut u32,
        ) -> i32,
    >,
    /// Mutate MusicBee state, fire-and-forget (one-way). See [`CommandType`].
    /// Returns only a status; there is no result buffer.
    pub execute_command:
        Option<extern "C" fn(command_type: i32, params_buf: *const u8, params_len: u32) -> i32>,
    /// Release a buffer previously returned through `query_data`'s out-pointer.
    pub free_buffer: Option<extern "C" fn(*mut u8)>,
    /// Core -> host push notification (one-way). The core calls this from a
    /// background thread when host-relevant state changes; the host raises it to
    /// any open UI. See [`HostEventType`]. Payload is an optional MessagePack
    /// buffer (empty = "re-query"). Null when the host wants no events.
    pub on_event: Option<extern "C" fn(event_type: i32, payload_buf: *const u8, payload_len: u32)>,
}

// SAFETY: function pointers are just addresses, and the C# side guarantees the
// implementations behind them are thread-safe.
unsafe impl Send for MbrcCallbacks {}
// SAFETY: as above, and the table is read-only once handed over.
unsafe impl Sync for MbrcCallbacks {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn callbacks_struct_size_is_four_pointers() {
        // 4 pointers x 4 bytes on i686 = 16 bytes. The C# struct must match.
        assert_eq!(size_of::<MbrcCallbacks>(), 4 * size_of::<usize>());
    }

    #[test]
    fn result_codes_match_the_contract() {
        assert_eq!(MbrcResult::Ok as i32, 0);
        assert_eq!(MbrcResult::AlreadyInitialized as i32, -1);
        assert_eq!(MbrcResult::NotInitialized as i32, -2);
        assert_eq!(MbrcResult::NullPointer as i32, -8);
    }

    #[test]
    fn notification_type_roundtrips() {
        for raw in 0..=15 {
            assert_eq!(NotificationType::from_i32(raw).map(|n| n as i32), Some(raw));
        }
        assert_eq!(NotificationType::from_i32(16), None);
        assert_eq!(NotificationType::from_i32(-1), None);
    }

    /// The discriminants are the ABI: C# sends these numbers, so a value that
    /// moved would call the wrong thing rather than fail to build. Listed
    /// rather than asserted one by one, so adding a command is one line.
    #[test]
    fn host_enums_roundtrip_and_reject_unknown() {
        let queries = [
            (1, HostQueryType::CacheStatus),
            (2, HostQueryType::RecentBlocked),
            (3, HostQueryType::ListeningAddresses),
            (4, HostQueryType::UpdateStatus),
            (5, HostQueryType::CaptureStatus),
            (6, HostQueryType::WebStatus),
            (7, HostQueryType::PartyModeStatus),
            (8, HostQueryType::SetupStatus),
            (9, HostQueryType::FirewallStatus),
            (10, HostQueryType::FixFirewall),
            (11, HostQueryType::ConnectQr),
            (12, HostQueryType::PowerStatus),
            (13, HostQueryType::RestartStatus),
        ];
        for (value, expected) in queries {
            assert_eq!(
                HostQueryType::from_i32(value),
                Some(expected),
                "query {value}"
            );
        }
        assert_eq!(HostQueryType::from_i32(0), None);
        assert_eq!(HostQueryType::from_i32(queries.len() as i32 + 1), None);

        let commands = [
            (1, HostCommandType::RebuildMetadata),
            (2, HostCommandType::RebuildCovers),
            (3, HostCommandType::ClearBlockedLog),
            (4, HostCommandType::CheckForUpdate),
            (5, HostCommandType::DownloadUpdate),
            (6, HostCommandType::SkipUpdate),
            (7, HostCommandType::StartCapture),
            (8, HostCommandType::StopCapture),
            (9, HostCommandType::CancelCapture),
            (10, HostCommandType::GenerateWebPairingCode),
            (11, HostCommandType::RevokeWebPairings),
            (12, HostCommandType::RevokeWebPairing),
            (13, HostCommandType::RenameWebPairing),
            (14, HostCommandType::SetPartyMode),
            (15, HostCommandType::SetPartyRole),
            (16, HostCommandType::ClearPartyRefusals),
            (17, HostCommandType::CompleteSetup),
            (18, HostCommandType::SetPowerAllowed),
            (19, HostCommandType::CancelAutoShutdown),
            (20, HostCommandType::ClearArtistImages),
        ];
        for (value, expected) in commands {
            assert_eq!(
                HostCommandType::from_i32(value),
                Some(expected),
                "command {value}"
            );
        }
        assert_eq!(HostCommandType::from_i32(0), None);
        assert_eq!(HostCommandType::from_i32(commands.len() as i32 + 1), None);

        // HostEventType is core -> host (no from_i32), but its contract value is
        // still pinned so the C# enum stays in sync.
        assert_eq!(HostEventType::CacheStatusChanged as i32, 1);
        assert_eq!(HostEventType::UpdateStatusChanged as i32, 2);
        assert_eq!(HostEventType::CaptureStatusChanged as i32, 3);
    }
}
