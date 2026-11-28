<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'

import { formatDuration } from '../api/display'
import { PowerAction } from '../api/types'
import { MAX_MINUTES, useSleepTimerStore } from '../stores/sleepTimer'

/**
 * Sets, replaces or cancels the server's one auto-shutdown timer.
 *
 * The timer is the server's state, shared by every client, so nothing here goes
 * in the URL: a link that started a timer on open would power off a PC. Only
 * the actions this browser may set are offered, and an empty minutes field is
 * no timer at all rather than a zero-minute one, so it starts nothing.
 */
const props = defineProps<{ remainingMs: number | null }>()

const { t } = useI18n()
const sleep = useSleepTimerStore()

const PRESETS = [15, 30, 45, 60, 90, 120] as const

const kind = ref<PowerAction>(PowerAction.Stop)
const minutes = ref<number | ''>(30)
const fadeOut = ref(false)
const completeLastTrack = ref(false)
const sending = ref(false)

// A running timer is what the form edits, so a replace starts from what is set.
watch(
  () => sleep.timer,
  (timer) => {
    if (!timer?.action) return
    kind.value = timer.action
    fadeOut.value = timer.fade_out
    completeLastTrack.value = timer.complete_last_track
  },
  { immediate: true },
)

// The choice falls back to one still on offer when a grant or role is taken away.
watch(
  () => sleep.offered,
  (offered) => {
    const [first] = offered
    if (first !== undefined && !offered.includes(kind.value)) kind.value = first
  },
  { immediate: true },
)

const validMinutes = computed(() => {
  const { value } = minutes
  return typeof value === 'number' && Number.isInteger(value) && value >= 1 && value <= MAX_MINUTES
})

const canStart = computed(
  () => !sending.value && validMinutes.value && sleep.offered.includes(kind.value),
)

/** What the timer will do and when, in a sentence. */
const statusLine = computed(() => {
  const { action } = sleep
  if (action === null) return t('player.sleep.off')
  const time = formatDuration(props.remainingMs)
  if (sleep.timer?.waiting_for_track) return t('player.sleep.waiting', { time })
  return t(`player.sleep.status.${action}`, { time })
})

/** The options the running timer was set with, as one line; empty when neither. */
const echoedOptions = computed(() => {
  const { timer } = sleep
  if (!timer) return ''
  return [
    timer.complete_last_track ? t('player.sleep.completeLastTrack') : '',
    timer.fade_out ? t('player.sleep.fadeOut') : '',
  ]
    .filter(Boolean)
    .join(' · ')
})

const powerHidden = computed(() => !sleep.powerAllowed)

async function start() {
  if (!canStart.value || typeof minutes.value !== 'number') return
  sending.value = true
  try {
    await sleep.start(kind.value, minutes.value, {
      fadeOut: fadeOut.value,
      completeLastTrack: completeLastTrack.value,
    })
  } finally {
    sending.value = false
  }
}

async function cancel() {
  sending.value = true
  try {
    await sleep.cancel()
  } finally {
    sending.value = false
  }
}

const CHOICE =
  'flex cursor-pointer items-center justify-center rounded-control border border-surface-2 px-3 py-2 text-sm text-ink-soft transition-colors hover:bg-surface-2/60 has-[:checked]:border-accent has-[:checked]:bg-accent-soft has-[:checked]:text-accent has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-accent'
</script>

<template>
  <div class="space-y-5 py-2">
    <section
      class="rounded-panel bg-surface-2/50 p-4"
      :class="sleep.timer?.final_countdown ? 'text-danger' : 'text-ink'"
    >
      <p class="text-base font-semibold tabular-nums">{{ statusLine }}</p>
      <p v-if="sleep.timer?.final_countdown" class="mt-1 text-sm">
        {{ $t('player.sleep.finalCountdown') }}
      </p>
      <p v-if="sleep.action && echoedOptions" class="mt-1 text-sm text-ink-soft">
        {{ echoedOptions }}
      </p>
      <button
        v-if="sleep.action && sleep.mayCancel"
        class="mt-3 rounded-control bg-danger px-4 py-2 text-sm text-on-danger disabled:opacity-50"
        :disabled="sending"
        @click="cancel"
      >
        {{ $t('player.sleep.cancel') }}
      </button>
      <p v-else-if="sleep.action" class="mt-2 text-sm text-ink-soft">
        {{ $t('player.sleep.cannotCancel') }}
      </p>
    </section>

    <form v-if="sleep.offered.length > 0" class="space-y-5" @submit.prevent="start">
      <fieldset>
        <legend class="mb-2 text-sm text-outline">{{ $t('player.sleep.then') }}</legend>
        <div class="grid grid-cols-2 gap-2">
          <label v-for="option in sleep.offered" :key="option" :class="CHOICE">
            <input v-model="kind" type="radio" name="sleep-action" :value="option" class="sr-only" />
            {{ $t(`player.sleep.action.${option}`) }}
          </label>
        </div>
        <p v-if="powerHidden" class="mt-2 text-2xs text-outline">
          {{ $t('player.sleep.powerHint') }}
        </p>
      </fieldset>

      <fieldset>
        <legend class="mb-2 text-sm text-outline">{{ $t('player.sleep.after') }}</legend>
        <div class="grid grid-cols-3 gap-2">
          <label v-for="preset in PRESETS" :key="preset" :class="CHOICE">
            <input v-model="minutes" type="radio" name="sleep-minutes" :value="preset" class="sr-only" />
            {{ $t('player.sleep.minutes', { n: preset }) }}
          </label>
        </div>
        <label class="mt-3 flex items-center gap-2 text-sm text-ink-soft">
          {{ $t('player.sleep.custom') }}
          <input
            v-model.number="minutes"
            type="number"
            inputmode="numeric"
            min="1"
            :max="MAX_MINUTES"
            step="1"
            class="w-24 rounded-control border border-surface-2 bg-surface px-2 py-1.5 text-ink tabular-nums"
            :aria-invalid="!validMinutes"
            aria-describedby="sleep-minutes-range"
          />
          <span id="sleep-minutes-range" class="text-2xs text-outline">
            {{ $t('player.sleep.range', { max: MAX_MINUTES }) }}
          </span>
        </label>
      </fieldset>

      <fieldset class="space-y-2">
        <label class="flex items-center gap-2 text-sm text-ink-soft">
          <input v-model="completeLastTrack" type="checkbox" class="size-4 accent-accent" />
          {{ $t('player.sleep.completeLastTrack') }}
        </label>
        <label class="flex items-center gap-2 text-sm text-ink-soft">
          <input v-model="fadeOut" type="checkbox" class="size-4 accent-accent" />
          {{ $t('player.sleep.fadeOut') }}
        </label>
      </fieldset>

      <div class="flex flex-wrap items-center gap-3">
        <button
          type="submit"
          class="rounded-control bg-accent px-5 py-2 text-sm text-on-accent disabled:opacity-50"
          :disabled="!canStart"
        >
          {{ sleep.action ? $t('player.sleep.replace') : $t('player.sleep.start') }}
        </button>
      </div>
    </form>
    <p v-else class="text-sm text-ink-soft">{{ $t('player.sleep.noneOffered') }}</p>

    <p v-if="sleep.refusal" class="text-sm text-danger" role="alert">{{ sleep.refusal }}</p>
  </div>
</template>
