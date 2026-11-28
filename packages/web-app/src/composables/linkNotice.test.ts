import { describe, expect, it } from 'vitest'

import { linkNotice, linkState } from './linkNotice'

describe('linkState', () => {
  it('reads connected over retrying', () => {
    expect(linkState(true, true)).toBe('connected')
    expect(linkState(false, true)).toBe('retrying')
    expect(linkState(false, false)).toBe('lost')
  })
})

describe('linkNotice', () => {
  it('announces a drop and giving up', () => {
    expect(linkNotice('retrying', false)).toBe('common.state.reconnecting')
    expect(linkNotice('lost', true)).toBe('common.state.disconnected')
  })

  it('stays quiet on the first connect', () => {
    expect(linkNotice('connected', false)).toBeNull()
  })

  it('announces getting back after a loss was announced', () => {
    expect(linkNotice('connected', true)).toBe('common.state.reconnected')
  })
})
