import { describe, expect, it } from 'vitest'

import { holdsPlaying, playingRow } from './queuePlaying'

const rows = (...srcs: string[]) => srcs.map((src, order) => ({ order, src }))

describe('which queue row is playing', () => {
  it('is the row the player names by order and path', () => {
    expect(playingRow(rows('/a', '/b', '/c'), 1, '/b')).toBe(1)
  })

  // Just after a reorder MusicBee's index still follows the moved file, so the
  // order names a row that is no longer the playing one.
  it('falls back to the path when the order has gone stale', () => {
    expect(playingRow(rows('/a', '/b', '/c'), 0, '/c')).toBe(2)
  })

  it('picks the copy the order names when a file is queued twice', () => {
    expect(playingRow(rows('/a', '/b', '/a'), 2, '/a')).toBe(2)
  })

  it('is none when nothing plays or the track is not held', () => {
    expect(playingRow(rows('/a'), 0, undefined)).toBe(-1)
    expect(playingRow(rows('/a'), 5, '/z')).toBe(-1)
  })
})

describe('whether the playing row is held yet', () => {
  it('waits for the exact row, not a path-only stand-in', () => {
    expect(holdsPlaying(rows('/a', '/b'), 1, '/b')).toBe(true)
    expect(holdsPlaying(rows('/a', '/b'), 300, '/b')).toBe(false)
    expect(holdsPlaying(rows('/a'), 0, undefined)).toBe(false)
  })
})
