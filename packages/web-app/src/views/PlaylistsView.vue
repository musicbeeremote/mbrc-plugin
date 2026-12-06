<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'

import IconCheck from '~icons/lucide/check'
import IconBack from '~icons/lucide/chevron-left'
import IconFolder from '~icons/lucide/folder'
import IconGrip from '~icons/lucide/grip-vertical'
import IconPlaylists from '~icons/lucide/list'
import IconListChecks from '~icons/lucide/list-checks'
import IconListPlus from '~icons/lucide/list-plus'
import IconPlay from '~icons/lucide/play'
import IconPlus from '~icons/lucide/plus'
import IconSearch from '~icons/lucide/search'
import IconTrash from '~icons/lucide/trash-2'

import { coverUrl, formatDuration, trackLabel } from '../api/display'
import { Capability } from '../api/permissions'
import { QueryField, QueueMode } from '../api/types'
import CoverPlaceholder from '../components/CoverPlaceholder.vue'
import EmptyState from '../components/EmptyState.vue'
import PlayingIndicator from '../components/PlayingIndicator.vue'
import QueueMenu from '../components/QueueMenu.vue'
import { browsePlaylists, playlistLabel } from '../composables/playlistFolders'
import { noteQueued } from '../composables/queuedNotice'
import { useQueueSelection } from '../composables/queueSelection'
import { useRunTime } from '../composables/runTime'
import { useAnnouncer } from '../composables/useAnnouncer'
import { useDragSort } from '../composables/useDragSort'
import { useLazyRows } from '../composables/useLazyRows'
import {
  openPlaylistFromRoute,
  playlistPathFromRoute,
  playlistQueryFieldFromRoute,
  playlistQueryFromRoute,
  playlistsRoute,
  playlistTracksRoute,
} from '../router/locations'
import { useLibraryStore } from '../stores/library'
import { usePlaylistsStore } from '../stores/playlists'
import { usePlayerStore } from '../stores/player'
import { usePlaylistStore } from '../stores/playlist'
import { usePlaylistPicker } from '../stores/playlistPicker'
import { usePermissionsStore } from '../stores/permissions'

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const library = useLibraryStore()
const playlists = usePlaylistsStore()
const player = usePlayerStore()
const playlist = usePlaylistStore()
const permissions = usePermissionsStore()
const runTime = useRunTime()
const picker = usePlaylistPicker()

/** The folder being looked at, as segments. Empty is the playlists root. */
const path = computed(() => playlistPathFromRoute(route.query))

/** The playlist open, if any. The URL says which, so a reload keeps it open. */
const openUrl = computed(() => openPlaylistFromRoute(route.query))

/** What it is narrowed to, which the address carries for the same reason. */
const openQuery = computed(() => playlistQueryFromRoute(route.query))

/** And which column that reads, so a shared link searches what it was told to. */
const openField = computed(() => playlistQueryFieldFromRoute(route.query))

/** The columns a search can be pointed at, in the order the row reads them. */
const FIELDS = [QueryField.Any, QueryField.Title, QueryField.Artist, QueryField.Album] as const

const here = computed(() => browsePlaylists(playlists.playlists, path.value))

const heading = computed(() =>
  openUrl.value ? playlist.name : (path.value.at(-1) ?? ''),
)

/** Matches the row height below, in rem, which the virtual list needs stated. */
const ROW_REM = ref(3.5)

const tracks = computed(() => playlist.tracks)

const { list, containerProps, wrapperProps } = useLazyRows(tracks, {
  rowRem: ROW_REM,
  hasMore: computed(() => playlist.hasMore),
  loading: computed(() => playlist.loading),
  loadMore: async () => {
    if (openUrl.value) await playlist.load(openUrl.value, true)
  },
})

onMounted(() => {
  void playlists.load()
})

/**
 * Rows picked for removal or for another playlist, keyed by `order`.
 *
 * Held against the playlist's version and search, as the queue's are: an
 * `order` only names a track in the list it was read from.
 */
const selection = useQueueSelection(
  tracks,
  computed(() => playlist.version),
  computed(() => playlist.query),
)

/**
 * Dragging reorders the playlist itself, so it is offered only on the whole
 * list: under a search, the row two places down is not the slot two places down.
 */
const canReorder = computed(
  () =>
    playlist.editable &&
    playlist.query === '' &&
    !selection.active.value &&
    permissions.can(Capability.PlaylistEdit),
)

const { announce, announceWhen } = useAnnouncer()

