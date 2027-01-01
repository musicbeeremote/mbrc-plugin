import { defineStore } from 'pinia'
import { computed, ref } from 'vue'

import { client } from '../api/client'
import { reasonOf } from '../api/parse'
import { Op, WireEvent } from '../api/ops'
import { queuePlacement } from '../api/queue'
import type { LibraryScope, OpRequests } from '../api/ops'
import type { OpResponses } from '../api/responses'
import { LibraryLevel, defaultSort } from '../composables/libraryLevels'
import type { Position } from '../composables/libraryLevels'
import { QueueMode } from '../api/types'
import type { AlbumEntry, ArtistEntry, GenreEntry } from '../api/browse'
import type { Track } from '../api/types'

import { useArtistImagesStore } from './artistImages'
import { PAGE_SIZE, readRows, searchArgOf } from './libraryTypes'
import type { ListOp, QueueOptions, ViewOptions } from './libraryTypes'

export { LibraryLevel } from '../composables/libraryLevels'

/**
 * Library browsing: four levels and a scope, both read off the URL.
 *
 * Every list is served `{total, offset, items}`, so the store keeps `total` and
 * appends pages rather than holding the whole library: a large library must
 * never be pulled into the browser to show the first screen of it.
 *
 * Where the view is, is the router's answer, not the store's: `show` is called
 * with what the URL said and the store reads that position. Nothing here decides
 * where to go, so Back, a reload and a pasted link all arrive the same way.
 *
 * Search and queueing are the same scope the level is already reading, handed to
 * the server as parameters. The browser holds one page of the library and so can
 * never enumerate an artist locally the way the Android app does; naming the
 * scope is what lets it queue one anyway.
 */
