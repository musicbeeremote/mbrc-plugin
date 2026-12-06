import { onUnmounted } from 'vue'

import { usePlayerStore } from '../stores/player'

const TICK_MS = 250
const RESYNC_MS = 30_000

/**
 * Advances the playing position locally and corrects it against the server
 * twice a minute, since the server pushes no position events.
 *
 * Mounted by the app shell rather than a view: the phone's now-playing bar
 * shows the position on every tab.
 */
export function usePositionClock(): void {
  const player = usePlayerStore()
  const tick = globalThis.setInterval(() => player.advance(TICK_MS), TICK_MS)
  const resync = globalThis.setInterval(() => {
    if (player.connected) void player.refreshPosition()
  }, RESYNC_MS)
  onUnmounted(() => {
    clearInterval(tick)
    clearInterval(resync)
  })
}
