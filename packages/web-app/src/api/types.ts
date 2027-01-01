/**
 * The V6 payload shapes this app reads, as schemas.
 *
 * Mirrors `docs/protocol-v6.md`. Every shape is a zod schema named `<Name>Schema`
 * with its type inferred from it as `<Name>`, so the validator and the type can
 * never drift: there is only one definition and the type is a projection of it.
 *
 * Objects deliberately strip unknown keys rather than reject them. V6 grows
 * additively and a client that refused a field it had not heard of could never
 * be added to, so an unrecognised field is dropped, not an error.
 *
 * Enumerations stay `as const` objects with the schema derived from them, so the
 * wire spellings live in one place and a call site names a member instead of
 * retyping a literal. TypeScript's own `enum` is not an option here:
 * `erasableSyntaxOnly` rejects it.
 */

import { z } from 'zod/mini'

import { peopleFields } from './credits'

const unknownMode = z.pipe(z.string(), z.transform(() => null))
const unknownValue = z.pipe(z.string(), z.transform(() => 'unknown' as const))

export const PlayState = {
  Playing: 'playing',
  Paused: 'paused',
  Stopped: 'stopped',
  Undefined: 'undefined',
} as const
export const PlayStateSchema = z.union([
  z.enum(PlayState),
  z.pipe(z.string(), z.transform(() => PlayState.Undefined)),
])
export type PlayState = z.infer<typeof PlayStateSchema>

export const ShuffleMode = {
  Off: 'off',
  Shuffle: 'shuffle',
  AutoDj: 'autodj',
} as const
export const ShuffleModeSchema = z.union([z.enum(ShuffleMode), unknownMode])
export type ShuffleMode = NonNullable<z.infer<typeof ShuffleModeSchema>>

export const RepeatMode = {
  None: 'none',
  All: 'all',
  One: 'one',
} as const
export const RepeatModeSchema = z.union([z.enum(RepeatMode), unknownMode])
export type RepeatMode = NonNullable<z.infer<typeof RepeatModeSchema>>

export const LastfmStatus = {
  Normal: 'normal',
  Love: 'love',
  Ban: 'ban',
} as const
export const LastfmStatusSchema = z.union([z.enum(LastfmStatus), unknownMode])
export type LastfmStatus = NonNullable<z.infer<typeof LastfmStatusSchema>>

/**
 * What the auto-shutdown timer does when it runs out.
 *
 * `Stop` needs only what stopping playback needs; the other three need this
 * device ticked under Access in the plugin's settings.
 */
export const PowerAction = {
  Stop: 'stop',
  Close: 'close',
  Sleep: 'sleep',
  Shutdown: 'shutdown',
} as const
export const PowerActionSchema = z.enum(PowerAction)
export const TimerActionSchema = z.union([PowerActionSchema, unknownValue])
export type PowerAction = z.infer<typeof PowerActionSchema>

/** Note `AddAll` is `add_all`: V6 is snake_case where V4 spelled it `add-all`. */
export const QueueMode = {
  Next: 'next',
  Last: 'last',
  Now: 'now',
  AddAll: 'add_all',
} as const
export const QueueModeSchema = z.enum(QueueMode)
export type QueueMode = z.infer<typeof QueueModeSchema>

export const LyricsType = {
  Synced: 'synced',
  Plain: 'plain',
  None: 'none',
} as const
export const LyricsTypeSchema = z.union([z.enum(LyricsType), unknownValue])
export type LyricsType = z.infer<typeof LyricsTypeSchema>

/**
 * The protocol's error codes.
 *
 * `StaleList` is the one the queue acts on rather than merely reports: it means
 * the list moved under a mutation and the page has to be re-read.
 */
export const ErrorCode = {
  MalformedFrame: 'malformed_frame',
  UnsupportedVersion: 'unsupported_version',
  MissingField: 'missing_field',
  InvalidField: 'invalid_field',
  UnknownOp: 'unknown_op',
  HandshakeRequired: 'handshake_required',
  PairingRequired: 'pairing_required',
  InvalidCode: 'invalid_code',
  RateLimited: 'rate_limited',
  NotAllowed: 'not_allowed',
  TooManyConnections: 'too_many_connections',
  Forbidden: 'forbidden',
  InvalidToken: 'invalid_token',
  QueueUncertain: 'queue_uncertain',
  StaleList: 'stale_list',
  StaleTrack: 'stale_track',
  Internal: 'internal_error',
  NotFound: 'not_found',
  PreconditionFailed: 'precondition_failed',
  Unavailable: 'unavailable',
} as const
export const ErrorCodeSchema = z.enum(ErrorCode)
export type ErrorCode = z.infer<typeof ErrorCodeSchema>

/**
 * The error half of a failed response.
 *
 * The code is left as a plain string when it is one this build has not heard of.
 * Refusing to parse an error would turn a server that reported a problem into a
 * client that reports nothing, which is the worse of the two failures.
 */
export const V6ErrorSchema = z.object({
  code: z.union([ErrorCodeSchema, z.string()]),
  message: z.string(),
  field: z.optional(z.string()),
  retry_after_ms: z.optional(z.number()),
})
export type V6Error = z.infer<typeof V6ErrorSchema>

