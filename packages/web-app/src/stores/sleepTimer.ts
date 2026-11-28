import { defineStore } from 'pinia'
import { computed, ref } from 'vue'

import { client } from '../api/client'
import { OpError } from '../api/parse'
import { Op, WireEvent } from '../api/ops'
import type { OpRequests } from '../api/ops'
import { Capability } from '../api/permissions'
import type { AutoShutdown, AutoShutdownStatus } from '../api/responses'
import { PowerAction } from '../api/types'

import { usePermissionsStore } from './permissions'

/** The longest timer the server takes, in minutes. */
export const MAX_MINUTES = 1440

/** How the end of a timer is shaped; both off unless asked for. */
export interface TimerOptions {
  fadeOut: boolean
  completeLastTrack: boolean
}

/** Whether `action` needs this device ticked under Access rather than a Party Mode role. */
export function needsPowerGrant(action: PowerAction): boolean {
  return action !== PowerAction.Stop
}

/**
 * The server's one auto-shutdown timer, which every client sees and any may replace.
 *
 * The status is read on every connect and patched from `auto_shutdown_changed`.
 * The countdown is kept as a deadline on this clock rather than a number of
 * milliseconds, so a view ticks it down without asking the server again.
 *
 * `powerAllowed` starts false: offering sleep or shut down before the server has
 * said this device may is offering a button that will be refused.
 */
export const useSleepTimerStore = defineStore('sleepTimer', () => {
  const permissions = usePermissionsStore()

  const timer = ref<AutoShutdown | null>(null)
  /** When the countdown reaches zero, in `Date.now()` time; null with no timer. */
  const deadline = ref<number | null>(null)
  const powerAllowed = ref(false)
  /** Why the last set or cancel was refused, until the next one lands. */
  const refusal = ref<string | null>(null)

  const action = computed(() => timer.value?.action ?? null)

  function apply(status: AutoShutdown, now = Date.now()) {
    timer.value = status
    deadline.value = status.action === null ? null : now + status.remaining_ms
  }

  function applyStatus(status: AutoShutdownStatus, now = Date.now()) {
    apply(status, now)
    powerAllowed.value = status.power_allowed
  }

  /** What is left at `now`, never below zero; null with no timer. */
  function remainingAt(now: number): number | null {
    return deadline.value === null ? null : Math.max(0, deadline.value - now)
  }

  /** Whether this browser may set a timer that ends in `kind`. */
  function maySet(kind: PowerAction): boolean {
    return needsPowerGrant(kind) ? powerAllowed.value : permissions.can(Capability.Playback)
  }

  /** The server guards a power timer by the grant and a stop timer by the Playback capability. */
  const mayCancel = computed(() => {
    const current = action.value
    return current !== null && maySet(current)
  })

  /** The actions worth offering, in the order the menu lists them. */
  const offered = computed(() => Object.values(PowerAction).filter((kind) => maySet(kind)))

  async function refresh() {
    applyStatus(await client.call(Op.SystemAutoShutdown))
  }

  /** Sends one set or cancel, keeping a refusal as text instead of throwing it. */
  async function send(data: OpRequests[typeof Op.SystemSetAutoShutdown]) {
    try {
      applyStatus(await client.call(Op.SystemSetAutoShutdown, data))
      refusal.value = null
    } catch (error) {
      if (!(error instanceof OpError)) throw error
      refusal.value = error.message
    }
  }

  /** Starts a timer, replacing the one before it. */
  function start(kind: PowerAction, minutes: number, options: TimerOptions) {
    return send({
      action: kind,
      minutes,
      fade_out: options.fadeOut,
      complete_last_track: options.completeLastTrack,
    })
  }

  function cancel() {
    return send({ action: 'cancel' })
  }

  function bind() {
    client.on(WireEvent.ConnectionChanged, (data) => {
      if (data.connected) void refresh()
    })
    client.on(WireEvent.AutoShutdownChanged, (status) => apply(status))
  }

  return {
    timer,
    action,
    deadline,
    powerAllowed,
    refusal,
    offered,
    mayCancel,
    maySet,
    remainingAt,
    apply,
    refresh,
    start,
    cancel,
    bind,
  }
})