export const useLibraryStore = defineStore('library', () => {
  const artistImages = useArtistImagesStore()
  const here = ref<Position>({ level: LibraryLevel.Artists, scope: {} })
  const level = computed(() => here.value.level)
  const scope = computed(() => here.value.scope)

  const query = ref('')

  /** The order asked for, or nothing to take the level's own default. */
  const sort = ref<string | undefined>(undefined)
  const descending = ref(false)
  /** Whether the artist level browses album artists rather than every credit. */
  const albumArtists = ref(false)

  const genres = ref<GenreEntry[]>([])
  const artists = ref<ArtistEntry[]>([])
  const albums = ref<AlbumEntry[]>([])
  const tracks = ref<Track[]>([])

  const total = ref(0)
  const loading = ref(false)
  /** Bumped by every read from the start, so a reply to an older one is dropped. */
  let generation = 0

  /**
   * Why the level on screen is not what was asked for.
   *
   * A refused request has to say so. Left unhandled it reads as a pane where
   * nothing happened, which is indistinguishable from a library with nothing
   * in it and sends the reader looking for the fault in the wrong place.
   */
  const failure = ref<string | null>(null)

  /** How many of the current level are on screen, which is where paging resumes. */
  const shown = computed(() => {
    if (level.value === LibraryLevel.Genres) return genres.value.length
    if (level.value === LibraryLevel.Artists) return artists.value.length
    if (level.value === LibraryLevel.Albums) return albums.value.length
    return tracks.value.length
  })
  const hasMore = computed(() => shown.value < total.value)

  const searchArg = () => searchArgOf(query.value)

  async function page<K extends ListOp>(
    op: K,
    data: OpRequests[K],
    offset: number,
  ): Promise<OpResponses[K]> {
    return client.call(op, { ...data, offset, limit: PAGE_SIZE })
  }

  /** The search and order on screen; a search with no order goes by how well rows match. */
  function viewArgs() {
    const ordered = sort.value ?? (query.value.trim() === '' ? defaultSort(here.value) : undefined)
    return {
      ...searchArg(),
      ...(ordered === undefined ? {} : { sort: ordered }),
      ...(descending.value ? { direction: 'desc' as const } : {}),
    }
  }

  /**
   * Reads the current level.
   *
   * `append` continues the level already on screen; without it the level is
   * replaced, which is what a tab change, a drill-down or a new search wants.
   * A reply that lands after a newer read began, or after the rows it would
   * extend changed, is dropped.
   */
  async function load(append = false): Promise<void> {
    if (!append) generation += 1
    const asked = generation
    loading.value = true
    failure.value = null
    const offset = append ? shown.value : 0
    const current = () => asked === generation && (!append || shown.value === offset)
    function take<T>(result: { total: number; items: T[] }): T[] | undefined {
      if (!current()) return undefined
      total.value = result.total
      return result.items
    }
    // Only the fields this level actually filters by: passing an album to a
    // genre listing would be a request the server is right to find odd.
    const { genre, artist, album } = scope.value
    const narrow = viewArgs()
    try {
      switch (level.value) {
        case LibraryLevel.Genres: {
          const items = take(await page(Op.LibraryGenres, narrow, offset))
          if (items === undefined) break
          genres.value = append ? [...genres.value, ...items] : items
          break
        }
        case LibraryLevel.Artists: {
          const applyImages = artistImages.beginRead()
          const items = take(
            await page(Op.LibraryArtists, { ...narrow, genre, album_artists: albumArtists.value }, offset),
          )
          if (items === undefined) break
          applyImages(items)
          artists.value = append ? [...artists.value, ...items] : items
          break
        }
        case LibraryLevel.Albums: {
          const items = take(await page(Op.LibraryAlbums, { ...narrow, artist }, offset))
          if (items === undefined) break
          albums.value = append ? [...albums.value, ...items] : items
          break
        }
        case LibraryLevel.Tracks: {
          // The artist goes with the album: a title is shared often enough
          // that without it three bands' records read as one album.
          const items = take(await page(Op.LibraryTracks, { ...narrow, album, artist, genre }, offset))
          if (items === undefined) break
          tracks.value = append ? [...tracks.value, ...items] : items
          break
        }
        default: {
          break
        }
      }
    } catch (error) {
      if (asked === generation) failure.value = reasonOf(error)
    } finally {
      if (asked === generation) loading.value = false
    }
  }

  /**
   * Reads the position a URL named.
   *
   * The one way in: a tab, a drill-down, Back and a pasted link are all the same
   * navigation by the time they reach here, because each of them is a URL first.
   */
  async function show(position: Position, view: ViewOptions = {}): Promise<void> {
    here.value = position
    query.value = view.query ?? ''
    sort.value = view.sort
    descending.value = view.descending ?? false
    albumArtists.value = view.albumArtists ?? false
    await load()
  }

  /**
   * Reads every album or track row on screen again, for the covers a build found:
   * `load`'s first page would lose the reader's place. Dropped if the list moved on.
   */
  async function refreshCovers(): Promise<void> {
    const position = here.value
    const count = shown.value
    const stillHere = () => here.value === position && shown.value === count
    const args = viewArgs()
    const { album, artist, genre } = scope.value
    try {
      if (position.level === LibraryLevel.Albums) {
        const rows = await readRows(count, async (at) => {
          const read = await page(Op.LibraryAlbums, { ...args, artist }, at)
          return read.items
        })
        if (stillHere()) albums.value = rows
      } else if (position.level === LibraryLevel.Tracks) {
        const rows = await readRows(count, async (at) => {
          const read = await page(Op.LibraryTracks, { ...args, album, artist, genre }, at)
          return read.items
        })
        if (stillHere()) tracks.value = rows
      }
    } catch {
      // The rows on screen are still right, only without the new covers.
    }
  }

  async function queue(srcs: string[], mode: QueueMode = QueueMode.Last) {
    await client.call(Op.NowPlayingQueue, { srcs, mode })
  }

  async function playNow(srcs: string[], play: string) {
    await client.call(Op.NowPlayingQueue, { srcs, mode: QueueMode.Now, play })
  }

  /**
   * Queues everything a scope selects, resolved by the server.
   *
   * The counterpart to [`queue`]: that one names the tracks, this one names the
   * scope. An artist's tracks are not on screen to be named, and fetching them
   * only to send them straight back is a round trip that buys nothing.
   */
  async function queueScope(
    add: LibraryScope,
    { mode = QueueMode.Last, play, shuffle = false }: QueueOptions = {},
  ): Promise<number> {
    // The search narrows what the pane is showing, so it belongs to queueing
    // the pane. Naming a row is already the whole answer, and carrying the term
    // into it queues nothing: a search matches the names on screen, while a
    // queue matches track titles and artists, which are not the same words.
    const narrow = Object.keys(add).length === 0 ? searchArg() : {}
    const result = await client.call(Op.LibraryQueue, {
      ...scope.value,
      ...narrow,
      ...add,
      ...queuePlacement(mode, play),
      ...(shuffle ? { shuffled: true } : {}),
    })
    return result.count
  }

  /** Whether anything narrows the current level: a drill-down or a search. */
  const scoped = computed(
    () => Object.keys(scope.value).length > 0 || query.value.trim() !== '',
  )

  /**
   * Plays everything the pane is currently showing.
   *
   * At the root of a tab that is the whole library, and MusicBee has its own
   * command for it. Narrowed by a genre, an artist or a search it is not: the
   * library-wide command cannot be scoped, so the same filters that produced
   * the list produce what gets played.
   */
  async function playAll(shuffle = false): Promise<void> {
    if (scoped.value) {
      await queueScope({}, { mode: QueueMode.Now, shuffle })
      return
    }
    await client.call(Op.LibraryPlayAll, { shuffled: shuffle })
  }

  function bind() {
    client.on(WireEvent.LibraryChanged, () => {
      void load()
    })
    client.on(WireEvent.CoverCacheChanged, ({ building }) => {
      if (!building) void refreshCovers()
    })
  }

  return {
    level,
    scope,
    query,
    sort,
    descending,
    albumArtists,
    genres,
    artists,
    albums,
    tracks,
    total,
    loading,
    error: failure,
    hasMore,
    scoped,
    load,
    show,
    queue,
    playNow,
    queueScope,
    playAll,
    bind,
  }
})
