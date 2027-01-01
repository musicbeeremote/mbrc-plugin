/**
 * What each op answers, as schemas.
 *
 * Split from the request half because it is the untrusted half: these are the
 * shapes the network hands back, and `parse` turns a payload into one of them or
 * refuses it. `OpResponses` is projected from the map below, so the thing that
 * validates a payload and the thing that types it are one definition.
 */

import { z } from 'zod'

import {
  AlbumEntrySchema,
  ArtistEntrySchema,
  GenreEntrySchema,
  MediaSourceEntrySchema,
  RadioEntrySchema,
} from './browse'
import { FolderPageSchema } from './folders'
import type { EventName, OpRequests } from './ops'
import {
  LastfmStatusSchema,
  LyricsSchema,
  pageSchema,
  PlaylistEntrySchema,
  PlaylistPageSchema,
  PlayStateSchema,
  PowerActionSchema,
  PodcastEpisodeSchema,
  PodcastSubscriptionSchema,
  QueuePageSchema,
  RepeatModeSchema,
  ShuffleModeSchema,
  EmptySchema,
  TrackSchema,
} from './types'
import { PermissionsSchema } from './permissions'
import { NowPlayingTagsSchema, TagFieldSchema, TagValueCountSchema, TagValueSchema } from './tags'

export const PlayerStatusSchema = z.object({
  play_state: PlayStateSchema,
  volume: z.number(),
  muted: z.boolean(),
  shuffle: ShuffleModeSchema,
  repeat: RepeatModeSchema,
  scrobbling: z.boolean(),
  stop_after_current: z.boolean(),
})
export type PlayerStatus = z.infer<typeof PlayerStatusSchema>

export const ScrobblingSchema = z.object({ scrobbling: z.boolean() })
export const StopAfterCurrentSchema = z.object({ stop_after_current: z.boolean() })
export const LfmStatusSchema = z.object({ lfm_status: LastfmStatusSchema })
export type Scrobbling = z.infer<typeof ScrobblingSchema>

export const NowPlayingStateSchema = z.object({
  track: TrackSchema.nullable(),
  list_order: z.number().nullable(),
  position_ms: z.number(),
  /** Null for a stream, which has no length. */
  duration_ms: z.number().nullable(),
  lfm_status: LastfmStatusSchema,
})
export type NowPlayingState = z.infer<typeof NowPlayingStateSchema>

export const PositionSchema = z.object({
  position_ms: z.number(),
  /** Null for a stream, which has no length. */
  duration_ms: z.number().nullable(),
})
export type Position = z.infer<typeof PositionSchema>

/** Everything the player knows about the track beyond its tags. */
export const TrackDetailsSchema = z.object({
  track_count: z.number().nullable(),
  disc_count: z.number().nullable(),
  play_count: z.number().nullable(),
  skip_count: z.number().nullable(),
  channels: z.number().nullable(),
  sample_rate: z.number().nullable(),
  bitrate: z.number().nullable(),
  publisher: z.string(),
  comment: z.string(),
  grouping: z.string(),
  rating_album: z.number().nullable(),
  encoder: z.string(),
  kind: z.string(),
  format: z.string(),
  /** Bytes; null for a stream. */
  size: z.number().nullable(),
  /** ISO-8601 UTC; null when unknown or never played. */
  date_modified: z.string().nullable(),
  last_played: z.string().nullable(),
})
export type TrackDetails = z.infer<typeof TrackDetailsSchema>

/** The output devices MusicBee can play through, and the one it is using. */
export const OutputDevicesSchema = z.object({
  active: z.string(),
  devices: z.array(z.string()),
})
export type OutputDevices = z.infer<typeof OutputDevicesSchema>

export const SystemInfoSchema = z.object({
  plugin_version: z.string(),
  protocol_version: z.number(),
})
export type SystemInfo = z.infer<typeof SystemInfoSchema>

/**
 * The auto-shutdown timer, as the event carries it.
 *
 * `action` is null when no timer is set, which is the one way the server says
 * "off"; `remaining_ms` counts from when the status was sent. The two options
 * echo what the timer was set with.
 */
