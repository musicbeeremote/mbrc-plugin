import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { call, lastCall } from '../api/fake-client'

import { OpError } from '../api/parse'
import { ErrorCode } from '../api/types'

import { useQueueStore } from './queue'
import { page } from './queue.fixtures'

vi.mock(import('../api/client'), () => import('../api/fake-client'))

beforeEach(() => {
  setActivePinia(createPinia())
  call.mockReset()
})

describe('reading a long queue', () => {
  // The view held one page and called that the queue: a count saying 800 over a
  // list that stopped at 200.
  it('continues past the first page instead of stopping at it', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(200, 500))
    await queue.load()

    expect(queue.items).toHaveLength(200)
    expect(queue.hasMore).toBe(true)

    await queue.load(true)

    expect(lastCall()[1]).toMatchObject({ offset: 200 })
    expect(queue.items).toHaveLength(400)
  })

  it('uses larger pages for full searches and advances by the actual response size', async () => {
    const queue = useQueueStore()
    call.mockResolvedValueOnce(page(200, 1250))
    call.mockResolvedValueOnce(page(900, 1250, { offset: 200 }))
    call.mockResolvedValueOnce(page(150, 1250, { offset: 1100 }))

    await queue.load()

    expect(lastCall()[1]).toMatchObject({ offset: 0, limit: 200 })

    await queue.loadAll()

    expect(call.mock.calls[1]?.[1]).toMatchObject({ offset: 200, limit: 1000 })
    expect(lastCall()[1]).toMatchObject({ offset: 1100, limit: 1000 })
    expect(queue.items).toHaveLength(1250)
  })

  it('knows when it holds the whole of it', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(12, 12))
    await queue.load()

    expect(queue.hasMore).toBe(false)
  })

  // `order` only means what it meant while the list it came from still held, so
  // a page from a moved list cannot be stitched onto the rows already shown.
  it('starts over when the list moved between pages', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(200, 500, { version: 'v1' }))
    await queue.load()

    call.mockResolvedValue(page(3, 3, { version: 'v2' }))
    await queue.load(true)

    expect(queue.items).toHaveLength(3)
    expect(queue.stale).toBe(true)
    expect(queue.version).toBe('v2')
  })
})

describe('a mutation the server refuses', () => {
  // The notice was set before the re-read that clears it, so the one thing it
  // exists to explain - the list being redrawn from under the user - never said
  // anything.
  it('leaves the notice up after the re-read', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(3, 3, { version: 'v1' }))
    await queue.load()

    call.mockRejectedValueOnce(new OpError({ code: ErrorCode.StaleList, message: 'stale' }))
    call.mockResolvedValue(page(4, 4, { version: 'v2' }))
    await queue.remove([0])

    expect(queue.stale).toBe(true)
  })

  // A batch the host refused part way may have removed some tracks, and the
  // user was never told that the rest are still there.
  it('says why and re-reads when the refusal is not a stale list', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(3, 3, { version: 'v1' }))
    await queue.load()

    call.mockRejectedValueOnce(new OpError({ code: ErrorCode.Internal, message: 'host refused' }))
    call.mockResolvedValue(page(2, 2, { version: 'v2' }))
    await queue.remove([0, 2])

    expect(queue.failure).toBe('host refused')
    expect(queue.failedRead).toBe(false)
    expect(queue.stale).toBe(false)
    expect(queue.version).toBe('v2')
  })

  it('drops the failure once the queue reads cleanly again', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(3, 3, { version: 'v1' }))
    await queue.load()
    call.mockRejectedValueOnce(new OpError({ code: ErrorCode.Internal, message: 'host refused' }))
    call.mockResolvedValue(page(2, 2, { version: 'v2' }))
    await queue.remove([0])

    await queue.load()

    expect(queue.failure).toBe('')
  })
})

describe('removing tracks', () => {
  it('sends every picked order in one request with the version it was read at', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(3, 3, { version: 'v4' }))
    await queue.load()

    call.mockResolvedValue({})
    await queue.remove([0, 2])

    expect(call).toHaveBeenCalledWith('now_playing_list_remove', { orders: [0, 2], version: 'v4' })
  })

  // The server refuses an empty batch, so asking would only turn a no-op into an error.
  it('sends nothing for an empty selection', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(3, 3, { version: 'v4' }))
    await queue.load()
    call.mockClear()

    await queue.remove([])

    expect(call).not.toHaveBeenCalled()
  })
})

describe('clearing the queue', () => {
  it('sends the version the page was read at', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(3, 3, { version: 'v7' }))
    await queue.load()

    call.mockResolvedValue({})
    await queue.clear()

    expect(call).toHaveBeenCalledWith('now_playing_list_clear', { version: 'v7' })
  })

  // The list the user meant to discard is not the list the server now holds, so
  // the refusal has to reach the view rather than be retried over the new one.
  it('reports a queue that moved rather than clearing the new one', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(3, 3, { version: 'v1' }))
    await queue.load()

    call.mockRejectedValueOnce(new OpError({ code: ErrorCode.StaleList, message: 'stale' }))
    call.mockResolvedValue(page(5, 5, { version: 'v2' }))
    await queue.clear()

    expect(queue.stale).toBe(true)
    expect(queue.items).toHaveLength(5)
  })
})

describe('queue run time', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    call.mockReset()
  })

  /** The sum describes the whole queue, so a second page must not re-ask. */
  it('asks for the run time when reading from the start, not when appending', async () => {
    const queue = useQueueStore()
    call.mockResolvedValueOnce({ ...page(200, 400), total_duration_ms: 900_000 })
    await queue.load()

    expect(lastCall()[1]).toMatchObject({ totals: true })
    expect(queue.totalDurationMs).toBe(900_000)

    call.mockResolvedValueOnce(page(200, 400))
    await queue.load(true)

    expect(lastCall()[1].totals).toBeUndefined()
    expect(queue.totalDurationMs).toBe(900_000)
  })

  /** An older core answers the page without the sum; the header shows none. */
  it('holds no run time when the server reports none', async () => {
    const queue = useQueueStore()
    call.mockResolvedValueOnce(page(1, 1))
    await queue.load()

    expect(queue.totalDurationMs).toBe(0)
  })
})
