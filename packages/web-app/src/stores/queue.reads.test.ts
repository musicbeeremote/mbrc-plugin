import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { call, handler, on } from '../api/fake-client'

import { useQueueStore } from './queue'
import { page } from './queue.fixtures'

vi.mock(import('../api/client'), () => import('../api/fake-client'))

/** A promise the test settles by hand, standing in for a read still on the wire. */
function held() {
  const hands: { resolve: (value: unknown) => void; reject: (error: unknown) => void } = {
    resolve: () => undefined,
    reject: () => undefined,
  }
  const promise = new Promise((resolve, reject) => {
    hands.resolve = resolve
    hands.reject = reject
  })
  return { promise, ...hands }
}

beforeEach(() => {
  setActivePinia(createPinia())
  call.mockReset()
  on.mockReset()
})

describe('a burst of change events', () => {
  // A batch remove of four tracks arrives as four events within milliseconds,
  // and each would otherwise start its own read of the whole queue.
  it('collapses into the running read plus one trailing read', async () => {
    const queue = useQueueStore()
    queue.bind()
    const changed = handler('now_playing_list_changed')

    const first = held()
    call.mockReturnValueOnce(first.promise)
    call.mockResolvedValue(page(3, 3, { version: 'v5' }))

    for (let i = 0; i < 4; i += 1) changed()
    first.resolve(page(3, 3, { version: 'v1' }))
    await vi.waitFor(() => expect(queue.version).toBe('v5'))

    expect(call).toHaveBeenCalledTimes(2)
  })

  // The trailing read was skipped when the first one threw, leaving the list at
  // a version the events had already moved past.
  it('still makes the trailing read when the running one fails', async () => {
    const queue = useQueueStore()
    queue.bind()
    const changed = handler('now_playing_list_changed')

    const first = held()
    call.mockReturnValueOnce(first.promise)
    call.mockResolvedValue(page(3, 3, { version: 'v5' }))

    changed()
    changed()
    first.reject(new Error('timed out'))
    await vi.waitFor(() => expect(queue.version).toBe('v5'))

    expect(queue.failure).toBe('')
  })

  it('shows a failed read that nothing came after', async () => {
    const queue = useQueueStore()
    queue.bind()
    call.mockRejectedValue(new Error('timed out'))

    handler('now_playing_list_changed')()

    await vi.waitFor(() => expect(queue.failure).toBe('Error: timed out'))
  })

  it('reads once when nothing arrives while it runs', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(3, 3, { version: 'v2' }))

    await queue.load()

    expect(call).toHaveBeenCalledTimes(1)
  })
})

describe('the first read', () => {
  // A 500 on the first read left an empty list and no error, which the view
  // showed as "The queue is empty."
  it('shows its failure and leaves the queue unread', async () => {
    const queue = useQueueStore()
    call.mockRejectedValue(new Error('HTTP 500'))

    await queue.load()

    expect(queue.failure).toBe('Error: HTTP 500')
    expect(queue.loaded).toBe(false)
  })

  it('clears the failure once a retry lands', async () => {
    const queue = useQueueStore()
    call.mockRejectedValueOnce(new Error('HTTP 500'))
    await queue.load()
    call.mockResolvedValue(page(3, 3))

    await queue.load()

    expect(queue.failure).toBe('')
    expect(queue.loaded).toBe(true)
    expect(queue.items).toHaveLength(3)
  })
})

describe('switching to Up next', () => {
  it('stays on the full list when the read fails, and says it was a read', async () => {
    const queue = useQueueStore()
    call.mockResolvedValueOnce(page(3, 3))
    await queue.load()
    call.mockRejectedValue(new Error('HTTP 500'))

    await queue.setView(true)

    expect(queue.upNext).toBe(false)
    expect(queue.failure).toBe('Error: HTTP 500')
    expect(queue.failedRead).toBe(true)
  })
})

describe('reading the whole queue', () => {
  // Asked while a page was loading, it read nothing more: a search matched only
  // the rows already held, and select all picked part of the queue as the whole.
  it('waits out a read already running instead of stopping at it', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(200, 400))
    await queue.load()

    const running = held()
    call.mockReturnValueOnce(running.promise)
    const scrolled = queue.load(true)
    const all = queue.loadAll()
    call.mockResolvedValue(page(100, 400, { offset: 300 }))
    running.resolve(page(100, 400, { offset: 200 }))
    await Promise.all([scrolled, all])

    expect(queue.items).toHaveLength(400)
  })
})

describe('reading up to a row', () => {
  it('stops at the page that holds it', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(200, 1000))
    await queue.load()
    call.mockResolvedValueOnce(page(200, 1000, { offset: 200 }))
    call.mockResolvedValueOnce(page(200, 1000, { offset: 400 }))

    await queue.loadUntil(() => queue.items.some((item) => item.order === 450))

    expect(queue.items).toHaveLength(600)
    expect(call).toHaveBeenCalledTimes(3)
  })

  it('reads nothing when the row is already held', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(200, 1000))
    await queue.load()

    await queue.loadUntil(() => queue.items.some((item) => item.order === 10))

    expect(call).toHaveBeenCalledTimes(1)
  })

  // The re-read leaves fewer rows than were held, which read as the end of the
  // queue: the jump then said the playing track was not in the list.
  it('reads on after the queue changes under it', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(200, 1000))
    await queue.load()
    call.mockResolvedValueOnce(page(200, 1000, { offset: 200 }))
    await queue.load(true)
    call.mockResolvedValueOnce(page(200, 1000, { offset: 400, version: 'v2' }))
    call.mockResolvedValueOnce(page(200, 1000, { version: 'v2' }))
    call.mockResolvedValueOnce(page(200, 1000, { offset: 200, version: 'v2' }))
    call.mockResolvedValueOnce(page(200, 1000, { offset: 400, version: 'v2' }))

    await queue.loadUntil(() => queue.items.some((item) => item.order === 450))

    expect(queue.items).toHaveLength(600)
    expect(queue.version).toBe('v2')
  })

  it('stops at the end of a queue that never holds it', async () => {
    const queue = useQueueStore()
    call.mockResolvedValue(page(200, 300))
    await queue.load()
    call.mockResolvedValue(page(100, 300, { offset: 200 }))

    await queue.loadUntil(() => false)

    expect(queue.items).toHaveLength(300)
    expect(call).toHaveBeenCalledTimes(2)
  })
})

describe('a page that crosses a read from the start', () => {
  // Switching to Up next keeps the version, so only the order of the replies
  // tells the late page apart from one that belongs to the new list.
  it('drops a late page rather than stitching it onto the new list', async () => {
    const queue = useQueueStore()
    call.mockResolvedValueOnce(page(2, 6))
    await queue.load()

    const late = held()
    call.mockReturnValueOnce(late.promise)
    const appending = queue.load(true)
    call.mockResolvedValueOnce(page(3, 3))
    await queue.setView(true)
    late.resolve(page(2, 6, { offset: 2 }))
    await appending

    expect(queue.items.map((t) => t.order)).toStrictEqual([0, 1, 2])
    expect(queue.total).toBe(3)
  })
})
