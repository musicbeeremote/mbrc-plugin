import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { QueueMode } from '../api/types'

import { QUEUED_NOTICE_MS, noteQueued, useQueuedNotice } from './queuedNotice'

beforeEach(() => {
  vi.useFakeTimers()
})

afterEach(() => {
  vi.runAllTimers()
  vi.useRealTimers()
})

describe('the queued notice', () => {
  it('shows the count for play next and add to queue, then goes', () => {
    const notice = useQueuedNotice()

    noteQueued(12, QueueMode.Last)
    expect(notice.value).toStrictEqual({ count: 12 })

    vi.advanceTimersByTime(QUEUED_NOTICE_MS)
    expect(notice.value).toBeNull()

    noteQueued(1, QueueMode.Next)
    expect(notice.value).toStrictEqual({ count: 1 })
  })

  // Both start playback, which is heard and announced as the new track.
  it('stays quiet for placements that change the track', () => {
    noteQueued(3, QueueMode.Now)
    noteQueued(40, QueueMode.AddAll)

    expect(useQueuedNotice().value).toBeNull()
  })

  it('restarts for a second placement, as a new notice even at the same count', () => {
    const notice = useQueuedNotice()
    noteQueued(2, QueueMode.Last)
    const first = notice.value
    vi.advanceTimersByTime(QUEUED_NOTICE_MS - 1)

    noteQueued(2, QueueMode.Last)
    vi.advanceTimersByTime(QUEUED_NOTICE_MS - 1)

    expect(notice.value).not.toBe(first)
    expect(notice.value).toStrictEqual({ count: 2 })
  })
})
