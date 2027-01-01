import { describe, expect, it } from 'vitest'

import { sleeve } from './albumArt'

describe('generated album artwork', () => {
  it('uses the album owner across the grid and tracks by different guests', () => {
    const album = sleeve({ album: 'Live', artist: 'Various' })
    const track = sleeve({ album: ' LIVE ', album_artist: 'various', artist_display: 'Guest' })

    expect(track).toStrictEqual(album)
    expect(track).not.toBeNull()
  })

  it('uses the display artist when there is no album artist', () => {
    const track = sleeve({ album: 'Cafe\u0301', album_artist: '', artist_display: 'Artist' })

    expect(track).toStrictEqual(sleeve({ album: 'Café', artist: 'Artist' }))
  })

  it('varies artwork across titles and falls back to the artist on singles', () => {
    const artist = 'Artist'

    expect(sleeve({ artist, album: 'One' })).not.toStrictEqual(sleeve({ artist, album: 'Two' }))
    expect(sleeve({ artist, album: '' })).not.toBeNull()
    expect(sleeve({ artist: '', album: ' ' })).toBeNull()
  })
})
