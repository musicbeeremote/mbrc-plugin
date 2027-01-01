import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { call, handler, lastCall, on } from '../api/fake-client'
import { OpError } from '../api/parse'
import type { AutoShutdown } from '../api/responses'
import { PowerAction } from '../api/types'

import { usePermissionsStore } from './permissions'
import { useSleepTimerStore } from './sleepTimer'

vi.mock(import('../api/client'), () => import('../api/fake-client'))

const OFF: AutoShutdown = {
  active: false,
  action: null,
  remaining_ms: 0,
  final_countdown: false,
  waiting_for_track: false,
  fade_out: false,
  complete_last_track: false,
}

const SLEEP: AutoShutdown = {
  ...OFF,
  active: true,
  action: PowerAction.Sleep,
  remaining_ms: 1_740_000,
  fade_out: true,
}

beforeEach(() => {
  setActivePinia(createPinia())
  call.mockReset()
  on.mockReset()
})

describe('the sleep timer', () => {
  it('keeps an unknown running timer visible without offering changes', async () => {
    const sleep = useSleepTimerStore()
    call.mockResolvedValue({ ...SLEEP, action: 'unknown', power_allowed: true })
    await sleep.refresh()

    expect(sleep.relevant).toBe(true)
    expect(sleep.mayCancel).toBe(false)
    expect(sleep.offered).toStrictEqual([])
  })

  it('reads the timer and the power grant on connect', async () => {
    const sleep = useSleepTimerStore()
    sleep.bind()
    call.mockResolvedValue({ ...SLEEP, power_allowed: true })

    handler('connection_changed')({ connected: true, retrying: false })
    await vi.waitFor(() => expect(sleep.action).toBe('sleep'))

    expect(call).toHaveBeenLastCalledWith('system_auto_shutdown')
    expect(sleep.powerAllowed).toBe(true)
  })

  it('keeps a deadline, so the countdown runs without asking again', () => {
    const sleep = useSleepTimerStore()
    sleep.apply({ ...SLEEP, action: PowerAction.Stop, remaining_ms: 60_000 }, 1_000)

    expect(sleep.remainingAt(1_000)).toBe(60_000)
    expect(sleep.remainingAt(31_000)).toBe(30_000)
    expect(sleep.remainingAt(500_000)).toBe(0)
  })

  it('has no deadline with no timer set', () => {
    const sleep = useSleepTimerStore()
    sleep.apply(OFF, 1_000)

    expect(sleep.action).toBeNull()
    expect(sleep.remainingAt(1_000)).toBeNull()
  })

  // The event goes to every subscriber, and the grant is per device: an event
  // that read as "not allowed" would hide sleep from the one browser that may.
  it('keeps the power grant through an event, which does not carry it', async () => {
    const sleep = useSleepTimerStore()
    sleep.bind()
    call.mockResolvedValue({ ...OFF, power_allowed: true })
    await sleep.refresh()

    handler('auto_shutdown_changed')(SLEEP)

    expect(sleep.action).toBe('sleep')
    expect(sleep.powerAllowed).toBe(true)
  })

  it('restarts the countdown when the timer moves to its final minute', () => {
    const sleep = useSleepTimerStore()
    sleep.bind()
    vi.spyOn(Date, 'now').mockReturnValue(10_000)

    handler('auto_shutdown_changed')({ ...SLEEP, final_countdown: true, remaining_ms: 60_000 })

    expect(sleep.timer?.final_countdown).toBe(true)
    expect(sleep.remainingAt(10_000)).toBe(60_000)

    vi.restoreAllMocks()
  })

  it('sends the options along with a new timer', async () => {
    const sleep = useSleepTimerStore()
    call.mockResolvedValue({ ...SLEEP, action: 'stop', power_allowed: false })

    await sleep.start(PowerAction.Stop, 45, { fadeOut: true, completeLastTrack: false })

    expect(lastCall()).toStrictEqual([
      'system_set_auto_shutdown',
      { action: 'stop', minutes: 45, fade_out: true, complete_last_track: false },
    ])
    expect(sleep.action).toBe('stop')
  })

  it('cancels with the action alone', async () => {
    const sleep = useSleepTimerStore()
    sleep.apply(SLEEP)
    call.mockResolvedValue({ ...OFF, power_allowed: true })

    await sleep.cancel()

    expect(lastCall()).toStrictEqual(['system_set_auto_shutdown', { action: 'cancel' }])
    expect(sleep.action).toBeNull()
  })

  it('keeps a refusal as text and leaves the timer as it was', async () => {
    const sleep = useSleepTimerStore()
    sleep.apply(SLEEP)
    call.mockRejectedValue(new OpError({ code: 'forbidden', message: 'not on the list' }))

    await sleep.cancel()

    expect(sleep.failure).toBe('not on the list')
    expect(sleep.action).toBe('sleep')

    call.mockResolvedValue({ ...OFF, power_allowed: true })
    await sleep.cancel()

    expect(sleep.failure).toBeNull()
  })

  it('keeps a transport failure as text too, so the button is not silent', async () => {
    const sleep = useSleepTimerStore()
    call.mockRejectedValue(new Error('socket closed'))

    await sleep.cancel()

    expect(sleep.failure).toContain('socket closed')
  })

  it('keeps what it showed when a read fails, and clears an old failure', async () => {
    const sleep = useSleepTimerStore()
    sleep.apply(SLEEP)
    call.mockRejectedValue(new OpError({ code: 'forbidden', message: 'not on the list' }))
    await sleep.cancel()

    call.mockRejectedValue(new OpError({ code: 'unknown_op', message: 'no such op' }))
    await sleep.refresh()

    expect(sleep.action).toBe('sleep')
    expect(sleep.failure).toBeNull()
  })

  // Responses and events arrive in either order: a reply sent before the timer
  // fired must not bring it back after the event said it is gone.
  it('lets an event that overtook a reply decide the timer', async () => {
    const sleep = useSleepTimerStore()
    sleep.bind()
    sleep.apply({ ...SLEEP, action: PowerAction.Stop })
    const answer: { resolve?: (value: unknown) => void } = {}
    call.mockReturnValue(
      new Promise((resolve) => {
        answer.resolve = resolve
      }),
    )

    const reading = sleep.refresh()
    handler('auto_shutdown_changed')(OFF)
    answer.resolve?.({ ...SLEEP, action: PowerAction.Stop, power_allowed: true })
    await reading

    expect(sleep.action).toBeNull()
    expect(sleep.powerAllowed).toBe(true)
  })
})

