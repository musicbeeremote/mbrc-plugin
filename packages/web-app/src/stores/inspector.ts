import { defineStore } from 'pinia'
import { shallowRef } from 'vue'

import { client } from '../api/client'
import { Op, WireEvent } from '../api/ops'
import type { Track } from '../api/types'

export type Inspection = { src: string } | { artist: string }

type Selection =
  | { kind: 'artist'; artist: string }
  | { kind: 'loading' | 'unavailable'; src: string }
  | { kind: 'track'; track: Track }

export const useInspectorStore = defineStore('inspector', () => {
  const selection = shallowRef<Selection | null>(null)

  async function show(target: Inspection) {
    if ('artist' in target) {
      selection.value = { kind: 'artist', artist: target.artist }
      return
    }
    const { src } = target
    const pending = { kind: 'loading', src } as const
    selection.value = pending
    try {
      const track = await client.call(Op.TrackGet, { src })
      if (selection.value === pending) {
        selection.value = track.src === src ? { kind: 'track', track } : { kind: 'unavailable', src }
      }
    } catch {
      if (selection.value === pending) selection.value = { kind: 'unavailable', src }
    }
  }

  function close() {
    selection.value = null
  }

  function bind() {
    client.on(WireEvent.AuthRequired, close)
    client.on(WireEvent.ServerShutdown, close)
    client.on(WireEvent.ConnectionChanged, ({ connected }) => {
      if (!connected) close()
    })
  }

  return { selection, show, close, bind }
})
