import { defineStore } from 'pinia'

import { client } from '../api/client'
import { Op } from '../api/ops'
import { QueueMode } from '../api/types'

import { pagedList } from './pagedList'

/** One page per batch. Station lists are short, so this is usually all of it. */
const PAGE_SIZE = 100

/**
 * The radio stations MusicBee knows about.
 *
 * Its own store rather than part of the library: a station is a URL the player
 * streams, with no artist, album or track behind it to browse, and none of the
 * library's levels apply to it.
 */
export const useRadioStore = defineStore('radio', () => {
  const list = pagedList((offset) => client.call(Op.LibraryRadio, { offset, limit: PAGE_SIZE }))
  const { items: stations, total, loading, hasMore } = list

  async function load(append = false): Promise<void> {
    await list.load(append)
  }

  /**
   * Plays a station.
   *
   * A station is queued like a path because that is what it is to the player: a
   * URL it can be told to play now.
   */
  async function play(url: string): Promise<void> {
    await client.call(Op.NowPlayingQueue, { srcs: [url], mode: QueueMode.Now })
  }

  return { stations, total, loading, hasMore, load, play }
})
