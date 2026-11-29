import { describe, expect, it } from 'vitest'

import { playingRow, reachedPlaying } from './queuePlaying'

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

describe('when paging can stop', () => {
  it('stops once the row the order names is held', () => {
    expect(reachedPlaying(rows('/a', '/b'), 1, '/b')).toBe(true)
  })

  it('reads on while the order is past what is held', () => {
    expect(reachedPlaying(rows('/a', '/b'), 300, '/b')).toBe(false)
  })

  // A reorder in MusicBee refreshes the queue but not the player, so the order
  // can name a row that no longer holds the track; the path then stands in.
  it('stops on the path once the stale order is held', () => {
    expect(reachedPlaying(rows('/a', '/b', '/c'), 1, '/c')).toBe(true)
  })

  it('has nothing to look for when nothing plays', () => {
    expect(reachedPlaying([], null, undefined)).toBe(true)
  })
})
