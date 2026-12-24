import { afterEach, describe, expect, it, vi } from 'vitest'

import { OpError, TransportError } from '../api/parse'
import { ErrorCode } from '../api/types'

import { FAILURE_SHOWN_MS, describeFailure, reportFailure, useActionFailure } from './actionFailure'

afterEach(() => {
  vi.useRealTimers()
})

describe('describeFailure', () => {
  it('says a Party Mode or permission refusal was not allowed', () => {
    const error = new OpError({ code: ErrorCode.Forbidden, message: 'needs playback' })

    expect(describeFailure(error)?.key).toBe('common.failure.notAllowed')
  })

  it('says a dropped connection is why nothing happened', () => {
    expect(describeFailure(new TransportError('connection closed'))?.key).toBe(
      'common.failure.offline',
    )
  })

  it('gives any other refusal with the server reason', () => {
    const error = new OpError({ code: ErrorCode.Unavailable, message: 'no track' })

    expect(describeFailure(error)).toStrictEqual({
      key: 'common.failure.generic',
      params: { reason: 'no track' },
    })
  })

  it('leaves a programming error to the console', () => {
    expect(describeFailure(new TypeError('x is undefined'))).toBeNull()
  })
})

describe('reportFailure', () => {
  it('shows the notice for a while, then clears it', () => {
    vi.useFakeTimers()
    const { failure } = useActionFailure()

    expect(reportFailure(new TransportError('reconnecting'))).toBe(true)
    expect(failure.value?.key).toBe('common.failure.offline')

    vi.advanceTimersByTime(FAILURE_SHOWN_MS)

    expect(failure.value).toBeNull()
  })

  it('reports nothing for a bug', () => {
    expect(reportFailure(new RangeError('bad'))).toBe(false)
  })
})
