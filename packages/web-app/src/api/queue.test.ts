import { describe, expect, it } from 'vitest'

import { queuePlacement } from './queue'

describe('queue placement', () => {
  it.each(['last', 'next'] as const)('rejects a starting source for %s', (mode) => {
    expect(() => queuePlacement(mode, 'track')).toThrow(TypeError)
  })

  it.each(['now', 'add_all'] as const)('keeps an explicit starting source for %s', (mode) => {
    expect(queuePlacement(mode, 'track')).toStrictEqual({ mode, play: 'track' })
    expect(queuePlacement(mode)).toStrictEqual({ mode })
    expect(() => queuePlacement(mode, ' ')).toThrow(TypeError)
  })
})
