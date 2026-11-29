/**
 * Which queue row is the playing track.
 *
 * The player names the playing track by its storage `order`, but MusicBee's
 * current index follows a moved file for a moment after a reorder, so the path
 * is the tiebreak: the row whose order and path both match is the one, and a
 * row with the path alone stands in when no such row exists. A queue holding
 * the same file twice is why the order is asked first.
 */

interface QueueRow {
  order: number
  src: string
}

/** Whether the row the player names, by order and path, is among `rows`. */
export function holdsPlaying(
  rows: readonly QueueRow[],
  order: number | null,
  src: string | undefined,
): boolean {
  return src !== undefined && rows.some((row) => row.order === order && row.src === src)
}

/** The playing row among `rows`, or -1. */
export function playingRow(
  rows: readonly QueueRow[],
  order: number | null,
  src: string | undefined,
): number {
  if (src === undefined) return -1
  const exact = rows.findIndex((row) => row.order === order && row.src === src)
  return exact === -1 ? rows.findIndex((row) => row.src === src) : exact
}
