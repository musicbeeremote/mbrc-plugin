import { afterEach, describe, expect, it, vi } from 'vitest'

import { ARMED_MS, useArmedAction } from './useArmedAction'

afterEach(() => {
  vi.useRealTimers()
})

describe('useArmedAction', () => {
  it('acts on the second press only, and says so on the first', () => {
    const onArm = vi.fn<() => void>()
    const { armed, press } = useArmedAction(onArm)

    expect(press()).toBe(false)
    expect(armed.value).toBe(true)
    expect(onArm).toHaveBeenCalledTimes(1)
    expect(press()).toBe(true)
    expect(armed.value).toBe(false)
  })

  it('forgets the first press after a while', () => {
    vi.useFakeTimers()
    const { armed, press } = useArmedAction(() => undefined)

    press()
    vi.advanceTimersByTime(ARMED_MS)

    expect(armed.value).toBe(false)
    expect(press()).toBe(false)
  })

  it('starts over after being disarmed', () => {
    const { armed, press, disarm } = useArmedAction(() => undefined)

    press()
    disarm()

    expect(armed.value).toBe(false)
    expect(press()).toBe(false)
  })

  it('does not lapse between two presses in time', () => {
    vi.useFakeTimers()
    const { press } = useArmedAction(() => undefined)

    press()
    vi.advanceTimersByTime(ARMED_MS - 1)

    expect(press()).toBe(true)
  })
})
