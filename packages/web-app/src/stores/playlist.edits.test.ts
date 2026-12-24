import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { call, lastCall } from '../api/fake-client'

import { OpError } from '../api/parse'
import { ErrorCode } from '../api/types'

import { usePlaylistStore } from './playlist'
import { page } from './playlist.fixtures'

vi.mock(import('../api/client'), () => import('../api/fake-client'))

describe('playlist edits', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    call.mockReset()
  })

  async function opened() {
    call.mockResolvedValueOnce(page(5, 5))
    const store = usePlaylistStore()
    await store.load('playlist://x')
    return store
  }

  function sent(op: string): Record<string, unknown> | undefined {
    return call.mock.calls.find(([name]) => name === op)?.[1]
  }

  /** The version is what lets the server refuse orders read from a list that moved. */
  it('removes by order from the open playlist, with the version it was read at', async () => {
    const store = await opened()
    call.mockResolvedValueOnce({ version: 'def456', removed: 2 })
    call.mockResolvedValueOnce({ ...page(3, 3), version: 'def456' })
    await store.remove([3, 1])

    expect(sent('playlist_remove_tracks')).toStrictEqual({
      playlist_id: 'playlist://x',
      version: 'abc123',
      orders: [3, 1],
    })
    expect(lastCall()[0]).toBe('playlist_tracks')
    expect(store.total).toBe(3)
    expect(store.version).toBe('def456')
  })

  it('does not reload the old playlist while the next one is opening', async () => {
    const store = await opened()
    call.mockResolvedValueOnce({ version: 'edited' })
    const removal = store.remove([0])
    let finish: () => void = () => undefined
    call.mockReturnValueOnce(
      new Promise((resolve) => {
        finish = () => resolve(page(2, 2))
      }),
    )
    const opening = store.load('playlist://next')
    await removal
    finish()
    await opening

    expect(call).toHaveBeenCalledTimes(3)
    expect(store.playlistId).toBe('playlist://next')
    expect(store.total).toBe(2)
  })

  it('moves one track so it lands at the order it was dropped on', async () => {
    const store = await opened()
    call.mockResolvedValueOnce({ version: 'def456' })
    call.mockResolvedValueOnce(page(5, 5))
    await store.move(0, 3)

    expect(sent('playlist_move_tracks')).toMatchObject({ orders: [0], to: 3 })
  })

  it('reads the playlist again and says so when it changed under an edit', async () => {
    const store = await opened()
    call.mockRejectedValueOnce(new OpError({ code: ErrorCode.StaleList, message: 'stale' }))
    call.mockResolvedValueOnce(page(4, 4))
    await store.remove([0])

    expect(store.stale).toBe(true)
    expect(store.failure).toBe('')
    expect(store.total).toBe(4)
  })

  it('says why when an edit is refused for another reason', async () => {
    const store = await opened()
    call.mockRejectedValueOnce(new OpError({ code: ErrorCode.Unavailable, message: 'auto' }))
    call.mockResolvedValueOnce(page(5, 5))
    await store.remove([0])

    expect(store.failure).toBe('auto')
    expect(store.stale).toBe(false)
  })

  it('keeps the editable flag the page reported', async () => {
    call.mockResolvedValueOnce({ ...page(1, 1), editable: false })
    const store = usePlaylistStore()
    await store.load('auto://x')

    expect(store.editable).toBe(false)
  })

  it('appends a scope to another playlist without reading the open one', async () => {
    const store = await opened()
    call.mockResolvedValueOnce({ version: 'v', added: 12 })
    const added = await store.addTo('playlist://other', { artist: 'Caravan' })

    expect(added).toBe(12)
    expect(lastCall()).toStrictEqual([
      'playlist_add_tracks',
      { playlist_id: 'playlist://other', artist: 'Caravan' },
    ])
  })

  it('reads the open playlist again when it is the one that grew', async () => {
    const store = await opened()
    call.mockResolvedValueOnce({ version: 'v', added: 1 })
    call.mockResolvedValueOnce(page(6, 6))
    await store.addTo('playlist://x', { srcs: ['/new.mp3'] })

    expect(store.total).toBe(6)
  })

  /** Saving the queue names it rather than sending every path it holds. */
  it('creates a playlist from the queue and lists it', async () => {
    const store = usePlaylistStore()
    call.mockResolvedValueOnce({ playlist_id: 'C:/p/Tonight.mbp', name: 'Tonight', version: 'v' })
    call.mockResolvedValueOnce({ total: 0, offset: 0, items: [] })
    const url = await store.create('Tonight', { source: { now_playing: true } })

    expect(url).toBe('C:/p/Tonight.mbp')
    expect(sent('playlist_create')).toStrictEqual({ name: 'Tonight', now_playing: true })
    expect(lastCall()[0]).toBe('playlist_list')
  })

  it('files a new playlist in the folder it was made from', async () => {
    const store = usePlaylistStore()
    call.mockResolvedValueOnce({ playlist_id: 'u', name: 'n', version: 'v' })
    call.mockResolvedValueOnce({ total: 0, offset: 0, items: [] })
    await store.create('Road', { folder: 'Trips' })

    expect(sent('playlist_create')).toStrictEqual({ name: 'Road', folder: 'Trips' })
  })

  /** The playlist exists, so saying otherwise would invite making it twice. */
  it('reports a created playlist as created even when the list cannot be read again', async () => {
    const store = usePlaylistStore()
    call.mockResolvedValueOnce({ playlist_id: 'C:/p/New.mbp', name: 'New', version: 'v' })
    call.mockRejectedValueOnce(new Error('offline'))

    await expect(store.create('New')).resolves.toBe('C:/p/New.mbp')
  })

  it('refreshes a stale delete once without replaying it', async () => {
    const store = await opened()
    call.mockRejectedValueOnce(new OpError({ code: ErrorCode.StaleList, message: 'stale' }))
    call.mockResolvedValueOnce({ ...page(3, 3), version: 'changed' })

    await expect(store.deletePlaylist('playlist://x')).resolves.toBe(false)
    expect(store.stale).toBe(true)
    expect(store.version).toBe('changed')
    expect(call.mock.calls.map(([op]) => op)).toStrictEqual([
      'playlist_tracks',
      'playlist_delete',
      'playlist_tracks',
    ])
  })

  it('deletes a playlist that could not be loaded, without a version', async () => {
    const store = usePlaylistStore()
    call.mockRejectedValueOnce(new Error('unreadable'))

    await expect(store.load('playlist://x')).rejects.toThrow('unreadable')

    call.mockResolvedValueOnce({})
    call.mockResolvedValueOnce({ total: 0, offset: 0, items: [] })

    await expect(store.deletePlaylist('playlist://x')).resolves.toBe(true)
    expect(sent('playlist_delete')).toStrictEqual({ playlist_id: 'playlist://x' })
  })

  it('says why a playlist that could not be loaded was not deleted', async () => {
    const store = usePlaylistStore()
    call.mockRejectedValueOnce(new Error('unreadable'))

    await expect(store.load('playlist://x')).rejects.toThrow('unreadable')

    call.mockRejectedValueOnce(new OpError({ code: ErrorCode.Internal, message: 'host refused' }))

    await expect(store.deletePlaylist('playlist://x')).resolves.toBe(false)
    expect(store.failure).toBe('host refused')
  })

  it('refreshes after a partial append and keeps the original error', async () => {
    const store = await opened()
    call.mockRejectedValueOnce(new Error('partial'))
    call.mockResolvedValueOnce(page(6, 6))

    await expect(store.addTo('playlist://x', { srcs: ['a', 'b'] })).rejects.toThrow('partial')
    expect(store.total).toBe(6)
    expect(call).toHaveBeenCalledTimes(3)
  })

  it('keeps the open playlist and says why when a delete is refused', async () => {
    const store = await opened()
    call.mockRejectedValueOnce(new OpError({ code: ErrorCode.Internal, message: 'host refused' }))
    call.mockResolvedValueOnce(page(5, 5))

    await expect(store.deletePlaylist('playlist://x')).resolves.toBe(false)

    expect(store.failure).toBe('host refused')
    expect(store.playlistId).toBe('playlist://x')
    expect(store.tracks).toHaveLength(5)
  })

  it('closes the open playlist when it is the one deleted', async () => {
    const store = await opened()
    call.mockResolvedValueOnce({})
    call.mockResolvedValueOnce({ total: 0, offset: 0, items: [] })
    await store.deletePlaylist('playlist://x')

    expect(sent('playlist_delete')).toStrictEqual({ playlist_id: 'playlist://x', version: 'abc123' })
    expect(store.playlistId).toBe('')
    expect(store.tracks).toStrictEqual([])
  })
})