/**
 * Ops that answer `{}`.
 *
 * Loose rather than strict: the reply to a command is an empty object today and
 * may carry something later, and a setter is not the place to start failing.
 */
export const EmptySchema = z.looseObject({})
export type Empty = z.infer<typeof EmptySchema>

/** The canonical track, uniform across every domain that returns one. */
export const TrackSchema = z.object({
  src: z.string(),
  ...peopleFields,
  title: z.string(),
  album: z.string(),
  album_artist: z.string(),
  track_no: z.number(),
  disc_no: z.number(),
  genre: z.array(z.string()),
  composer: z.prefault(peopleFields.composer, []),
  year: z.nullable(z.number()),
  /** The first release's year; absent from a plugin that predates it. */
  original_year: z.nullish(z.number()),
  duration_ms: z.nullable(z.number()),
  rating: z.nullable(z.number()),
  date_added: z.nullable(z.string()),
  /** Album-level content hash; absent when no cached cover exists. */
  cover_hash: z.optional(z.string()),
})
export type Track = z.infer<typeof TrackSchema>

/** A queue entry: a track plus the three indices the queue ops speak in. */
export const QueueItemSchema = z.extend(TrackSchema, {
  /** The absolute storage index. This is the key every mutation takes. */
  order: z.number(),
  /** Display rank within the returned window. */
  position: z.number(),
  /** Rank in shuffle play order; -1 once the track has been played. */
  play_position: z.number(),
})
export type QueueItem = z.infer<typeof QueueItemSchema>

/**
 * The shared pagination envelope.
 *
 * A function rather than a schema constant, because the envelope is generic over
 * its item: `pageSchema(TrackSchema)` is the schema, `Page<Track>` the type.
 */
export function pageSchema<T extends z.ZodMiniType>(
  item: T,
): z.ZodMiniObject<{ total: z.ZodMiniNumber; offset: z.ZodMiniNumber; items: z.ZodMiniArray<T> }> {
  return z.object({
    total: z.number(),
    offset: z.number(),
    items: z.array(item),
  })
}

export interface Page<T> {
  total: number
  offset: number
  items: T[]
}

/** A queue page also carries the version its `order` values are valid against: opaque, compared for equality. */
export const QueuePageSchema = z.extend(pageSchema(QueueItemSchema), {
  version: z.string(),
  /** The run time; absent unless `totals` was asked for. */
  total_duration_ms: z.nullish(z.number()),
})
export type QueuePage = z.infer<typeof QueuePageSchema>

/** Which column a playlist search reads. `Any` takes all three. */
export const QueryField = {
  Any: 'any',
  Title: 'title',
  Artist: 'artist',
  Album: 'album',
} as const
export type QueryField = (typeof QueryField)[keyof typeof QueryField]

/** A playlist entry: a track plus where it sits and where it is shown. */
export const PlaylistTrackSchema = z.extend(TrackSchema, {
  /** Place in the playlist. Absolute, and the key a mutation takes. */
  order: z.number(),
  /** Rank among the rows returned, which a search makes differ from `order`. */
  position: z.number(),
})
export type PlaylistTrack = z.infer<typeof PlaylistTrackSchema>

export const PlaylistPageSchema = z.extend(pageSchema(PlaylistTrackSchema), {
  name: z.string(),
  version: z.string(),
  /** False for an auto playlist, which is a rule rather than a list. */
  editable: z.boolean(),
  /** Summed over what `total` counts; absent unless `totals` was asked for. */
  total_duration_ms: z.nullish(z.number()),
})
export type PlaylistPage = z.infer<typeof PlaylistPageSchema>

/**
 * A podcast subscription.
 *
 * `image_hash` is absent when the feed has no art, and names the same
 * content-addressed store album covers come from, so `coverUrl` renders it.
 */
export const PodcastSubscriptionSchema = z.object({
  id: z.string(),
  title: z.string(),
  grouping: z.string(),
  genre: z.string(),
  description: z.string(),
  downloaded_count: z.number(),
  episode_count: z.number(),
  image_hash: z.nullish(z.string()),
})
export type PodcastSubscription = z.infer<typeof PodcastSubscriptionSchema>

/** One episode. `index` is its place in the subscription, and the only key. */
export const PodcastEpisodeSchema = z.object({
  index: z.number(),
  id: z.string(),
  title: z.string(),
  date: z.nullish(z.string()),
  description: z.string(),
  duration_ms: z.nullish(z.number()),
  is_downloaded: z.boolean(),
  has_been_played: z.boolean(),
  /** Where the episode is now: the feed URL, or a local path once downloaded. */
  url: z.string(),
  author: z.string(),
})
export type PodcastEpisode = z.infer<typeof PodcastEpisodeSchema>

export const PlaylistEntrySchema = z.object({
  playlist_id: z.string(),
  name: z.string(),
  /** False for an auto playlist, which is a rule rather than a list. */
  editable: z.boolean(),
})
export type PlaylistEntry = z.infer<typeof PlaylistEntrySchema>

export const LyricLineSchema = z.object({
  text: z.string(),
  at_ms: z.optional(z.number()),
})
export type LyricLine = z.infer<typeof LyricLineSchema>

export const LyricsSchema = z.object({
  type: LyricsTypeSchema,
  lines: z.array(LyricLineSchema),
})
export type Lyrics = z.infer<typeof LyricsSchema>

