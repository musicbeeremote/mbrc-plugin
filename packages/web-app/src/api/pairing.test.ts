import { afterEach, describe, expect, it, vi } from 'vitest'

import { mustPair, readPairStatus } from './pairing'

function answer(body: unknown) {
  vi.stubGlobal('fetch', vi.fn(async () => Response.json(body)))
}

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('pair status', () => {
  it('reads the three flags', async () => {
    answer({ auth_required: true, paired: false, party_mode: true })

    await expect(readPairStatus()).resolves.toStrictEqual({
      auth_required: true,
      paired: false,
      party_mode: true,
    })
  })

  it('is null for a body of another shape', async () => {
    answer({ auth_required: 'yes' })

    await expect(readPairStatus()).resolves.toBeNull()
  })

  it('is null when the server cannot be reached', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => {
        throw new TypeError('offline')
      }),
    )

    await expect(readPairStatus()).resolves.toBeNull()
  })

  it('asks to pair only when pairing is enforced and this browser holds no token', () => {
    const status = { auth_required: true, paired: false, party_mode: false }

    expect(mustPair(status)).toBe(true)
    expect(mustPair({ ...status, paired: true })).toBe(false)
    expect(mustPair({ ...status, auth_required: false })).toBe(false)
    expect(mustPair(null)).toBe(false)
  })
})
