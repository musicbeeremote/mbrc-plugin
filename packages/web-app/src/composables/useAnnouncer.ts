/**
 * One polite live region for messages that are not tied to a control.
 *
 * App.vue renders `message` in a status region. Setting the same text twice in
 * a row would not be read again, so the region is emptied first and filled on
 * the next frame.
 */

import { ref } from 'vue'
import type { Ref } from 'vue'

const message = ref('')

export interface Announcer {
  message: Ref<string>
  announce: (text: string) => void
}

export function useAnnouncer(): Announcer {
  function announce(text: string) {
    message.value = ''
    requestAnimationFrame(() => (message.value = text))
  }
  return { message, announce }
}