describe('what the sleep timer offers', () => {
  it('offers only stop until the server says this device may power off', () => {
    const sleep = useSleepTimerStore()

    expect(sleep.offered).toStrictEqual(['stop'])
  })

  it('offers every action to a device on the Access list', async () => {
    const sleep = useSleepTimerStore()
    call.mockResolvedValue({ ...OFF, power_allowed: true })
    await sleep.refresh()

    expect(sleep.offered).toStrictEqual(['stop', 'close', 'sleep', 'shutdown'])
  })

  it('takes stop away from a Party Mode role without playback', () => {
    const sleep = useSleepTimerStore()
    usePermissionsStore().apply({ party_mode: true, role: 'guest', allowed: ['queue_add'] })

    expect(sleep.offered).toStrictEqual([])
  })

  // Party Mode does not reach the power grant: no role gives it or takes it away.
  it('leaves the power actions to a granted device whatever its role', async () => {
    const sleep = useSleepTimerStore()
    usePermissionsStore().apply({ party_mode: true, role: 'guest', allowed: [] })
    call.mockResolvedValue({ ...OFF, power_allowed: true })
    await sleep.refresh()

    expect(sleep.offered).toStrictEqual(['close', 'sleep', 'shutdown'])
  })

  it('stays off screen for a role that can neither set nor see a timer', () => {
    const sleep = useSleepTimerStore()
    usePermissionsStore().apply({ party_mode: true, role: 'guest', allowed: [] })

    expect(sleep.relevant).toBe(false)

    sleep.apply(SLEEP)

    expect(sleep.relevant).toBe(true)
  })

  it('offers nothing while a power timer set by a granted device runs', async () => {
    const sleep = useSleepTimerStore()
    sleep.apply(SLEEP)

    expect(sleep.guarded).toBe(true)
    expect(sleep.offered).toStrictEqual([])

    call.mockResolvedValue({ ...SLEEP, power_allowed: true })
    await sleep.refresh()

    expect(sleep.guarded).toBe(false)
    expect(sleep.offered).toStrictEqual(['stop', 'close', 'sleep', 'shutdown'])
  })

  it('cancels a power timer only with the grant, and a stop timer only with playback', () => {
    const sleep = useSleepTimerStore()
    sleep.apply(SLEEP)

    expect(sleep.mayCancel).toBe(false)

    sleep.apply({ ...SLEEP, action: PowerAction.Stop })

    expect(sleep.mayCancel).toBe(true)

    usePermissionsStore().apply({ party_mode: true, role: 'guest', allowed: [] })

    expect(sleep.mayCancel).toBe(false)
  })
})
