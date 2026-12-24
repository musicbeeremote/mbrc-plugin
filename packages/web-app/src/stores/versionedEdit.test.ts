import { describe, expect, it, vi } from 'vitest'

import { OpError } from '../api/parse'
import { ErrorCode } from '../api/types'

import { sendVersioned } from './versionedEdit'

function outcome() {
  const seen: string[] = []
  return {
    seen,
    reread: vi.fn<() => Promise<void>>(async () => {
      seen.push('reread')
    }),
    onStale: () => seen.push('stale'),
    onFailure: () => seen.push('failure'),
  }
}

describe('sendVersioned', () => {
  it('reports a stale version after reading the list again', async () => {
    const o = outcome()
    const sent = sendVersioned(async () => {
      throw new OpError({ code: ErrorCode.StaleList, message: 'moved' })
    }, o)

    await expect(sent).resolves.toBe(false)
    expect(o.seen).toStrictEqual(['reread', 'stale'])
  })

  it('reports the edit refusal even when the re-read fails too', async () => {
    const o = outcome()
    o.reread.mockRejectedValueOnce(new Error('offline'))
    const sent = sendVersioned(async () => {
      throw new OpError({ code: ErrorCode.Unavailable, message: 'host' })
    }, o)

    await expect(sent).resolves.toBe(false)
    expect(o.seen).toStrictEqual(['failure'])
  })

  it('leaves the list alone when the edit went through', async () => {
    const o = outcome()

    await expect(sendVersioned(async () => undefined, o)).resolves.toBe(true)
    expect(o.reread).not.toHaveBeenCalled()
  })
})
