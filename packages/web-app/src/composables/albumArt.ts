import type { Accent } from './coverAccent'
import { placeholderHue } from '../api/display'
import type { AlbumEntry } from '../api/browse'
import type { Track } from '../api/types'

export type CoverItem = Pick<AlbumEntry, 'album' | 'artist' | 'cover_hash'>
  | Pick<Track, 'album' | 'album_artist' | 'artist_display' | 'cover_hash'>

const palettes = [
  ['#492938', '#f28160', '#ffcc75', '#fff1db', 35],
  ['#262c57', '#a597ee', '#ed88a8', '#fff1de', 304],
  ['#112e49', '#4284b1', '#69d3bc', '#fff0c8', 189],
  ['#672942', '#de6579', '#ffb379', '#fff1e0', 355],
  ['#0f3834', '#63b892', '#e3b960', '#fff3ce', 158],
  ['#353158', '#717dda', '#f2a953', '#fff2d6', 275],
  ['#243844', '#399da1', '#f47956', '#f7e5ba', 208],
  ['#36352d', '#a5b958', '#d97542', '#fff3cd', 112],
] as const

interface Sleeve {
  theme: Accent
  pattern: number
  paper: string
  ink: string
  accent: string
  light: string
}

export function sleeve(item: CoverItem): Sleeve | null {
  const title = item.album.trim().normalize().toLowerCase()
  const owner = ('artist_display' in item ? item.album_artist || item.artist_display : item.artist)
    .trim().normalize().toLowerCase()
  if (!title && !owner) return null
  const shape = placeholderHue(title || owner)
  const index = (shape + placeholderHue(owner)) % palettes.length
  const [paper, ink, accent, light, hue] = palettes[index] ?? palettes[0]
  return { theme: { hue, chroma: 0.125 }, pattern: shape % 6, paper, ink, accent, light }
}
