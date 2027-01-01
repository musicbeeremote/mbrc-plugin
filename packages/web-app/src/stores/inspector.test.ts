import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { commonsPage } from '../api/credits'
import { call, handler, on } from '../api/fake-client'
import { useInspectorStore } from './inspector'

vi.mock(import('../api/client'), () => import('../api/fake-client'))

beforeEach(() => {
  setActivePinia(createPinia())
  call.mockReset()
  on.mockReset()
})

describe('track inspection', () => {
  it('does not reopen a pending selection across sessions', async () => {
    const inspector = useInspectorStore()
    inspector.bind()
    call.mockResolvedValue({ src: 'file' })
    const pending = inspector.show({ src: 'file' })
    handler('connection_changed')({ connected: false })
    await pending

    expect(inspector.selection).toBeNull()
  })


  it('reads the selected source without touching playback', async () => {
    const inspector = useInspectorStore()
    const track = { src: 'file', title: 'Track', rating: 0 }
    call.mockResolvedValue(track)
    await inspector.show({ src: track.src })

    expect(call.mock.calls).toStrictEqual([['track_get', { src: track.src }]])
    expect(inspector.selection).toStrictEqual({ kind: 'track', track })
  })

  it('ignores a delayed result after switching to an artist', async () => {
    const inspector = useInspectorStore()
    call.mockResolvedValue({ src: 'a' })
    const pending = inspector.show({ src: 'a' })
    await inspector.show({ artist: 'B' })
    await pending

    expect(inspector.selection).toStrictEqual({ kind: 'artist', artist: 'B' })
  })

  it('ignores a failed read after dismissal', async () => {
    const inspector = useInspectorStore()
    call.mockRejectedValue(new Error('missing'))
    const pending = inspector.show({ src: 'a' })
    inspector.close()
    await pending

    expect(inspector.selection).toBeNull()
  })

  it('allows another read after a missing or mismatched response', async () => {
    const inspector = useInspectorStore()
    call.mockRejectedValueOnce(new Error('missing')).mockResolvedValueOnce({ src: 'b' })
    await inspector.show({ src: 'a' })

    expect(inspector.selection?.kind).toBe('unavailable')

    await inspector.show({ src: 'a' })

    expect(inspector.selection).toStrictEqual({ kind: 'unavailable', src: 'a' })
  })
})

describe('artist attribution', () => {
  it('links only to Commons file pages', () => {
    const page = 'https://commons.wikimedia.org/wiki/File:Example%20image.jpg'

    expect(commonsPage(page)).toBe(page)
    expect(commonsPage('https://commons.wikimedia.org.example.org/wiki/File:A')).toBeUndefined()
    expect(commonsPage('https://commons.wikimedia.org/wiki/Main_Page')).toBeUndefined()
    expect(commonsPage('data:text/plain,test')).toBeUndefined()
    expect(commonsPage('')).toBeUndefined()
  })
})
