import { useIntervalFn } from '@vueuse/core'
import { defineStore } from 'pinia'
import { computed, ref, watch } from 'vue'

import { client } from '../api/client'
import { reasonOf } from '../api/parse'
import { Op, WireEvent } from '../api/ops'
import type { OpRequests } from '../api/ops'
import { Capability } from '../api/permissions'
import type { AutoShutdown, AutoShutdownStatus } from '../api/responses'
import { PowerAction } from '../api/types'

import { usePermissionsStore } from './permissions'

/** The longest timer the server takes, in minutes. */
export const MAX_MINUTES = 1440

/**
 * The server's one auto-shutdown timer, which every client sees and any may replace.
 *
 * The status is read on every connect and patched from `auto_shutdown_changed`.
 * The countdown is kept as a deadline on this clock rather than a number of
 * milliseconds, and a one-second clock runs only while a timer is set.
 *
 * `powerAllowed` starts false: offering sleep or shut down before the server has
 * said this device may is offering a button that will be refused.
 *
 * Replies and events may arrive in either order, so a reply to a request that
 * an event overtook updates the grant only and leaves the timer to the event.
 */
export const useSleepTimerStore = defineStore('sleepTimer', () => {
  const permissions = usePermissionsStore()

  const timer = ref<AutoShutdown | null>(null)
  /** When the countdown reaches zero, in `Date.now()` time; null with no timer. */
  const deadline = ref<number | null>(null)
  const powerAllowed = ref(false)
  /** Why the last set or cancel did not land, until the next read or request. */
  const failure = ref<string | null>(null)
  /** Counts applied events, so a reply can tell that one overtook it. */
  let events = 0

  const action = computed(() => timer.value?.action ?? null)

  const now = ref(Date.now())
  const clock = useIntervalFn(() => (now.value = Date.now()), 1000, { immediate: false })
  watch(deadline, (at) => {
    now.value = Date.now()
    if (at === null) clock.pause()
    else clock.resume()
  })

  /** What is left at `at`, never below zero; null with no timer. */
  function remainingAt(at: number): number | null {
    return deadline.value === null ? null : Math.max(0, deadline.value - at)
  }

  const remainingMs = computed(() => remainingAt(now.value))

  function apply(status: AutoShutdown, at = Date.now()) {
    timer.value = status
    deadline.value = status.action === null ? null : at + status.remaining_ms
  }

  /** Applies a reply to a request sent when `events` stood at `sent`. */
  function applyReply(status: AutoShutdownStatus, sent: number) {
    if (events === sent) apply(status)
    powerAllowed.value = status.power_allowed
  }

  function applyEvent(status: AutoShutdown) {
    events += 1
    apply(status)
  }

  /** A power timer is guarded by the device grant, a stop timer by the Playback capability. */
  function maySet(kind: PowerAction): boolean {
    return kind === PowerAction.Stop ? permissions.can(Capability.Playback) : powerAllowed.value
  }

  const mayCancel = computed(() => action.value !== null && action.value !== 'unknown' && maySet(action.value))

  /** Whether the running timer is one only a device with the grant may replace. */
  const guarded = computed(
    () => action.value !== null && action.value !== 'unknown' && action.value !== PowerAction.Stop && !powerAllowed.value,
  )

  /** The actions worth offering, in the order the menu lists them. */
  const offered = computed(() =>
    guarded.value || action.value === 'unknown' ? [] : Object.values(PowerAction).filter((kind) => maySet(kind)),
  )

  /** Whether the timer is worth a place on screen: something to set, or one running. */
  const relevant = computed(() => offered.value.length > 0 || action.value !== null)

  /**
   * Reads the status again; a failed read keeps what is shown.
   *
   * A server that predates the timer answers `unknown_op` here, which leaves
   * the timer off and the power actions hidden.
   */
  async function refresh() {
    failure.value = null
    const sent = events
    try {
      applyReply(await client.call(Op.SystemAutoShutdown), sent)
    } catch {
      // The next connect reads again.
    }
  }

  /** Sends one set or cancel, keeping why it failed as text instead of throwing it. */
  async function send(data: OpRequests[typeof Op.SystemSetAutoShutdown]) {
    const sent = events
    try {
      applyReply(await client.call(Op.SystemSetAutoShutdown, data), sent)
      failure.value = null
    } catch (error) {
      failure.value = reasonOf(error)
    }
  }

  /** Starts a timer, replacing the one before it. */
  function start(
    kind: PowerAction,
    minutes: number,
    options: { fadeOut: boolean; completeLastTrack: boolean },
  ) {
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
    client.on(WireEvent.AutoShutdownChanged, applyEvent)
  }

  return {
    timer,
    action,
    powerAllowed,
    failure,
    remainingMs,
    offered,
    mayCancel,
    guarded,
    relevant,
    remainingAt,
    apply,
    refresh,
    start,
    cancel,
    bind,
  }
})
