/**
 * One playlist's contents, and the edits made to playlists.
 *
 * Apart from the library store on purpose: a playlist is its own list with its
 * own count and its own paging, and sharing the browse level's would have
 * closing a playlist leave the level underneath reporting a total that was
 * never its own.
 */

import { defineStore } from 'pinia'
import { ref } from 'vue'

import { client } from '../api/client'
import { Op } from '../api/ops'
import type { OpRequests, PlaylistSource } from '../api/ops'
import { reasonOf } from '../api/parse'
import type { QueryField } from '../api/types'
import { QueryField as Field } from '../api/types'

import { usePlaylistsStore } from './playlists'
import { pagedList } from './pagedList'
import { sendVersioned } from './versionedEdit'

/** Rows per request, matching the library's own page size. */
const PAGE_SIZE = 200

/** The edits that name slots of the open playlist, and so carry its `version`. */
type GuardedOp = typeof Op.PlaylistRemoveTracks | typeof Op.PlaylistMoveTracks

export const usePlaylistStore = defineStore('playlist', () => {
  /** The playlist open, which every edit of "this playlist" is made to. */
  const playlistId = ref('')
  const name = ref('')
  /** Echoed back on an edit, so a playlist that moved since is refused. */
  const version = ref('')
  /** False for an auto playlist, which offers no edits at all. */
  const editable = ref(false)
  const totalDurationMs = ref(0)
  const query = ref('')
  /** Which column the search reads; `any` takes them all. */
  const queryField = ref<QueryField>(Field.Any)
  /** The playlist changed under an edit, so the list shown was read again. */
  const stale = ref(false)
  /** Why the last edit failed, until a later read or edit succeeds. */
  const failure = ref('')

  /**
   * The search parameters, or nothing at all when the box is empty.
   *
   * The field rides with the term rather than on its own: naming a column to
   * search and searching for nothing is not a narrower list, it is the list.
   */
  function searchArg(): { query?: string; query_field?: QueryField } {
    const trimmed = query.value.trim()
    if (trimmed === '') return {}
    return queryField.value === Field.Any
      ? { query: trimmed }
      : { query: trimmed, query_field: queryField.value }
  }

  /** The playlist the next page is read from, set as a read is asked for. */
  let reading = ''
  const list = pagedList((offset, fromStart) =>
    client.call(Op.PlaylistTracks, {
      playlist_id: reading,
      offset,
      limit: PAGE_SIZE,
      ...searchArg(),
      ...(fromStart ? { totals: true } : {}),
    }),
  )
  const { items: tracks, total, loading, hasMore } = list

  /**
   * Reads a playlist, or continues the one already open when appending.
   *
   * A page at a different version is from a playlist that moved while it was
   * read, so the list is read again from the start rather than holding rows of
   * two versions. The totals are asked for only from the start: a second page
   * would pay the server to count what the first page already reported.
   */
  async function load(from: string, append = false): Promise<void> {
    reading = from
    const page = await list.load(append)
    if (page === undefined) return
    if (append && page.version !== version.value) {
      await load(from)
      stale.value = true
      return
    }
    playlistId.value = from
    name.value = page.name
    version.value = page.version
    editable.value = page.editable
    if (!append) {
      totalDurationMs.value = page.total_duration_ms ?? 0
      stale.value = false
      failure.value = ''
    }
  }

  /** Reads the rest of the open playlist, for an action over every row. */
  async function loadAll(): Promise<void> {
    if (!hasMore.value || playlistId.value === '') return
    const held = tracks.value.length
    await load(playlistId.value, true)
    // A page that added nothing would spin here: the list is shorter than its
    // own total, which an edit racing the read can leave behind.
    if (tracks.value.length <= held) return
    await loadAll()
  }

  /** Narrows the open playlist, reading it again from the start. */
  async function search(from: string, term: string, field: QueryField = Field.Any): Promise<void> {
    query.value = term
    queryField.value = field
    await load(from)
  }

  function isCurrent(target: string) {
    return target !== '' && target === playlistId.value && target === reading
  }

  /** Reads the open playlist again, keeping a failure to read on screen rather than thrown. */
  async function reload(): Promise<void> {
    const target = playlistId.value
    if (!isCurrent(target)) return
    try {
      await load(target)
    } catch (error) {
      if (isCurrent(target)) failure.value = reasonOf(error)
    }
  }

  function isRequested(target: string) {
    return target === reading && (playlistId.value === '' || playlistId.value === target)
  }

  function sendEdit(target: string, send: () => Promise<unknown>) {
    return sendVersioned(send, {
      reread: async () => {
        if (isCurrent(target)) await reload()
      },
      onStale: () => {
        if (isRequested(target)) stale.value = true
      },
      onFailure: (error) => {
        if (isRequested(target)) failure.value = reasonOf(error)
      },
    })
  }

  function sendOpenEdit(target: string, send: () => Promise<unknown>) {
    if (!isCurrent(target) || !version.value) return Promise.resolve(false)
    return sendEdit(target, send)
  }

  /**
   * Sends an edit of the open playlist, then reads it again.
   *
   * Every row after a removed or moved one has a new `order`, so the rows held
   * are read again rather than patched.
   */
  async function edit<K extends GuardedOp>(
    op: K,
    data: Omit<OpRequests[K], 'playlist_id' | 'version'>,
  ): Promise<boolean> {
    const at = { playlist_id: playlistId.value, version: version.value }
    const applied = await sendOpenEdit(at.playlist_id, () =>
      client.call(op, { ...data, ...at } as OpRequests[K]),
    )
    if (applied && isCurrent(at.playlist_id)) await reload()
    return applied
  }

  async function remove(orders: number[]) {
    if (orders.length === 0) return
    await edit(Op.PlaylistRemoveTracks, { orders })
  }

  /**
   * Moves one track so it lands at `to`, both as `order` values.
   *
   * Resolves whether the move was applied, once the playlist has been read again.
   */
  function move(from: number, to: number): Promise<boolean> {
    return edit(Op.PlaylistMoveTracks, { orders: [from], to })
  }

  /** Drops what is held, so the next playlist opened cannot show these rows. */
  function close() {
    playlistId.value = ''
    list.reset()
    name.value = ''
    version.value = ''
    editable.value = false
    totalDurationMs.value = 0
    query.value = ''
    queryField.value = Field.Any
    stale.value = false
    failure.value = ''
  }

  /**
   * Appends tracks to any playlist, and answers how many went in.
   *
   * Unguarded: appending names no slot, so a playlist that changed since it was
   * read is still appended to correctly. The open one is read again when it is
   * the one that grew.
   */
  async function addTo(target: string, source: PlaylistSource): Promise<number> {
    try {
      const { added } = await client.call(Op.PlaylistAddTracks, { playlist_id: target, ...source })
      return added
    } finally {
      if (isCurrent(target)) await reload()
    }
  }

  /**
   * Reads the list of playlists again after one was made or removed.
   *
   * Best effort: the change already happened, so a failed re-read must not be
   * reported as the change failing, which would invite making the playlist twice.
   */
  async function relist() {
    await usePlaylistsStore()
      .load()
      .catch(() => undefined)
  }

  /** Creates a playlist, empty or holding `source`, and answers its id. */
  async function create(
    title: string,
    { folder, source }: { folder?: string; source?: PlaylistSource } = {},
  ): Promise<string> {
    const created = await client.call(Op.PlaylistCreate, {
      name: title,
      ...(folder ? { folder } : {}),
      ...source,
    })
    await relist()
    return created.playlist_id
  }

  /**
   * Deletes a playlist, and closes it when it is the one open.
   *
   * Answers whether it went; a refusal is kept in `failure` rather than thrown,
   * since the view that asked has nowhere else to show it.
   */
  async function deletePlaylist(target: string): Promise<boolean> {
    const held = isCurrent(target) ? version.value : ''
    const applied = await sendEdit(target, () =>
      client.call(Op.PlaylistDelete, { playlist_id: target, ...(held ? { version: held } : {}) }),
    )
    if (!applied) return false
    if (isRequested(target)) close()
    await relist()
    return true
  }

  return {
    playlistId,
    tracks,
    name,
    version,
    editable,
    total,
    totalDurationMs,
    query,
    queryField,
    loading,
    stale,
    failure,
    hasMore,
    load,
    loadAll,
    search,
    remove,
    move,
    addTo,
    create,
    deletePlaylist,
    close,
  }
})
