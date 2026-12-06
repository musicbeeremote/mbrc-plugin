import { onMounted, onUnmounted } from 'vue'

import type { QueueSelection } from './queueSelection'

/** Escape ends select mode, wherever focus is on the page. */
export function useEscapeToStop(selection: QueueSelection): void {
  function onKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && selection.active.value) selection.stop()
  }
  onMounted(() => document.addEventListener('keydown', onKeydown))
  onUnmounted(() => document.removeEventListener('keydown', onKeydown))
}
