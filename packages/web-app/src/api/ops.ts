/**
 * The op catalog: the op names, and what each one takes.
 *
 * This is the mechanical half of `docs/protocol-v6.md`. Its job is to make the
 * client generic over the op name, so a call site names an op and gets its
 * response type back with no cast. Adding an op here is what makes it callable.
 *
 * Requests stay plain types - they are ours to construct, and a schema for them
 * would only re-check what the compiler already proved. The answers are schemas
 * instead, and live in `responses`.
 */

import type { MediaSource } from './browse'
import type { EpisodeMode, QueuePlacement } from './queue'
import type { TagValue } from './tags'
import type {
  Empty,
  LastfmStatus,
  PowerAction,
  QueryField,
  RepeatMode,
  ShuffleMode,
} from './types'

interface PageArgs {
  offset?: number
  limit?: number
}

/** How a level is ordered: a field it shows, ascending unless told otherwise. */
export interface LibraryOrder {
  sort?: string
  direction?: 'asc' | 'desc'
}

export interface LibraryScope {
  genre?: string
  artist?: string
  album?: string
  /** Case-insensitive substring over the names the level shows. */
  query?: string
}

/**
 * The tracks a playlist edit names, in exactly one of three ways.
 *
 * `srcs` names them; a library scope is resolved by the server, as
 * `library_queue` resolves it; `now_playing` takes the whole queue. The server
 * refuses a request that names two.
 */
export type PlaylistSource =
  | (NoLibraryScope & { srcs: string[]; now_playing?: never })
  | (NoLibraryScope & { now_playing: true; srcs?: never })
  | (NamedScope & { srcs?: never; now_playing?: never })

type NoLibraryScope = { [K in keyof LibraryScope]?: never }
type NamedScope = LibraryScope & ({ genre: string } | { artist: string } | { album: string } | { query: string })
type NoPlaylistSource = NoLibraryScope & { srcs?: never; now_playing?: never }

/**
 * What narrows a media category: a book is an album, its author the artist.
 *
 * The same set names what `media_queue` queues, as `LibraryScope` does for the
 * library.
 */
export type MediaScope = Omit<LibraryScope, 'genre'>

/**
 * The `version` a playlist page was read at, echoed so a moved list is refused.
 *
 * Required on an edit that names `order`s; an append or a replace names none.
 */
interface PlaylistGuard {
  playlist_id: string
  version: string
}
type PlaylistTarget = Omit<PlaylistGuard, 'version'> & Partial<Pick<PlaylistGuard, 'version'>>

export type FolderScope = 'direct' | 'recursive'

/** The `data` each op takes. */
export interface OpRequests {
  system_info: Empty
  system_auto_shutdown: Empty
  // Not safe to repeat: a resend restarts the countdown from the full minutes.
  system_set_auto_shutdown:
    | {
        action: PowerAction
        minutes: number
        fade_out?: boolean
        complete_last_track?: boolean
      }
    | { action: 'cancel' }

  player_play: Empty
  player_pause: Empty
  player_play_pause: Empty
  player_stop: Empty
  player_next: Empty
  player_previous: Empty
  // Refused with `precondition_failed` when no last.fm account is configured, which
  // is a state the server knows and the client cannot.
  player_set_scrobbling: { scrobbling: boolean }
  player_set_stop_after_current: { stop_after_current: boolean }
  player_status: Empty
  player_set_volume: { volume: number }
  player_set_mute: { muted: boolean }
  player_set_shuffle: { shuffle: ShuffleMode }
  player_set_repeat: { repeat: RepeatMode }
  player_output: Empty
  player_set_output: { device: string }

  track_get: { src: string }

  now_playing_state: { include_list_order?: boolean }
  now_playing_details: Empty
  now_playing_position: Empty
  now_playing_lyrics: Empty
  now_playing_seek: { position_ms: number }
  now_playing_set_rating: { src: string; rating: number | null }
  now_playing_set_lfm: { src: string; lfm_status: LastfmStatus }
  now_playing_tags: { keys?: string[] }
  // `src` is what the editor was opened on; a write landing after the track
  // moved on is refused with `stale_track` rather than tagging the next song.
  now_playing_set_tag: { src: string; key: string; value: TagValue }
  tag_fields: Empty
  tag_values: { key: string }

