import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, expect, test, vi } from 'vitest'

import { call, lastCall } from '../api/fake-client'
import { FolderPageSchema } from '../api/folders'
import { Op } from '../api/ops'
import { OpError } from '../api/parse'
import { ErrorCode, QueueMode } from '../api/types'
import { useFoldersStore } from './folders'
import { usePermissionsStore } from './permissions'

vi.mock(import('../api/client'), () => import('../api/fake-client'))

const child = { kind: 'folder', folder_id: 'a/?#', name: 'Jazz' }
const first = {
  breadcrumbs: [{ folder_id: null, name: 'Folders' }],
  offset: 0,
  total: 3,
  folder_count: 2,
  version: 'v1',
  items: [child],
}

beforeEach(() => {
  setActivePinia(createPinia())
  call.mockReset()
})

test('counts skipped future rows when requesting the next page', async () => {
  const store = useFoldersStore()
  call.mockResolvedValueOnce(FolderPageSchema.parse({ ...first, items: [child, { kind: 'future' }] }))
  call.mockResolvedValueOnce({ ...first, offset: 2 })
  await store.open(null)

  expect(lastCall()[1]).not.toHaveProperty('folder_id')
  expect(store.items).toStrictEqual([child])

  await store.load()

  expect(lastCall()[1]).toMatchObject({ version: 'v1', offset: 2 })
  expect(store.hasMore).toBe(false)
  expect(FolderPageSchema.safeParse({ ...first, items: [{ kind: 'track' }] }).success).toBe(false)
})

test('ignores a late parent response and restarts a stale child page without playback', async () => {
  const store = useFoldersStore()
  const pendingReads: ((page: unknown) => void)[] = []
  const pending = new Promise((resolve) => { pendingReads.push(resolve) })
  call.mockReturnValueOnce(pending).mockResolvedValueOnce(first)
  const root = store.open(null)
  await store.open(child.folder_id)
  pendingReads[0]?.({ ...first, version: 'old' })
  await root

  expect(store.page?.version).toBe('v1')

  call.mockRejectedValueOnce(new OpError({ code: ErrorCode.StaleList, message: 'stale' }))
    .mockResolvedValueOnce({ ...first, version: 'v2' })
  await store.load()

  expect(store.items).toStrictEqual([child])
  expect(store.page?.version).toBe('v2')
  expect(lastCall()[1]).toStrictEqual({ folder_id: child.folder_id, offset: 0, limit: 100 })
  expect(call.mock.calls.every(([op]) => op === Op.LibraryFolder)).toBe(true)
})

test('distinguishes deleted folders from temporary failures', async () => {
  const store = useFoldersStore()
  call.mockRejectedValueOnce(new OpError({ code: ErrorCode.NotFound, message: 'gone' }))
  await store.open('gone')

  expect(store.missing).toBe(true)

  call.mockRejectedValueOnce(new OpError({ code: ErrorCode.Unavailable, message: 'busy' }))
  await store.open(null)

  expect(store.missing).toBe(false)
  expect(store.failure).toBe('busy')

  call.mockResolvedValueOnce(first)
  await store.load()

  expect(store.failure).toBeUndefined()
})

test('requires advertised scope actions and never retries a stale mutation', async () => {
  const store = useFoldersStore()
  call.mockResolvedValueOnce(first)
  await store.open('music')
  await store.queue('recursive', QueueMode.Last)
  usePermissionsStore().operations = new Set([Op.LibraryFolderQueue])
  call.mockResolvedValueOnce({ count: 15 })

  await expect(store.queue('recursive', QueueMode.Last)).resolves.toBe(15)
  expect(lastCall()).toStrictEqual([Op.LibraryFolderQueue, {
    folder_id: 'music', version: 'v1', scope: 'recursive', mode: QueueMode.Last,
  }])

  const stale = new OpError({ code: ErrorCode.StaleList, message: 'stale' })
  call.mockRejectedValueOnce(stale).mockResolvedValueOnce(first)

  await expect(store.queue('direct', QueueMode.AddAll, 'opaque')).rejects.toBe(stale)
  expect(call.mock.calls[2]?.[1]).toMatchObject({ scope: 'direct', play: 'opaque' })
  expect(call.mock.calls.map(([op]) => op)).toStrictEqual([Op.LibraryFolder, Op.LibraryFolderQueue, Op.LibraryFolderQueue, Op.LibraryFolder])
})

test('automatically advances past an entire page of unknown kinds', async () => {
  const store = useFoldersStore()
  call.mockResolvedValueOnce({ ...first, items: [null, null] })
    .mockResolvedValueOnce({ ...first, offset: 2 })
  await store.open(null)

  expect(lastCall()[1]).toMatchObject({ version: 'v1', offset: 2 })
  expect(store.items).toStrictEqual([child])
  expect(store.hasMore).toBe(false)
})

test('retries indexing after changes and cancels pending retries on navigation', async () => {
  vi.useFakeTimers()
  try {
    const store = useFoldersStore()
    const busy = new OpError({ code: ErrorCode.Unavailable, message: 'busy' })
    call.mockRejectedValueOnce(busy).mockResolvedValueOnce(first)
    await store.open('music')
    await vi.advanceTimersByTimeAsync(500)

    expect(store.failure).toBeUndefined()
    expect(store.items).toStrictEqual([child])

    call.mockRejectedValueOnce(busy)
    await store.open('music')
    store.reset()
    await vi.advanceTimersByTimeAsync(10_000)

    expect(call).toHaveBeenCalledTimes(3)
  } finally {
    vi.useRealTimers()
  }
})

test('scroll restoration requires the same history entry, folder and library', async () => {
  const store = useFoldersStore()
  call.mockResolvedValue({ ...first, library_id: 'a' })
  await store.open(null)
  store.savePosition(1, 200)
  await store.open('music')

  expect(store.scrollPosition(1)).toBe(0)

  await store.open(null)

  expect(store.scrollPosition(1)).toBe(200)
  expect(store.scrollPosition(2)).toBe(0)

  call.mockResolvedValueOnce({ ...first, library_id: 'b' })
  await store.open(null)

  expect(store.scrollPosition(1)).toBe(0)
})
