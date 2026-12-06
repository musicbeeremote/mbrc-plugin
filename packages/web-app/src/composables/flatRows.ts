/**
 * The rows of whichever flat library level is showing.
 *
 * One list serves all three rather than one each: only a single level is on
 * screen at a time, and a list per level would keep three scroll positions that
 * all have to be reset anyway. Albums are not here - they are a cover grid,
 * whose rows hold several items each.
 *
 * Each row is tagged with its `kind` as it is built, rather than told apart by
 * the fields it carries: entries grow fields additively, and an artist entry
 * that gained a `genre` would otherwise read as a genre row.
 */

import type { ArtistEntry, GenreEntry } from '../api/browse'
import type { Track } from '../api/types'

import { LibraryLevel } from './libraryLevels'

export type FlatRow =
  | (GenreEntry & { kind: 'genre' })
  | (ArtistEntry & { kind: 'artist' })
  | (Track & { kind: 'track' })

/** The rows for `level`; none for albums, which are a grid. */
export function flatRowsOf(
  level: LibraryLevel,
  lists: { genres: GenreEntry[]; artists: ArtistEntry[]; tracks: Track[] },
): FlatRow[] {
  if (level === LibraryLevel.Genres) return lists.genres.map((g) => ({ ...g, kind: 'genre' as const }))
  if (level === LibraryLevel.Artists) return lists.artists.map((a) => ({ ...a, kind: 'artist' as const }))
  if (level === LibraryLevel.Tracks) return lists.tracks.map((t) => ({ ...t, kind: 'track' as const }))
  return []
}