const drag = useDragSort(
  () => tracks.value.length,
  (from, to) => {
    const moved = tracks.value[from]
    const target = tracks.value[to]
    return moved && target ? playlist.move(moved.order, target.order) : undefined
  },
  (position, total) => announce(t('common.reorder.moved', { position, total })),
)

announceWhen(
  () => playlist.stale && !playlist.failure,
  () => t('playlists.reloaded'),
)

async function selectAll() {
  await playlist.loadAll()
  selection.selectAll()
}

function removeSelected() {
  const orders = selection.orders.value
  selection.stop()
  void playlist.remove(orders)
}

function addSelectedTo() {
  const paths = playlist.tracks
    .filter((track) => selection.has(track.order))
    .map((track) => track.src)
  selection.stop()
  picker.show({ srcs: paths })
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && selection.active.value) selection.stop()
}

onMounted(() => document.addEventListener('keydown', onKeydown))
onUnmounted(() => document.removeEventListener('keydown', onKeydown))

/** How long the delete button stays armed before it forgets it was pressed. */
const DELETE_ARMED_MS = 4000

const deleteArmed = ref(false)
let disarm: ReturnType<typeof setTimeout> | undefined = undefined

/**
 * Deleting takes two presses, as clearing the queue does.
 *
 * A playlist is saved work that cannot be brought back from here, and the
 * button sits beside play. The arming lapses on its own.
 */
async function deleteOpen() {
  const url = openUrl.value
  if (!url) return
  if (!deleteArmed.value) {
    deleteArmed.value = true
    announce(t('playlists.action.deleteArmed'))
    disarm = setTimeout(() => (deleteArmed.value = false), DELETE_ARMED_MS)
    return
  }
  clearTimeout(disarm)
  deleteArmed.value = false
  if (!(await playlist.deletePlaylist(url))) return
  announce(t('playlists.deleted'))
  await router.push(playlistsRoute(path.value))
}

onUnmounted(() => clearTimeout(disarm))

/** A playlist made here is filed in the folder being looked at. */
function newPlaylist() {
  picker.show(null, path.value.join('\\'))
}

/** Open whenever the address carries a term, so a shared link shows its search. */
const searching = ref(openQuery.value !== '')
const searchInput = ref<HTMLInputElement | null>(null)
const term = ref(openQuery.value)
const field = ref<QueryField>(openField.value)

const SEARCH_DEBOUNCE_MS = 250
let debounce = 0

/** A box you have to click into after asking for it is a box that was not asked for. */
async function toggleSearch() {
  searching.value = !searching.value
  if (searching.value) {
    await nextTick()
    searchInput.value?.focus()
  } else if (term.value !== '') {
    term.value = ''
    field.value = QueryField.Any
  }
}

// The search is part of the address, so it survives a reload and can be shared,
// exactly as the library's is.
watch(term, (value) => {
  window.clearTimeout(debounce)
  debounce = window.setTimeout(() => {
    if (!openUrl.value || value.trim() === openQuery.value) return
    void router.replace(
      playlistTracksRoute(openUrl.value, path.value, { search: value, field: field.value }),
    )
  }, SEARCH_DEBOUNCE_MS)
})

// Changing the column is not typing, so it takes effect at once rather than
// after the pause that keeps a keystroke from being a request of its own.
watch(field, (value) => {
  if (!openUrl.value || term.value.trim() === '') return
  void router.replace(
    playlistTracksRoute(openUrl.value, path.value, { search: term.value, field: value }),
  )
})

// The address is what says which playlist is open, so opening, closing and a
// pasted link all arrive here rather than through three separate paths.
watch(
  [openUrl, openQuery, openField],
  ([url, q, f], previous) => {
    const [wasUrl, wasQuery, wasField] = previous ?? [undefined, undefined, undefined]
    if (url === wasUrl && q === wasQuery && f === wasField && playlist.tracks.length > 0) return
    if (url !== wasUrl) {
      selection.stop()
      clearTimeout(disarm)
      deleteArmed.value = false
      playlist.close()
      term.value = q
      field.value = f
      searching.value = q !== ''
    }
    if (url) void playlist.search(url, q, f)
  },
  { immediate: true },
)

/** Back leaves the playlist first, and only then the folder. */
function back() {
  if (openUrl.value) router.push(playlistsRoute(path.value))
  else router.push(playlistsRoute(path.value.slice(0, -1)))
}

