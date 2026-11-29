import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { call } from '../api/fake-client'

import { Capability } from '../api/permissions'
import { QueueMode } from '../api/types'
import { usePermissionsStore } from '../stores/permissions'

import { useQueuedNotice } from './queuedNotice'
import { queueTrack, trackOrLevel, wholeScope } from './queueTracks'
import type { ScopeQueuer } from './queueTracks'

vi.mock(import('../api/client'), () => import('../api/fake-client'))

const GUEST = {
  party_mode: true,
  role: 'guest',
  allowed: [Capability.QueueAdd],
  max_tracks_per_add: 1,
}

beforeEach(() => {
  setActivePinia(createPinia())
  call.mockReset()
  call.mockResolvedValue({ count: 0 })
  useQueuedNotice().value = null
})

describe('how many tracks a library row queues', () => {
  it('is one for a track, and the whole level for its add-all', () => {
    expect(trackOrLevel(QueueMode.Last)).toBe(1)
    expect(trackOrLevel(QueueMode.AddAll)).toBeNull()
    expect(wholeScope()).toBeNull()
  })
})

describe('queueing a library track', () => {
  it('sends what the role allows', async () => {
    usePermissionsStore().apply(GUEST)
    await queueTrack('a.mp3', QueueMode.Last)
    expect(call).toHaveBeenCalledWith('now_playing_queue', { srcs: ['a.mp3'], mode: 'last' })
  })

  // A tap on a track plays it now, which a guest may not: the tap does nothing
  // rather than sending a request the server will only refuse.
  it('hands add-all to the scope it is given', async () => {
    const queueScope = vi.fn<ScopeQueuer>()
    queueScope.mockResolvedValue(0)

    await queueTrack('a.mp3', QueueMode.AddAll, queueScope)

    expect(queueScope).toHaveBeenCalledWith({ mode: QueueMode.AddAll, play: 'a.mp3' })
    expect(call).not.toHaveBeenCalled()
  })

  it('sends nothing the role may not do', async () => {
    usePermissionsStore().apply(GUEST)
    await queueTrack('a.mp3', QueueMode.Now)
    await queueTrack('a.mp3', QueueMode.AddAll)
    expect(call).not.toHaveBeenCalled()
  })

  it('says the track was queued once the server took it', async () => {
    await queueTrack('a.mp3', QueueMode.Next)
    expect(useQueuedNotice().value).toStrictEqual({ count: 1 })
  })

  it('says nothing when the server refused it', async () => {
    call.mockRejectedValue(new Error('refused'))
    await expect(queueTrack('a.mp3', QueueMode.Last)).rejects.toThrow('refused')
    expect(useQueuedNotice().value).toBeNull()
  })
})
