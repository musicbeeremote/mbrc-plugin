/**
 * One polite live region for messages that are not tied to a control.
 *
 * App.vue renders `message` in a status region. Setting the same text twice in
 * a row would not be read again, so the region is emptied first and filled on
 * the next frame. Messages announced before that frame are read together, so
 * a later one cannot replace an earlier one unread.
 */

import { ref, watch } from 'vue'
import type { Ref } from 'vue'

const message = ref('')
let waiting: string[] = []

export interface Announcer {
  message: Ref<string>
  announce: (text: string) => void
  /** Announces `text` each time `shown` turns true, for a notice that appears with its text in it. */
  announceWhen: (shown: () => boolean, text: () => string) => void
}

export function useAnnouncer(): Announcer {
  function announce(text: string) {
    waiting.push(text)
    if (waiting.length > 1) return
    message.value = ''
    requestAnimationFrame(() => {
      message.value = waiting.join(' ')
      waiting = []
    })
  }
  function announceWhen(shown: () => boolean, text: () => string) {
    watch(shown, (now) => {
      if (now) announce(text())
    })
  }
  return { message, announce, announceWhen }
}
