/**
 * The one place an action that failed is reported, when nothing closer did.
 *
 * Views fire transport, rating and queue actions without waiting on them, so a
 * refusal had nowhere to go and the press simply did nothing. The app's error
 * hooks hand every unhandled failure here; a store that reports its own
 * failure, such as the queue's banner, catches it first and it never arrives.
 */

import { ref } from 'vue'
import type { Ref } from 'vue'

import { OpError, TransportError } from '../api/parse'
import { ErrorCode } from '../api/types'

/** How long the notice stays up. */
export const FAILURE_SHOWN_MS = 6000

/** A failure as the notice shows it: a message key and its parameters. */
export interface Failure {
  key: string
  params?: Record<string, string>
}

/** The message key and its parameters for a failed action, or `null` for an error that is a bug. */
export function describeFailure(error: unknown): Failure | null {
  if (error instanceof TransportError) return { key: 'common.failure.offline' }
  if (!(error instanceof OpError)) return null
  if (error.code === ErrorCode.Forbidden || error.code === ErrorCode.NotAllowed) {
    return { key: 'common.failure.notAllowed' }
  }
  if (error.code === ErrorCode.StaleList || error.code === ErrorCode.StaleTrack) {
    return { key: 'common.failure.moved' }
  }
  return { key: 'common.failure.generic', params: { reason: error.message } }
}

const shown = ref<Failure | null>(null)
let clearing: ReturnType<typeof setTimeout> | undefined = undefined

/** Shows `error` as the failure notice; answers whether it was an action failure at all. */
export function reportFailure(error: unknown): boolean {
  const failure = describeFailure(error)
  if (failure === null) return false
  shown.value = failure
  clearTimeout(clearing)
  clearing = setTimeout(() => {
    shown.value = null
  }, FAILURE_SHOWN_MS)
  return true
}

/** The notice on screen, for the app shell to render and announce. */
export function useActionFailure(): { failure: Readonly<Ref<Failure | null>> } {
  return { failure: shown }
}
