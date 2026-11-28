<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'

import { thisBrowser } from '../composables/describeBrowser'

/**
 * `optional` is pairing to gain a Party Mode role: the app works without it,
 * so the screen can be left, and it must not close itself just because the
 * server does not insist on pairing.
 */
const props = defineProps<{ optional?: boolean }>()

const emit = defineEmits<{ paired: []; cancel: [] }>()

const { t } = useI18n()

/**
 * Re-checks whether pairing is still being asked for.
 *
 * The setting can be turned off in MusicBee while this screen is open, and a
 * user typing a code nobody will ask for has no way out of it.
 */
const RECHECK_MS = 5000

const code = ref('')
const error = ref('')
const busy = ref(false)

/**
 * What this browser will be called in MusicBee's list of paired browsers.
 *
 * Filled in with what the browser can work out about itself, and editable
 * because that answer stops being useful the moment there are two of them: from
 * the panel, one Chrome on Windows looks exactly like another, and only the
 * person sitting at this one knows which it is.
 */
const name = ref(thisBrowser())

/** As long a label as the core keeps, so nothing typed here is silently cut. */
const MAX_NAME = 64

/**
 * Whether Party Mode is on, which decides where MusicBee hands out the code.
 *
 * Optional pairing only exists to gain a Party Mode role, so it starts on.
 */
const partyMode = ref(props.optional === true)

let recheck: number | undefined = undefined

async function readStatus() {
  const response = await fetch('/api/pair/status').catch(() => null)
  const status = (await response?.json().catch(() => null)) as {
    auth_required?: boolean
    party_mode?: boolean
  } | null
  if (typeof status?.party_mode === 'boolean') partyMode.value = status.party_mode
  return status
}

onMounted(async () => {
  await readStatus()
  if (props.optional) return
  recheck = window.setInterval(async () => {
    const status = await readStatus()
    if (status && status.auth_required === false) emit('paired')
  }, RECHECK_MS)
})

onUnmounted(() => {
  if (recheck !== undefined) clearInterval(recheck)
})

async function submit() {
  busy.value = true
  error.value = ''
  try {
    const response = await fetch('/api/pair', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ code: code.value, label: name.value.trim() || thisBrowser() }),
    })
    const body = (await response.json()) as { token?: string; error?: { message: string } }
    if (!response.ok || !body.token) {
      error.value = body.error?.message ?? t('pairing.failed')
      return
    }
    // Nothing is kept here: the answer set a cookie the page cannot read, which
    // is what the browser will send from now on without being asked.
    emit('paired')
  } catch {
    error.value = t('pairing.unreachable')
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div class="flex h-full flex-col items-center justify-center gap-4 p-8 text-center">
    <h1 class="text-xl font-semibold">{{ $t('pairing.title') }}</h1>
    <i18n-t
      :keypath="partyMode ? 'pairing.helpPartyMode' : 'pairing.help'"
      tag="p"
      class="max-w-xs text-sm text-outline"
      scope="global"
    >
      <template #button>
        <strong>{{ $t('pairing.button') }}</strong>
      </template>
    </i18n-t>
    <input
      v-model="code"
      :aria-label="$t('pairing.code')"
      :aria-invalid="error !== ''"
      :aria-describedby="error ? 'pairing-error' : undefined"
      inputmode="numeric"
      autocomplete="one-time-code"
      maxlength="6"
      placeholder="000000"
      class="w-40 rounded-control border border-outline/50 bg-transparent p-3 text-center text-2xl tracking-widest"
      @keyup.enter="submit"
    />
    <label class="flex w-64 flex-col gap-1 text-left">
      <span class="text-2xs text-outline">{{ $t('pairing.name') }}</span>
      <input
        v-model="name"
        :maxlength="MAX_NAME"
        autocomplete="off"
        class="rounded-control border border-outline/50 bg-transparent p-2 text-sm"
        @keyup.enter="submit"
      />
    </label>

    <button
      class="rounded-control bg-accent px-6 py-2 text-on-accent disabled:opacity-50"
      :disabled="busy || code.length === 0"
      @click="submit"
    >
      {{ $t('pairing.submit') }}
    </button>
    <button v-if="optional" class="text-sm text-outline underline" @click="emit('cancel')">
      {{ $t('pairing.cancel') }}
    </button>
    <p v-if="error" id="pairing-error" class="text-sm text-danger" role="alert">{{ error }}</p>
  </div>
</template>
