import type { Ref } from 'vue'

import { client } from '../api/client'
import { Op } from '../api/ops'
import { OpError } from '../api/parse'
import { ErrorCode, LastfmStatus } from '../api/types'
import type { Track } from '../api/types'

interface PlayingFile {
  track: Ref<Track | null>
  rating: Ref<number | null>
  lastfm: Ref<LastfmStatus | null>
  refreshNowPlaying: () => Promise<void>
}

interface RatingEdits {
  setRating: (value: number | null) => Promise<void>
  setLastfm: (status: LastfmStatus) => Promise<void>
}

export function ratingEdits({ track, rating, lastfm, refreshNowPlaying }: PlayingFile): RatingEdits {
  async function editPlayingFile<T>(write: (src: string) => Promise<T>, apply: (result: T) => void) {
    const src = track.value?.src
    if (!src) return
    try {
      const result = await write(src)
      if (track.value?.src === src) apply(result)
    } catch (error) {
      if (error instanceof OpError && error.code === ErrorCode.StaleTrack) {
        await refreshNowPlaying()
      }
      throw error
    }
  }

  async function setRating(value: number | null) {
    await editPlayingFile(
      (src) => client.call(Op.NowPlayingSetRating, { src, rating: value }),
      (result) => {
        rating.value = result.rating
      },
    )
  }

  async function setLastfm(status: LastfmStatus) {
    const wanted = lastfm.value === status ? LastfmStatus.Normal : status
    await editPlayingFile(
      (src) => client.call(Op.NowPlayingSetLfm, { src, lfm_status: wanted }),
      (result) => {
        lastfm.value = result.lfm_status
      },
    )
  }

  return { setRating, setLastfm }
}