export const AutoShutdownSchema = z.object({
  active: z.boolean(),
  action: PowerActionSchema.or(z.string().transform(() => 'unknown' as const)).nullable(),
  remaining_ms: z.number(),
  final_countdown: z.boolean(),
  waiting_for_track: z.boolean(),
  fade_out: z.boolean(),
  complete_last_track: z.boolean(),
})
export type AutoShutdown = z.infer<typeof AutoShutdownSchema>

/**
 * The timer as the two ops answer it, with whether this device may power off.
 *
 * Only the ops carry `power_allowed`: it is per device, and an event goes to
 * every subscriber, so its absence there means "unchanged", never "refused".
 */
export const AutoShutdownStatusSchema = AutoShutdownSchema.extend({ power_allowed: z.boolean() })
export type AutoShutdownStatus = z.infer<typeof AutoShutdownStatusSchema>

/** One artist's stored picture, absent when the server has none yet. */
export const ArtistImageSchema = ArtistEntrySchema.omit({ count: true })

/**
 * The schema that parses each op's answer.
 *
 * `satisfies` ties every key to an op name, so an op added to `OpRequests`
 * without a schema here fails the build rather than reaching the client
 * unvalidated.
 */
export const OpResponseSchemas = {
  system_info: SystemInfoSchema,
  system_auto_shutdown: AutoShutdownStatusSchema,
  system_set_auto_shutdown: AutoShutdownStatusSchema,

  player_play: EmptySchema,
  player_pause: EmptySchema,
  player_play_pause: EmptySchema,
  player_stop: EmptySchema,
  player_next: EmptySchema,
  player_previous: EmptySchema,
  player_set_scrobbling: ScrobblingSchema,
  player_set_stop_after_current: StopAfterCurrentSchema,
  player_status: PlayerStatusSchema,
  player_set_volume: z.object({ volume: z.number() }),
  player_set_mute: z.object({ muted: z.boolean() }),
  player_set_shuffle: z.object({ shuffle: ShuffleModeSchema }),
  player_set_repeat: z.object({ repeat: RepeatModeSchema }),
  player_output: OutputDevicesSchema,
  player_set_output: OutputDevicesSchema,

  track_get: TrackSchema,

  now_playing_state: NowPlayingStateSchema,
  now_playing_details: TrackDetailsSchema,
  now_playing_position: PositionSchema,
  now_playing_lyrics: LyricsSchema,
  now_playing_seek: PositionSchema,
  now_playing_set_rating: z.object({ rating: z.number().nullable() }),
  now_playing_set_lfm: z.object({ lfm_status: LastfmStatusSchema }),
  now_playing_tags: NowPlayingTagsSchema,
  /** The value read back after the commit, which is what MusicBee kept. */
  now_playing_set_tag: z.object({ src: z.string(), key: z.string(), value: TagValueSchema }),
  tag_fields: z.object({ fields: z.array(TagFieldSchema) }),
  tag_values: z.object({ key: z.string(), values: z.array(TagValueCountSchema) }),

  now_playing_list: QueuePageSchema,
  now_playing_list_play: EmptySchema,
  now_playing_list_remove: EmptySchema,
  now_playing_list_move: EmptySchema,
  now_playing_list_clear: EmptySchema,
  now_playing_queue: EmptySchema,

  podcast_subscriptions: pageSchema(PodcastSubscriptionSchema),
  podcast_subscription: PodcastSubscriptionSchema,
  podcast_episodes: pageSchema(PodcastEpisodeSchema),
  podcast_episode: PodcastEpisodeSchema,
  podcast_episode_play: EmptySchema,

  library_genres: pageSchema(GenreEntrySchema),
  library_artists: pageSchema(ArtistEntrySchema),
  library_albums: pageSchema(AlbumEntrySchema),
  library_tracks: pageSchema(TrackSchema),
  library_folder: FolderPageSchema,
  library_folder_queue: z.object({ count: z.number() }),
  library_radio: pageSchema(RadioEntrySchema),
  library_play_all: EmptySchema,
  /** `enabled` is false when nothing more will arrive: downloads are off or the store is full. */
  library_artist_images: z.object({ artists: z.array(ArtistImageSchema), enabled: z.boolean() }),
  /** How many tracks the scope selected and queued. */
  library_queue: z.object({ count: z.number() }),

  /** Only the categories that hold something. */
  media_sources: z.object({ items: z.array(MediaSourceEntrySchema) }),
  media_albums: pageSchema(AlbumEntrySchema),
  media_tracks: pageSchema(TrackSchema),
  media_queue: z.object({ count: z.number() }),

  playlist_list: pageSchema(PlaylistEntrySchema),
  playlist_play: EmptySchema,
  playlist_tracks: PlaylistPageSchema,
  playlist_create: z.object({ playlist_id: z.string(), name: z.string(), version: z.string() }),
  playlist_delete: EmptySchema,
  /** Every edit answers with the version the next read serves. */
  playlist_add_tracks: z.object({ version: z.string(), added: z.number() }),
  playlist_remove_tracks: z.object({ version: z.string(), removed: z.number() }),
  playlist_move_tracks: z.object({ version: z.string() }),
  playlist_set_tracks: z.object({ version: z.string() }),
} satisfies Record<keyof OpRequests, z.ZodType>

