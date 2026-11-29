/**
 * "Queued N tracks", briefly, after a placement that leaves the track playing.
 *
 * Play now and play all from here change the track, which is heard and already
 * announced. Play next and add to queue change nothing on screen, so without a
 * word back a tap reads as a tap that missed. The view that queued calls
 * `noteQueued` once the server has accepted the tracks; App.vue shows and
 * announces it.
 */

import { shallowRef } from 'vue'
import type { ShallowRef } from 'vue'

import { QueueMode } from '../api/types'

/** Long enough to read a short line, short enough not to cover a row for long. */
export const QUEUED_NOTICE_MS = 3000

/** A fresh object per placement, so queueing the same count twice still shows twice. */
export interface QueuedNotice {
  count: number
}

const notice = shallowRef<QueuedNotice | null>(null)
let hide: ReturnType<typeof setTimeout> | undefined = undefined

export function noteQueued(count: number, mode: QueueMode): void {
  if (mode === QueueMode.Now || mode === QueueMode.AddAll) return
  clearTimeout(hide)
  notice.value = { count }
  hide = setTimeout(() => (notice.value = null), QUEUED_NOTICE_MS)
}

export function useQueuedNotice(): ShallowRef<QueuedNotice | null> {
  return notice
}
