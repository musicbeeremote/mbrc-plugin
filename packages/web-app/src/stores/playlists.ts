/**
 * The list of playlists and folders, apart from any one playlist's contents.
 *
 * Read whole: the list is a tree of folders built in the browser, so a
 * playlist past the first page would be missing from whatever folder it is in.
 */

import { defineStore } from 'pinia'

import { client } from '../api/client'
import { Op } from '../api/ops'

import { PAGE_SIZE } from './libraryTypes'
import { pagedList } from './pagedList'

export const usePlaylistsStore = defineStore('playlists', () => {
  const list = pagedList((offset) => client.call(Op.PlaylistList, { offset, limit: PAGE_SIZE }))
  const { items: playlists, loading } = list

  /** Reads the pages past the rows held; one that adds nothing ends the read rather than spinning. */
  async function readRest(): Promise<void> {
    if (!list.hasMore.value) return
    const held = playlists.value.length
    if ((await list.load(true)) === undefined || playlists.value.length <= held) return
    await readRest()
  }

  /** Reads every page. */
  async function load(): Promise<void> {
    if ((await list.load()) !== undefined) await readRest()
  }

  async function play(id: string): Promise<void> {
    await client.call(Op.PlaylistPlay, { playlist_id: id })
  }

  return { playlists, loading, load, play }
})
