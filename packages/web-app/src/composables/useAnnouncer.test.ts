import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useAnnouncer } from './useAnnouncer'

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['requestAnimationFrame'] })
})

afterEach(() => {
  vi.useRealTimers()
})

describe('useAnnouncer', () => {
  it('empties the region, then fills it on the next frame', () => {
    const { message, announce } = useAnnouncer()

    announce('Moved to position 2 of 3.')

    expect(message.value).toBe('')

    vi.advanceTimersToNextFrame()

    expect(message.value).toBe('Moved to position 2 of 3.')
  })

  it('reads messages from the same frame together rather than dropping the first', () => {
    const { message, announce } = useAnnouncer()

    announce('Connected to MusicBee.')
    announce('The queue changed; the list was reloaded.')
    vi.advanceTimersToNextFrame()

    expect(message.value).toBe('Connected to MusicBee. The queue changed; the list was reloaded.')
  })

  it('starts fresh on the next frame', () => {
    const { message, announce } = useAnnouncer()

    announce('First.')
    vi.advanceTimersToNextFrame()
    announce('Second.')
    vi.advanceTimersToNextFrame()

    expect(message.value).toBe('Second.')
  })
})