  now_playing_list: PageArgs & { up_next?: boolean; totals?: boolean }
  now_playing_list_play: { order: number; version: string }
  now_playing_list_remove: { orders: number[]; version: string }
  now_playing_list_move: { orders: number[]; to: number; version: string }
  now_playing_list_clear: { version: string }
  now_playing_queue: QueuePlacement & { srcs: string[] }

  library_genres: PageArgs & LibraryOrder & Pick<LibraryScope, 'query'>
  // `album_artists` browses the tag albums are filed under rather than every
  // credit, which is a shorter and different list, not a filter of the same one.
  library_artists: PageArgs &
    LibraryOrder &
    Pick<LibraryScope, 'genre' | 'query'> & { album_artists?: boolean }
  library_albums: PageArgs & LibraryOrder & Pick<LibraryScope, 'artist' | 'query'>
  library_tracks: PageArgs & LibraryOrder & Pick<LibraryScope, 'album' | 'artist' | 'genre' | 'query'>
  library_folder: PageArgs & { folder_id?: string; version?: string }
  library_folder_queue: QueuePlacement & { folder_id: string; version: string; scope: FolderScope; shuffled?: boolean }
  library_radio: PageArgs
  library_play_all: { shuffled?: boolean }
  // Answers from what the server has stored and queues the rest; each picture
  // that lands later arrives as `library_artist_image_updated`.
  library_artist_images: { artists: string[] }
  library_queue: LibraryScope & QueuePlacement & { shuffled?: boolean }

  podcast_subscriptions: PageArgs
  podcast_subscription: { id: string }
  podcast_episodes: PageArgs & { id: string }
  podcast_episode: { id: string; index: number }
  podcast_episode_play: { id: string; index: number; mode: EpisodeMode }

  media_sources: Empty
  media_albums: PageArgs & LibraryOrder & { source: MediaSource } & Omit<MediaScope, 'album'>
  // Without a sort the files come in reading order, so a book's chapters are in sequence.
  media_tracks: PageArgs & LibraryOrder & { source: MediaSource } & MediaScope
  media_queue: MediaScope & QueuePlacement & { source: MediaSource; shuffled?: boolean }

  playlist_list: PageArgs
  playlist_play: { playlist_id: string }
  // `query` and `totals` are what a window cannot answer, so each is asked for
  // rather than assumed: both read the whole playlist's tags server-side.
  playlist_tracks: PageArgs & {
    playlist_id: string
    query?: string
    query_field?: QueryField
    totals?: boolean
  }
  // Without a source the playlist is created empty.
  playlist_create: { name: string; folder?: string } & (PlaylistSource | NoPlaylistSource)
  playlist_delete: PlaylistTarget
  playlist_add_tracks: PlaylistTarget & PlaylistSource
  playlist_remove_tracks: PlaylistGuard & { orders: number[] }
  playlist_move_tracks: PlaylistGuard & { orders: number[]; to: number }
  playlist_set_tracks: PlaylistTarget & PlaylistSource
}

/**
 * The op names, so a call site names a member instead of retyping a literal.
 *
 * `satisfies` ties every value to a key of `OpRequests`, and `AllOpsNamed`
 * below fails the build if an op is added to the catalog without being named
 * here, which is what keeps the two from drifting.
 */