/** The `data` each op answers with, projected from the schemas above. */
export type OpResponses = {
  [K in keyof typeof OpResponseSchemas]: z.infer<(typeof OpResponseSchemas)[K]>
}

/**
 * Event payloads.
 *
 * Most are markers meaning "re-query" and carry `{}`; the typed ones are the
 * events that genuinely carry their new state, which is why patching from them
 * rather than refetching is correct in exactly those cases.
 *
 * `connection_changed` is this client's own, not the server's.
 */
export const EventPayloadSchemas = {
  connection_changed: z.object({ connected: z.boolean(), retrying: z.boolean() }),
  /** The server refused this browser's token. Client-side, like `connection_changed`. */
  auth_required: EmptySchema,
  queue_uncertain: EmptySchema,
  play_state_changed: z.object({ play_state: PlayStateSchema }),
  volume_changed: z.object({ volume: z.number() }),
  mute_changed: z.object({ muted: z.boolean() }),
  /**
   * The three MusicBee announces to nobody.
   *
   * They reach us from the core's poll rather than from an event, which is what
   * makes a change made in MusicBee's own window visible here at all.
   */
  shuffle_changed: z.object({ shuffle: ShuffleModeSchema }),
  repeat_changed: z.object({ repeat: RepeatModeSchema }),
  scrobbling_changed: z.object({ scrobbling: z.boolean() }),
  stop_after_current_changed: z.object({ stop_after_current: z.boolean() }),
  now_playing_changed: z.object({
    artist: z.array(z.string()),
    artist_display: z.string(),
    title: z.string(),
    album: z.string(),
    src: z.string(),
  }),
  now_playing_lyrics_changed: EmptySchema,
  now_playing_cover_changed: EmptySchema,
  now_playing_tags_changed: z.object({ src: z.string() }),
  now_playing_list_changed: EmptySchema,
  cover_cache_changed: z.object({ building: z.boolean() }),
  library_changed: z.looseObject({ head: z.string().optional() }),
  /** One category's files changed; the source says which to re-read. */
  media_changed: z.object({ source: z.string() }),
  /** A picture queued by `library_artist_images` or for the playing track was stored. */
  library_artist_image_updated: ArtistImageSchema.extend({ image_hash: z.string() }),
  /** Every stored artist picture was deleted: drop the hashes held and ask again. */
  library_artist_images_cleared: EmptySchema,
  server_shutdown: EmptySchema,
  /** Also raised by the client itself with what the handshake reported. */
  permissions_changed: PermissionsSchema,
  /** The timer was set, cancelled, moved to its next phase or fired. */
  auto_shutdown_changed: AutoShutdownSchema,
}

/** The payload each event carries, projected from the schemas above. */
export type EventPayloads = {
  [K in keyof typeof EventPayloadSchemas]: z.infer<(typeof EventPayloadSchemas)[K]>
}

/**
 * Fails the build if the two halves of the event catalog drift apart: an event
 * with a payload but no name in `WireEvent`, or a name with no payload.
 *
 * Both live here rather than beside `WireEvent` because this is the module that
 * can see both without importing itself back.
 */
type AllEventsNamed = Exclude<keyof EventPayloads, EventName> extends never ? true : never
type AllNamesTyped = Exclude<EventName, keyof EventPayloads> extends never ? true : never
const eventCatalogAgrees: AllEventsNamed & AllNamesTyped = true
void eventCatalogAgrees
