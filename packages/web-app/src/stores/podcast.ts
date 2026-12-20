import { defineStore } from 'pinia'
import { computed, ref } from 'vue'

import { client } from '../api/client'
import { Op } from '../api/ops'
import type { EpisodeMode } from '../api/queue'
import { QueueMode } from '../api/types'

import { pagedList } from './pagedList'

const PAGE_SIZE = 100

/**
 * Podcast subscriptions and the episodes of whichever one is open.
 *
 * Nothing here is announced: MusicBee says nothing when a feed refreshes or an
 * episode finishes downloading, so the only way to be current is to ask again.
 * Opening a subscription re-reads its episodes for that reason, rather than
 * trusting what was read the last time it was open.
 *
 * An episode is addressed by its place in the subscription, which is the only
 * key MusicBee takes. A list read before a feed refresh can name a neighbour,
 * and that is the whole cost: there is nothing to destroy at the wrong index.
 */
export const usePodcastStore = defineStore('podcast', () => {
  const subscriptionList = pagedList((offset) =>
    client.call(Op.PodcastSubscriptions, { offset, limit: PAGE_SIZE }),
  )
  const { items: subscriptions, total, loading, hasMore } = subscriptionList

  const openId = ref('')
  const episodeList = pagedList((offset) =>
    client.call(Op.PodcastEpisodes, { id: openId.value, offset, limit: PAGE_SIZE }),
  )
  const {
    items: episodes,
    total: episodeTotal,
    loading: loadingEpisodes,
    hasMore: hasMoreEpisodes,
  } = episodeList
  const open = computed(() => subscriptions.value.find((s) => s.id === openId.value))

  async function load(append = false): Promise<void> {
    await subscriptionList.load(append)
  }

  /**
   * Reads a subscription's episodes, or continues the one already open.
   *
   * Opening a different subscription drops what is held first, so a slow feed
   * never shows the previous one's episodes under the new one's name.
   */
  async function openSubscription(id: string, append = false): Promise<void> {
    if (!append && openId.value !== id) episodeList.reset()
    openId.value = id
    await episodeList.load(append)
  }

  /** Drops the open subscription, so the next one opened shows none of it. */
  function close(): void {
    openId.value = ''
    episodeList.reset()
  }

  /**
   * Plays an episode, or queues it.
   *
   * Downloaded or not makes no difference: MusicBee streams a feed URL the same
   * way it does from its own window.
   */
  async function play(index: number, mode: EpisodeMode = QueueMode.Now): Promise<void> {
    if (openId.value === '') return
    await client.call(Op.PodcastEpisodePlay, { id: openId.value, index, mode })
  }

  return {
    subscriptions,
    total,
    loading,
    hasMore,
    episodes,
    episodeTotal,
    hasMoreEpisodes,
    openId,
    open,
    loadingEpisodes,
    load,
    openSubscription,
    close,
    play,
  }
})
