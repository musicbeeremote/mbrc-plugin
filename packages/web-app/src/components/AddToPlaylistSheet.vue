<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'

import IconPlaylists from '~icons/lucide/list'
import IconPlus from '~icons/lucide/plus'

import { reasonOf } from '../api/parse'
import { playlistLabel, playlistSegments } from '../composables/playlistFolders'
import { useAnnouncer } from '../composables/useAnnouncer'
import { playlistTracksRoute } from '../router/locations'
import { usePlaylistsStore } from '../stores/playlists'
import { usePlaylistStore } from '../stores/playlist'
import { usePlaylistPicker } from '../stores/playlistPicker'

import PanelSheet from './PanelSheet.vue'

const { t } = useI18n()
const { announce } = useAnnouncer()
const router = useRouter()
const picker = usePlaylistPicker()
const playlists = usePlaylistsStore()
const playlist = usePlaylistStore()

/** Characters Windows refuses in a file name, which is what a playlist name becomes. */
const RESERVED = /[<>:"/\\|?*]/u

/** How long the result stays on screen before the sheet closes itself. */
const DONE_MS = 1200

const name = ref('')
const busy = ref(false)
const failure = ref('')
const done = ref('')
let closing: ReturnType<typeof setTimeout> | undefined = undefined

const creating = computed(() => picker.source === null)
const title = computed(() => {
  if (creating.value) return t('playlists.pick.newTitle')
  if (picker.source && 'now_playing' in picker.source) return t('playlists.pick.saveQueueTitle')
  return t('playlists.pick.title')
})

/** Only lists that can take tracks: an auto playlist is a rule, not a list. */
const targets = computed(() => playlists.playlists.filter((entry) => entry.editable))

const trimmed = computed(() => name.value.trim())
const nameProblem = computed(() =>
  RESERVED.test(trimmed.value) ? t('playlists.pick.reserved') : '',
)
/** The messages about the name that are showing, for the input to point at. */
const nameErrors = computed(() => {
  const ids = [
    nameProblem.value === '' ? '' : 'playlist-name-problem',
    failure.value === '' ? '' : 'playlist-create-failure',
  ].filter(Boolean)
  return ids.length > 0 ? ids.join(' ') : undefined
})

const canCreate = computed(() => trimmed.value !== '' && nameProblem.value === '' && !busy.value)

// A sheet opened again starts clean: a result or an error from the last time
// would read as the answer to what is being asked now.
watch(
  () => picker.open,
  (open) => {
    if (!open) return
    clearTimeout(closing)
    name.value = ''
    failure.value = ''
    done.value = ''
    if (playlists.playlists.length === 0) void playlists.load()
  },
)

function finish(message: string) {
  done.value = message
  announce(message)
  closing = setTimeout(() => picker.hide(), DONE_MS)
}

async function run(action: () => Promise<void>) {
  busy.value = true
  failure.value = ''
  try {
    await action()
  } catch (error) {
    failure.value = reasonOf(error)
  } finally {
    busy.value = false
  }
}

function addTo(url: string, label: string) {
  const { source } = picker
  if (!source) return
  void run(async () => {
    const added = await playlist.addTo(url, source)
    finish(t('playlists.pick.added', { count: added, name: label }, added))
  })
}

/**
 * Creates the playlist, holding the tracks the sheet was opened with.
 *
 * Opened only to create one, it opens the new playlist too: an empty playlist
 * made and then left unseen is one the next step is to go and find.
 */
function create() {
  if (!canCreate.value) return
  const label = trimmed.value
  const { folder } = picker
  void run(async () => {
    const url = await playlist.create(label, {
      folder,
      ...(picker.source ? { source: picker.source } : {}),
    })
    if (creating.value) {
      picker.hide()
      await router.push(playlistTracksRoute(url, playlistSegments(folder)))
      return
    }
    finish(t('playlists.pick.created', { name: label }))
  })
}

function folderOf(entryName: string): string {
  return playlistSegments(entryName).slice(0, -1).join(' / ')
}
</script>

<template>
  <PanelSheet :open="picker.open" :title="title" @close="picker.hide()">
    <p v-if="done" class="py-6 text-center text-sm">{{ done }}</p>

    <template v-else>
      <form class="flex items-center gap-2" @submit.prevent="create">
        <input
          v-model="name"
          type="text"
          class="min-w-0 flex-1 rounded-control bg-surface-2 px-3 py-2 text-sm placeholder:text-outline"
          :placeholder="$t('playlists.pick.namePlaceholder')"
          :aria-label="$t('playlists.pick.namePlaceholder')"
          :aria-invalid="nameProblem !== '' || undefined"
          :aria-describedby="nameErrors"
        />
        <button
          type="submit"
          class="flex items-center gap-1 rounded-full bg-accent px-3 py-2 text-sm text-on-accent transition-opacity disabled:opacity-40"
          :disabled="!canCreate"
        >
          <IconPlus class="size-4" />
          {{ $t('playlists.pick.create') }}
        </button>
      </form>
      <!-- Polite rather than an alert: it follows the typing, and would cut
           into every keystroke being echoed. -->
      <p
        id="playlist-name-problem"
        class="text-2xs text-danger"
        :class="{ 'mt-1': nameProblem }"
        aria-live="polite"
      >
        {{ nameProblem }}
      </p>
      <p v-if="failure" id="playlist-create-failure" class="mt-2 text-xs text-danger" role="alert">
        {{ $t('playlists.pick.failed', { reason: failure }) }}
      </p>

      <template v-if="!creating">
        <h3 class="mt-4 mb-1 text-2xs font-medium tracking-wide text-outline uppercase">
          {{ $t('playlists.pick.existing') }}
        </h3>
        <p v-if="targets.length === 0 && !playlists.loading" class="py-3 text-sm text-outline">
          {{ $t('playlists.pick.none') }}
        </p>
        <ul>
          <li v-for="entry in targets" :key="entry.playlist_id">
            <button
              class="flex w-full items-center gap-3 rounded-control px-2 py-2.5 text-left transition-colors hover:bg-surface-2/60 disabled:opacity-40"
              :disabled="busy"
              @click="addTo(entry.playlist_id, playlistLabel(entry))"
            >
              <IconPlaylists class="size-4 shrink-0 text-outline" />
              <span class="min-w-0 flex-1 truncate text-sm">{{ playlistLabel(entry) }}</span>
              <span v-if="folderOf(entry.name)" class="truncate text-2xs text-outline">
                {{ folderOf(entry.name) }}
              </span>
            </button>
          </li>
        </ul>
      </template>
    </template>
  </PanelSheet>
</template>
