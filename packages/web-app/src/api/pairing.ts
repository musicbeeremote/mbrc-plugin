/**
 * `GET /api/pair/status`: whether pairing is enforced, whether this browser
 * already holds a token, and whether Party Mode is on.
 *
 * Asked rather than worked out: the token lives in a cookie the page cannot
 * read, and the settings are toggled in MusicBee while the page is open.
 */

import { z } from 'zod/mini'

export const PairStatusSchema = z.object({
  auth_required: z.boolean(),
  paired: z.boolean(),
  party_mode: z.boolean(),
})
export type PairStatus = z.infer<typeof PairStatusSchema>

/** The status, or `null` when the server cannot be reached or answers something else. */
export async function readPairStatus(): Promise<PairStatus | null> {
  try {
    const response = await fetch('/api/pair/status')
    const parsed = PairStatusSchema.safeParse(await response.json())
    return parsed.success ? parsed.data : null
  } catch {
    return null
  }
}

/** Whether this browser has to pair before it can do anything; `false` when unknown. */
export function mustPair(status: PairStatus | null): boolean {
  return status !== null && status.auth_required && !status.paired
}