async function queueTrack(src: string, mode: QueueMode) {
  await (mode === QueueMode.Now ? library.playNow([src], src) : library.queue([src], mode))
  noteQueued(1, mode)
}

function onRowPress(src: string, order: number, event: MouseEvent) {
  if (selection.active.value) selection.toggle(order, event.shiftKey)
  else if (permissions.canQueue(QueueMode.Now, 1)) void queueTrack(src, QueueMode.Now)
}

/** What the open playlist holds: how many tracks, and how long they run. */
const summary = computed(() => {
  const count = t('playlists.trackCount', playlist.total)
  const length = runTime(playlist.totalDurationMs)
  return length === '' ? count : `${count} · ${length}`
})

</script>

<template>
  <div class="flex h-full flex-col">
    <div class="flex flex-wrap items-center gap-2 border-b border-surface-2 p-3">
      <button
        v-if="path.length > 0 || openUrl"
        class="tap-target -ml-1 rounded-control p-1 text-accent transition-colors"
        :aria-label="$t('common.action.back')"
        @click="back()"
      >
        <IconBack class="size-5" />
      </button>
      <div class="min-w-20 flex-1">
        <h1 class="block truncate text-sm font-medium">
          {{ !openUrl && path.length === 0 ? $t('playlists.title') : heading }}
        </h1>
        <!-- What is in it, which is the question opening one asks. -->
        <span v-if="openUrl" class="block truncate text-2xs text-outline">
          {{ summary }}
        </span>
      </div>

      <!-- The trail, so a folder three deep still says where it is. -->
      <span v-if="!openUrl && path.length > 1" class="ml-auto truncate text-2xs text-outline">
        {{ path.slice(0, -1).join(' / ') }}
      </span>

      <template v-if="openUrl">
        <button
          class="rounded-control p-2 text-ink-soft transition-colors hover:bg-surface-2/60"
          :aria-label="$t('playlists.action.search')"
          @click="toggleSearch()"
        >
          <IconSearch class="size-4" />
        </button>
        <button
          v-if="playlist.editable && playlist.total > 0 && permissions.can(Capability.PlaylistEdit)"
          class="rounded-control p-2 text-ink-soft transition-colors hover:bg-surface-2/60"
          :class="{ 'text-accent': selection.active.value }"
          :aria-label="$t('queue.select.start')"
          :aria-pressed="selection.active.value"
          :title="$t('queue.select.start')"
          @click="selection.active.value ? selection.stop() : selection.start()"
        >
          <IconListChecks class="size-4" />
        </button>
        <button
          v-if="permissions.can(Capability.PlaylistEdit)"
          class="relative rounded-control p-2 transition-colors hover:bg-surface-2/60"
          :class="deleteArmed ? 'text-danger' : 'text-ink-soft'"
          :aria-label="deleteArmed ? $t('playlists.action.deleteConfirm') : $t('playlists.action.delete')"
          :title="$t('playlists.action.delete')"
          @click="deleteOpen"
        >
          <IconTrash class="size-4" />
          <span v-if="deleteArmed" class="armed-label bg-danger text-on-danger" aria-hidden="true">
            {{ $t('playlists.action.deleteConfirm') }}
          </span>
        </button>
        <button
          v-if="permissions.can(Capability.QueueReplace)"
          class="rounded-control p-2 text-accent transition-colors hover:bg-surface-2/60"
          :aria-label="$t('playlists.action.play', { name: playlist.name })"
          @click="playlists.play(openUrl)"
        >
          <IconPlay class="size-4" />
        </button>
      </template>
      <button
        v-else-if="permissions.can(Capability.PlaylistEdit)"
        class="ml-auto flex shrink-0 items-center gap-1 rounded-full bg-surface-2 px-3 py-1 text-sm transition-colors hover:bg-surface-2/60"
        @click="newPlaylist"
      >
        <IconPlus class="size-4" />
        {{ $t('playlists.action.new') }}
      </button>
    </div>

    <div
      v-if="openUrl && selection.active.value"
      class="flex flex-wrap items-center gap-2 border-b border-surface-2 p-3"
    >
      <span class="text-sm font-medium">
        {{ $t('queue.select.count', selection.count.value) }}
      </span>
      <button
        class="rounded-full bg-surface-2 px-3 py-1 text-sm"
        @click="selection.allPicked.value ? selection.clear() : selectAll()"
      >
        {{ selection.allPicked.value ? $t('queue.select.none') : $t('queue.select.all') }}
      </button>
      <button
        class="ml-auto flex items-center gap-1 rounded-full bg-surface-2 px-3 py-1 text-sm transition-colors disabled:opacity-40"
        :disabled="selection.count.value === 0"
        @click="addSelectedTo"
      >
        <IconListPlus class="size-4" />
        {{ $t('playlists.select.addTo') }}
      </button>
      <button
        class="flex items-center gap-1 rounded-full px-3 py-1 text-sm transition-colors disabled:opacity-40"
        :class="selection.count.value > 0 ? 'bg-danger text-on-danger' : 'bg-surface-2'"
        :disabled="selection.count.value === 0"
        @click="removeSelected"
      >
        <IconTrash class="size-4" />
        {{ $t('playlists.select.remove', selection.count.value) }}
      </button>
      <button class="rounded-full bg-accent px-3 py-1 text-sm text-on-accent" @click="selection.stop()">
        {{ $t('queue.select.done') }}
      </button>
    </div>

    <p
      v-if="openUrl && playlist.failure"
      class="bg-danger/10 p-2 text-center text-xs text-danger"
      role="alert"
    >
      {{ $t('playlists.failed', { reason: playlist.failure }) }}
    </p>
    <p
      v-else-if="openUrl && playlist.stale"
      class="bg-accent-soft p-2 text-center text-xs text-accent"
    >
      {{ $t('playlists.reloaded') }}
    </p>

    <!-- Narrowing is server-side: filtering the rows that happen to be paged in
         would answer with the looked-for track missing and no way to say why. -->
    <div v-if="openUrl && searching" class="flex items-center gap-2 border-b border-surface-2 px-3 py-2">
      <input
        ref="searchInput"
        v-model="term"
        type="search"
        class="min-w-0 flex-1 rounded-control bg-surface-2 px-3 py-2 text-sm placeholder:text-outline"
        :placeholder="$t('playlists.searchPlaceholder')"
        :aria-label="$t('playlists.searchPlaceholder')"
      />
      <!-- Which column the term reads. Beside the box rather than in a menu,
           because it changes what the box means. -->
      <select
        v-model="field"
        class="rounded-control bg-surface-2 px-2 py-2 text-xs text-ink-soft"
        :aria-label="$t('playlists.searchField')"
      >
        <option v-for="name in FIELDS" :key="name" :value="name">
          {{ $t(`playlists.field.${name}`) }}
        </option>
      </select>
    </div>

    <ul
      v-show="!openUrl && (here.folders.length > 0 || here.playlists.length > 0)"
      class="flex-1 overflow-y-auto"
    >
      <li v-for="folder in here.folders" :key="folder">
        <button
          class="flex w-full items-center gap-3 border-b border-surface-2 px-3 py-3 text-left transition-colors hover:bg-surface-2/40 active:bg-surface-2/70"
          @click="router.push(playlistsRoute([...path, folder]))"
        >
          <IconFolder class="size-5 shrink-0 text-outline" />
          <span class="min-w-0 flex-1 truncate">{{ folder }}</span>
        </button>
      </li>

      <li v-for="entry in here.playlists" :key="entry.playlist_id" class="flex items-center border-b border-surface-2">
        <!-- Opening a playlist rather than playing it: what is in one is a
             question with an answer now, and playing it is one tap further. -->
        <button
          class="flex min-w-0 flex-1 items-center gap-3 px-3 py-3 text-left transition-colors hover:bg-surface-2/40 active:bg-surface-2/70"
          @click="router.push(playlistTracksRoute(entry.playlist_id, path))"
        >
          <IconPlaylists class="size-5 shrink-0 text-outline" />
          <span class="min-w-0 flex-1 truncate">{{ playlistLabel(entry) }}</span>
        </button>
        <button
          v-if="permissions.can(Capability.QueueReplace)"
          class="mr-2 rounded-control p-2 text-accent transition-colors hover:bg-surface-2/60"
          :aria-label="$t('playlists.action.play', { name: playlistLabel(entry) })"
          @click="playlists.play(entry.playlist_id)"
        >
          <IconPlay class="size-4" />
        </button>
      </li>
    </ul>

    <!-- One playlist's tracks. Virtualised and paged like the library's own
         list, because a playlist is as long as someone made it.

         It stands down when it holds nothing: it stretches, and so does the
         notice that replaces it, so two of them would split the pane and leave
         the message stranded in the bottom half. -->
    <div
      v-if="openUrl && playlist.tracks.length > 0"
      v-bind="containerProps"
      class="flex-1 overflow-y-auto"
    >
      <div v-bind="wrapperProps" role="list" :aria-label="heading">
        <div
          v-for="row in list"
          :key="row.data.order"
          role="listitem"
          :aria-setsize="playlist.total"
          :aria-posinset="row.index + 1"
          data-drag-row
          :data-drag-index="row.index"
          class="@container flex items-center border-b border-surface-2"
          :class="[
            { 'bg-accent-soft': selection.has(row.data.order) },
            row.index === drag.from.value ? 'relative z-10 bg-surface shadow-lg' : 'transition-transform',
          ]"
          :style="{
            height: `${ROW_REM}rem`,
            transform: `translateY(${row.index === drag.from.value ? drag.offset.value : drag.shift(row.index)}px)`,
          }"
        >
          <button
            v-if="selection.active.value"
            role="checkbox"
            class="tap-target ml-2 grid size-6 shrink-0 place-items-center rounded-control border transition-colors"
            :class="selection.has(row.data.order) ? 'border-accent bg-accent text-on-accent' : 'border-outline text-transparent'"
            :aria-checked="selection.has(row.data.order)"
            :aria-label="$t('queue.select.toggle', { title: row.data.title })"
            @click="selection.toggle(row.data.order, $event.shiftKey)"
          >
            <IconCheck class="size-4" />
          </button>
          <button
            v-else-if="canReorder"
            class="tap-target ml-1 cursor-grab touch-none p-1 text-outline transition-colors hover:text-ink"
            data-drag-handle
            :aria-label="$t('playlists.action.reorder', { title: row.data.title })"
            aria-describedby="playlist-reorder-hint"
            aria-keyshortcuts="ArrowUp ArrowDown"
            @keydown="drag.nudge(row.index, $event)"
            @pointerdown="drag.start(row.index, $event)"
            @pointermove="drag.move"
            @pointerup="drag.drop"
            @pointercancel="drag.drop"
          >
            <IconGrip class="size-4" />
          </button>
          <div
            class="relative ml-3 size-10 shrink-0 overflow-hidden rounded-control bg-surface-2 @max-[14rem]:hidden"
          >
            <img
              v-if="coverUrl(row.data.cover_hash)"
              :src="coverUrl(row.data.cover_hash) ?? undefined"
              alt=""
              loading="lazy"
              class="h-full w-full object-cover"
            />
            <CoverPlaceholder v-else :name="row.data.artist_display" />
            <div
              v-if="row.data.src === player.track?.src"
              class="absolute inset-0 grid place-items-center bg-surface/90"
            >
              <PlayingIndicator class="text-accent" />
            </div>
          </div>
          <button
            class="min-w-0 flex-1 px-3 text-left"
            :aria-current="row.data.src === player.track?.src || undefined"
            @click="onRowPress(row.data.src, row.data.order, $event)"
          >
            <span
              class="block min-w-0 truncate text-sm/tight"
              :class="{ 'font-semibold text-accent': row.data.src === player.track?.src }"
            >
              {{ trackLabel(row.data.title, row.data.src) }}
            </span>
            <span class="mt-0.5 block truncate text-2xs/tight text-outline">
              {{ row.data.artist_display || $t('common.unknown.artist') }} &middot;
              {{ row.data.album || $t('common.unknown.album') }}
            </span>
          </button>
          <span class="text-2xs tabular-nums text-outline @max-[18rem]:hidden">
            {{ formatDuration(row.data.duration_ms) }}
          </span>
          <QueueMenu
            v-if="!selection.active.value"
            :label="$t('library.action.more', { title: row.data.title })"
            playlist
            @select="(mode) => queueTrack(row.data.src, mode)"
            @playlist="picker.show({ srcs: [row.data.src] })"
          />
          <span v-else class="w-3 shrink-0"></span>
        </div>
      </div>
    </div>

    <p id="playlist-reorder-hint" class="sr-only">{{ $t('common.reorder.hint') }}</p>

    <EmptyState
      v-if="!playlist.loading && openUrl && playlist.total === 0"
      :icon="IconPlaylists"
      :title="playlist.query ? $t('playlists.noMatches') : $t('playlists.emptyPlaylist')"
    />

    <EmptyState
      v-if="
        !playlists.loading &&
        !openUrl &&
        here.folders.length === 0 &&
        here.playlists.length === 0
      "
      :icon="IconPlaylists"
      :title="$t('playlists.empty')"
    />
  </div>
</template>
