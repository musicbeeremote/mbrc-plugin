/**
 * How the wire's values are written on screen.
 *
 * Apart from the schemas in `types.ts` because they are not part of the
 * contract: what a duration or a missing title looks like is this client's
 * choice, and a module that parses what the server said should not also decide
 * how it reads.
 */

/**
 * What a track is called when its title tag is empty.
 *
 * The file name, because it is the one thing such a track always has and the
 * only thing that tells two of them apart - "Untitled" three times in a row
 * names nothing.
 */
export function trackLabel(title: string, src: string): string {
  if (title.trim() !== '') return title
  const file = src.split(/[\\/]/u).at(-1) ?? src
  return file.replace(/\.[^.]+$/u, '') || file
}

const BYTE_UNITS = ['kilobyte', 'megabyte', 'gigabyte'] as const

/** A file size in the reader's locale, in 1024-byte steps as MusicBee counts them: "7.4 MB". */
export function fileSize(bytes: number, locale: string): string {
  if (bytes < 1024) return `${new Intl.NumberFormat(locale).format(bytes)} B`
  let value = bytes / 1024
  let unit = 0
  while (value >= 1024 && unit < BYTE_UNITS.length - 1) {
    value /= 1024
    unit += 1
  }
  return new Intl.NumberFormat(locale, {
    style: 'unit',
    unit: BYTE_UNITS[unit],
    unitDisplay: 'short',
    maximumFractionDigits: 1,
  }).format(value)
}

/** An ISO-8601 instant as a date and time in the reader's locale, or "" when it is not one. */
export function dateTime(iso: string, locale: string): string {
  const at = new Date(iso)
  if (Number.isNaN(at.getTime())) return ''
  return new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' }).format(at)
}

/** The URL that renders a cover, or null when the album has none cached. */
export function coverUrl(hash: string | undefined): string | null {
  return hash ? `/api/cover/${hash}` : null
}

const BYTE_ORDER_MARK = String.fromCodePoint(0xFEFF)

/**
 * The key one artist name is known by across spellings: without a byte order
 * mark or surrounding space, case-folded. The server keeps one picture per lead
 * artist and announces it under each name it was asked for, so "A" and
 * "A feat. B" are two keys here.
 */
export function artistKey(name: string): string {
  return name.replaceAll(BYTE_ORDER_MARK, '').trim().toLowerCase()
}

/**
 * The URL for the playing track's own artwork, at the size a full pane wants.
 *
 * `coverUrl` above serves the album cache, which is built at a grid cell's size:
 * showing it on a pane is showing an enlargement. This route renders the source
 * artwork per request instead, so it stays sharp however large it is drawn.
 *
 * The hash goes in as a cache key, not an argument. The server ignores it and
 * the browser uses it to tell one track's art from the next, which is what lets
 * the response be cached immutably despite the URL being fixed.
 */
export function nowPlayingCoverUrl(hash: string | undefined): string | null {
  return hash ? `/api/cover/now-playing?v=${encodeURIComponent(hash)}` : null
}

/** `m:ss`, or `h:mm:ss` past an hour. Nulls render as a placeholder, not 0:00. */
export function formatDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms) || ms < 0) return '--:--'
  const total = Math.floor(ms / 1000)
  const seconds = total % 60
  const minutes = Math.floor(total / 60) % 60
  const hours = Math.floor(total / 3600)
  const pad = (n: number) => String(n).padStart(2, '0')
  return hours > 0 ? `${hours}:${pad(minutes)}:${pad(seconds)}` : `${minutes}:${pad(seconds)}`
}

/**
 * The letters a coverless tile shows: the first of up to two words.
 *
 * Words are counted from the first letter or digit, so "...And Justice" reads
 * "AJ" and not ".J". Empty when the name has neither, and the tile falls back
 * to the plain note.
 */
export function placeholderInitials(name: string): string {
  const words = name.split(/\s+/u)
  const firsts = words
    .map((word) => /[\p{L}\p{N}]/u.exec(word)?.[0])
    .filter((first): first is string => first !== undefined)
  return firsts.slice(0, 2).join('').toLocaleUpperCase()
}

/**
 * The hue a coverless tile is drawn in, from its name.
 *
 * Stable, so one artist's singles share a colour across the queue, the library
 * and a reload; spread, so two neighbours rarely do. A rolling hash over the
 * code points, kept below 2^31 so it never leaves exact integer arithmetic.
 */
export function placeholderHue(name: string): number {
  let hash = 7
  for (const char of name) {
    hash = (hash * 31 + (char.codePointAt(0) ?? 0)) % 2_147_483_647
  }
  return hash % 360
}