export const Op = {
  SystemInfo: 'system_info',
  SystemAutoShutdown: 'system_auto_shutdown',
  SystemSetAutoShutdown: 'system_set_auto_shutdown',

  PlayerPlay: 'player_play',
  PlayerPause: 'player_pause',
  PlayerPlayPause: 'player_play_pause',
  PlayerStop: 'player_stop',
  PlayerNext: 'player_next',
  PlayerPrevious: 'player_previous',
  PlayerSetScrobbling: 'player_set_scrobbling',
  PlayerSetStopAfterCurrent: 'player_set_stop_after_current',
  PlayerStatus: 'player_status',
  PlayerSetVolume: 'player_set_volume',
  PlayerSetMute: 'player_set_mute',
  PlayerSetShuffle: 'player_set_shuffle',
  PlayerSetRepeat: 'player_set_repeat',
  PlayerOutput: 'player_output',
  PlayerSetOutput: 'player_set_output',

  TrackGet: 'track_get',

  NowPlayingState: 'now_playing_state',
  NowPlayingDetails: 'now_playing_details',
  NowPlayingPosition: 'now_playing_position',
  NowPlayingLyrics: 'now_playing_lyrics',
  NowPlayingSeek: 'now_playing_seek',
  NowPlayingSetRating: 'now_playing_set_rating',
  NowPlayingSetLfm: 'now_playing_set_lfm',
  NowPlayingTags: 'now_playing_tags',
  NowPlayingSetTag: 'now_playing_set_tag',
  TagFields: 'tag_fields',
  TagValues: 'tag_values',

  NowPlayingList: 'now_playing_list',
  NowPlayingListPlay: 'now_playing_list_play',
  NowPlayingListRemove: 'now_playing_list_remove',
  NowPlayingListMove: 'now_playing_list_move',
  NowPlayingListClear: 'now_playing_list_clear',
  NowPlayingQueue: 'now_playing_queue',

  PodcastSubscriptions: 'podcast_subscriptions',
  PodcastSubscription: 'podcast_subscription',
  PodcastEpisodes: 'podcast_episodes',
  PodcastEpisode: 'podcast_episode',
  PodcastEpisodePlay: 'podcast_episode_play',

  LibraryGenres: 'library_genres',
  LibraryArtists: 'library_artists',
  LibraryAlbums: 'library_albums',
  LibraryTracks: 'library_tracks',
  LibraryFolder: 'library_folder',
  LibraryFolderQueue: 'library_folder_queue',
  LibraryRadio: 'library_radio',
  LibraryQueue: 'library_queue',
  LibraryPlayAll: 'library_play_all',
  LibraryArtistImages: 'library_artist_images',

  MediaSources: 'media_sources',
  MediaAlbums: 'media_albums',
  MediaTracks: 'media_tracks',
  MediaQueue: 'media_queue',

  PlaylistList: 'playlist_list',
  PlaylistPlay: 'playlist_play',
  PlaylistTracks: 'playlist_tracks',
  PlaylistCreate: 'playlist_create',
  PlaylistDelete: 'playlist_delete',
  PlaylistAddTracks: 'playlist_add_tracks',
  PlaylistRemoveTracks: 'playlist_remove_tracks',
  PlaylistMoveTracks: 'playlist_move_tracks',
  PlaylistSetTracks: 'playlist_set_tracks',
} as const satisfies Record<string, keyof OpRequests>

export type Op = (typeof Op)[keyof typeof Op]

/** Fails the build if an op joins the catalog without being named in `Op`. */
type AllOpsNamed = Exclude<keyof OpRequests, Op> extends never ? true : never
const allOpsNamed: AllOpsNamed = true
void allOpsNamed

/** Event names, on the same footing as `Op`. */
export const WireEvent = {
  ConnectionChanged: 'connection_changed',
  AuthRequired: 'auth_required',
  QueueUncertain: 'queue_uncertain',
  PlayStateChanged: 'play_state_changed',
  VolumeChanged: 'volume_changed',
  MuteChanged: 'mute_changed',
  ShuffleChanged: 'shuffle_changed',
  RepeatChanged: 'repeat_changed',
  ScrobblingChanged: 'scrobbling_changed',
  StopAfterCurrentChanged: 'stop_after_current_changed',
  NowPlayingChanged: 'now_playing_changed',
  NowPlayingLyricsChanged: 'now_playing_lyrics_changed',
  NowPlayingCoverChanged: 'now_playing_cover_changed',
  NowPlayingTagsChanged: 'now_playing_tags_changed',
  NowPlayingListChanged: 'now_playing_list_changed',
  CoverCacheChanged: 'cover_cache_changed',
  LibraryChanged: 'library_changed',
  MediaChanged: 'media_changed',
  LibraryArtistImageUpdated: 'library_artist_image_updated',
  LibraryArtistImagesCleared: 'library_artist_images_cleared',
  ServerShutdown: 'server_shutdown',
  PermissionsChanged: 'permissions_changed',
  AutoShutdownChanged: 'auto_shutdown_changed',
} as const

export type EventName = (typeof WireEvent)[keyof typeof WireEvent]
