import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { call, lastCall } from '../api/fake-client'

import { useLibraryStore } from './library'
import { usePlaylistsStore } from './playlists'

vi.mock(import('../api/client'), () => import('../api/fake-client'))

function entries(count: number, total: number, from = 0) {
  return {
    total,
    offset: from,
    items: Array.from({ length: count }, (_, i) => ({
      playlist_id: `p${from + i}`,
      name: `P${from + i}`,
      editable: true,
    })),
  }
}

describe('playlists store', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    call.mockReset()
  })

  it('reads every page, so no playlist is missing from its folder', async () => {
    call.mockResolvedValueOnce(entries(100, 150))
    call.mockResolvedValueOnce(entries(50, 150, 100))
    const store = usePlaylistsStore()
    await store.load()

    expect(lastCall()[1]).toMatchObject({ offset: 100 })
    expect(store.playlists).toHaveLength(150)
  })

  it('stops when a page adds nothing', async () => {
    call.mockResolvedValueOnce(entries(100, 150))
    call.mockResolvedValueOnce(entries(0, 150, 100))
    const store = usePlaylistsStore()
    await store.load()

    expect(call).toHaveBeenCalledTimes(2)
  })

  it('leaves the library level its own total', async () => {
    const library = useLibraryStore()
    call.mockResolvedValueOnce({ total: 7, offset: 0, items: [] })
    await library.load()
    call.mockResolvedValueOnce(entries(2, 2))
    await usePlaylistsStore().load()

    expect(library.total).toBe(7)
  })
})
