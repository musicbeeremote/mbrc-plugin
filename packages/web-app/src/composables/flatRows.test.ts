import { describe, expect, it } from 'vitest'

import { flatRowsOf } from './flatRows'
import { LibraryLevel } from './libraryLevels'

const lists = {
  genres: [{ genre: 'Rock', count: 3 }],
  artists: [{ artist: 'Queen', genre: 'Rock', count: 3 }],
  tracks: [],
}

describe('flatRowsOf', () => {
  it('tags each row with its level, whatever fields it carries', () => {
    expect(flatRowsOf(LibraryLevel.Artists, lists).map((r) => r.kind)).toStrictEqual(['artist'])
    expect(flatRowsOf(LibraryLevel.Genres, lists).map((r) => r.kind)).toStrictEqual(['genre'])
  })

  it('has no rows for the album grid', () => {
    expect(flatRowsOf(LibraryLevel.Albums, lists)).toStrictEqual([])
  })
})
