import type { QueueMode } from './types'

export type EpisodeMode = Exclude<QueueMode, 'add_all'>
export type QueuePlacement =
  | { mode: QueueMode; play?: never }
  | { mode: 'now' | 'add_all'; play: string }

export function queuePlacement(mode: QueueMode, play?: string): QueuePlacement {
  if (play === undefined) return { mode }
  if ((mode === 'now' || mode === 'add_all') && play.trim()) return { mode, play }
  throw new TypeError('play')
}
