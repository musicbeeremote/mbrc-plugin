/**
 * Sends an edit that names rows by `order`, for the queue and for a playlist.
 *
 * Both carry the `version` the rows were read at, and a refusal leaves the rows
 * held in doubt: a stale version means they moved, and a batch the host refused
 * part way may have applied some of itself. So any refusal reads the list again
 * before it is reported, and the report comes after, since a re-read clears it.
 */

import { OpError } from '../api/parse'
import { ErrorCode } from '../api/types'

export interface EditOutcome {
  /** Reads the list again; a failure here must not replace the edit's own. */
  reread: () => Promise<void>
  /** The list had moved on, so the rows on screen were not the ones edited. */
  onStale: () => void
  onFailure: (error: unknown) => void
}

/** Resolves whether the edit was applied. */
export async function sendVersioned(
  send: () => Promise<unknown>,
  { reread, onStale, onFailure }: EditOutcome,
): Promise<boolean> {
  try {
    await send()
    return true
  } catch (error) {
    await reread().catch(() => undefined)
    if (error instanceof OpError && error.code === ErrorCode.StaleList) onStale()
    else onFailure(error)
    return false
  }
}
