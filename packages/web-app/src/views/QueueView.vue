<script setup lang="ts">
import { computed, nextTick, onMounted, watch } from 'vue'
import { useI18n } from 'vue-i18n'

import IconInfo from '~icons/lucide/info'
import IconCheck from '~icons/lucide/check'
import IconGrip from '~icons/lucide/grip-vertical'
import IconListChecks from '~icons/lucide/list-checks'
import IconListPlus from '~icons/lucide/list-plus'
import IconLocate from '~icons/lucide/locate-fixed'
import IconNoResults from '~icons/lucide/search-x'
import IconQueue from '~icons/lucide/list-music'
import IconSearch from '~icons/lucide/search'
import IconTrash from '~icons/lucide/trash-2'
import IconX from '~icons/lucide/x'

import { formatDuration, trackLabel } from '../api/display'
import { Capability } from '../api/permissions'
import { ShuffleMode } from '../api/types'
import AlbumArt from '../components/AlbumArt.vue'
import { useSearchField } from '../composables/useSearchField'
import EmptyState from '../components/EmptyState.vue'
import PlayingIndicator from '../components/PlayingIndicator.vue'
import { heardRows } from '../composables/queueHeard'
import { playingRow, reachedPlaying } from '../composables/queuePlaying'
import { useQueueSelection } from '../composables/queueSelection'
import { useArmedAction } from '../composables/useArmedAction'
import { useEscapeToStop } from '../composables/useEscapeToStop'
import { useRunTime } from '../composables/runTime'
import { useAnnouncer } from '../composables/useAnnouncer'
import { useDragSort } from '../composables/useDragSort'
import { useLazyRows } from '../composables/useLazyRows'
import { usePlayerStore } from '../stores/player'
import { usePlaylistPicker } from '../stores/playlistPicker'
import { useInspectorStore } from '../stores/inspector'
import { useQueueStore } from '../stores/queue'
import { usePermissionsStore } from '../stores/permissions'

const inspector = useInspectorStore()
const queue = useQueueStore()
const permissions = usePermissionsStore()
const player = usePlayerStore()
const { t } = useI18n()
const runTime = useRunTime()

/**
 * The filter over the queue.
 *
 * A search reads the rest of the queue first: filtering the rows that happen to
 * be paged in answers with the looked-for track missing and no way to say why.
 */
const { term, clearSearch } = useSearchField()

watch(term, (value) => {
  if (value !== '') void queue.loadAll()
})

const rows = computed(() => {
  const needle = term.value.trim().toLowerCase()
  if (needle === '') return queue.items
  return queue.items.filter((item) =>
    [item.title, item.artist_display, item.album].some((field) =>
      field.toLowerCase().includes(needle),
    ),
  )
})

const selection = useQueueSelection(
  rows,
  computed(() => queue.version),
  term,
)

/**
 * Dragging reorders the queue itself, so it is offered only on the full list.
 *
 * Up Next is play order, which for a shuffled queue is not storage order: a row
 * moved two places down there names no storage slot to move it to.
 */
const canReorder = computed(
  () =>
    !queue.upNext &&
    term.value === '' &&
    !selection.active.value &&
    permissions.can(Capability.QueueEdit),
)

/** Selecting is only worth offering when something can be done with a selection. */
const canSelect = computed(
  () => permissions.can(Capability.QueueEdit) || permissions.can(Capability.PlaylistEdit),
)

/** Select all takes every row the view shows, so the rows not paged in yet are read first. */
async function selectAll() {
  await queue.loadAll()
  selection.selectAll()
}

/**
 * One press removes the whole selection. Picking the rows was already the
 * deliberate step, unlike clearing, which a single stray tap could trigger.
 */
function removeSelected() {
  const orders = selection.orders.value
  selection.stop()
  void queue.remove(orders)
}

const picker = usePlaylistPicker()

/** The picked tracks, in queue order, for a playlist. The selection ends, as it does on removal. */
function addSelectedTo() {
  const paths = queue.items.filter((item) => selection.has(item.order)).map((item) => item.src)
  selection.stop()
  picker.show({ srcs: paths })
}

function onRowPress(order: number, event: MouseEvent) {
  if (selection.active.value) selection.toggle(order, event.shiftKey)
  else if (permissions.can(Capability.Playback)) void queue.play(order)
}

useEscapeToStop(selection)

/** The playing row among those shown, or -1 until it is paged in. */
const playing = computed(() => playingRow(rows.value, player.listOrder, player.track?.src))

/**
 * Rows already heard, dimmed. Worked out here rather than refetched: the ranks
 * the server sent go stale on every track change, and rebuilding them costs a
 * walk of the whole queue.
 */
const heard = computed(() =>
  heardRows(rows.value, player.shuffle === null ? undefined : player.track?.src, player.shuffle !== ShuffleMode.Off),
)

/** Uniform, because both the virtual list and the drag maths need it to be. */
const ROW_REM = 3.5
const rowRem = computed(() => ROW_REM)

const { list, containerProps, wrapperProps, scrollTo } = useLazyRows(
  rows,
  {
    rowRem,
    hasMore: computed(() => queue.hasMore),
    loading: computed(() => queue.loading),
    loadMore: () => queue.load(true),
  },
)

const { announce, announceWhen } = useAnnouncer()

/**
 * Scrolls to the playing row on open, when it is already held and the reader
 * has not scrolled. Focus stays where it is: opening a tab is not asking to
 * land on a row, and paging a long queue in unasked costs a read per page.
 */
async function showPlayingOnOpen() {
  await nextTick()
  const index = playing.value
  if (index < 0 || term.value !== '' || containerProps.ref.value?.scrollTop !== 0) return
  scrollTo(index, { block: 'center' })
}

/**
 * Pages in up to the playing track, scrolls it into view and moves focus to it.
 *
 * Paging judges the whole queue rather than the rows a search shows, so a
 * search that hides the track does not read on to the end looking for it.
 */
async function showPlaying() {
  await queue.loadUntil(() => reachedPlaying(queue.items, player.listOrder, player.track?.src))
  const index = playing.value
  if (index < 0) {
    announce(t('queue.playingMissing'))
    return
  }
  scrollTo(index, { block: 'center' })
  await nextTick()
  containerProps.ref.value
    ?.querySelector<HTMLElement>(`[data-drag-index="${index}"] [data-row-main]`)
    ?.focus({ preventScroll: true })
}

onMounted(async () => {
  await queue.load()
  await showPlayingOnOpen()
})

/**
 * Clearing takes two presses: emptying the queue cannot be undone, and the
 * button sits beside the view toggles.
 */
const { armed: clearArmed, press: pressClear } = useArmedAction(() =>
  announce(t('queue.action.clearArmed')),
)

async function clearQueue() {
  if (pressClear() && (await queue.clear())) announce(t('queue.cleared'))
}

/**
 * What the queue holds: how many tracks, and how long they run.
 *
 * While a search is open the count says how much of the queue it matched, and
 * the run time stays out of it: it describes the queue, not the matches, and
 * two numbers about different things read as one.
 */
const summary = computed(() => {
  if (!queue.loaded) return ''
  if (term.value !== '') {
    return t('queue.found', { shown: rows.value.length, total: queue.total })
  }
  const count = t('queue.count', queue.total)
  const length = runTime(queue.totalDurationMs)
  return length === '' ? count : `${count} · ${length}`
})

const drag = useDragSort(
  () => rows.value.length,
  (from, to) => {
    const moved = rows.value[from]
    const target = rows.value[to]
    return moved && target ? queue.move(moved.order, target.order) : undefined
  },
  (position, total) => announce(t('common.reorder.moved', { position, total })),
)

announceWhen(
  () => queue.stale && !queue.failure,
  () => t('queue.reloaded'),
)

/** How many rows the list says it has: the whole queue, or what a search matched. */
const setSize = computed(() => (term.value === '' ? queue.total : rows.value.length))
</script>

<template>
  <div class="flex h-full flex-col">
    <h1 class="sr-only">{{ $t('common.nav.queue') }}</h1>
    <div
      v-if="selection.active.value"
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
        v-if="permissions.can(Capability.PlaylistEdit)"
        class="ml-auto flex items-center gap-1 rounded-full bg-surface-2 px-3 py-1 text-sm transition-colors disabled:opacity-40"
        :disabled="selection.count.value === 0"
        @click="addSelectedTo"
      >
        <IconListPlus class="size-4" />
        {{ $t('playlists.select.addTo') }}
      </button>
      <button
        v-if="permissions.can(Capability.QueueEdit)"
        class="flex items-center gap-1 rounded-full px-3 py-1 text-sm transition-colors disabled:opacity-40"
        :class="selection.count.value > 0 ? 'bg-danger text-on-danger' : 'bg-surface-2'"
        :disabled="selection.count.value === 0"
        @click="removeSelected"
      >
        <IconTrash class="size-4" />
        {{ $t('queue.select.remove', selection.count.value) }}
      </button>
      <button class="rounded-full bg-accent px-3 py-1 text-sm text-on-accent" @click="selection.stop()">
        {{ $t('queue.select.done') }}
      </button>
    </div>

    <!-- The run time drops to a line of its own on a phone, so neither it nor
         the view switch has to wrap inside the row. -->
    <div v-else class="flex flex-wrap items-center gap-x-2 gap-y-1 border-b border-surface-2 p-3">
      <button
        class="shrink-0 rounded-full px-3 py-1.5 text-sm font-medium whitespace-nowrap transition-colors"
        :class="
          queue.upNext
            ? 'bg-surface-2'
            : 'bg-accent text-on-accent'
"
        :aria-pressed="!queue.upNext"
        @click="queue.setView(false)"
      >
        {{ $t('queue.view.full') }}
      </button>
      <button
        class="shrink-0 rounded-full px-3 py-1.5 text-sm font-medium whitespace-nowrap transition-colors"
        :class="
          queue.upNext
            ? 'bg-accent text-on-accent'
            : 'bg-surface-2'
"
        :aria-pressed="queue.upNext"
        @click="queue.setView(true)"
      >
        {{ $t('queue.view.upNext') }}
      </button>
      <span class="order-last min-h-lh basis-full text-xs text-outline sm:order-none sm:ml-auto sm:basis-auto">{{
        summary
      }}</span>
      <div class="ml-auto flex items-center gap-2 sm:ml-0">
        <button
          v-if="queue.total > 0 && player.track"
          class="tap-target rounded-control p-1 text-outline transition-colors hover:text-ink"
          :aria-label="$t('queue.action.showPlaying')"
          :title="$t('queue.action.showPlaying')"
          :aria-busy="queue.loading"
          @click="showPlaying"
        >
          <IconLocate class="size-4" />
        </button>
        <button
          v-if="queue.total > 0 && permissions.can(Capability.QueueEdit)"
          class="tap-target rounded-control p-1 transition-colors"
          :class="clearArmed ? 'text-accent' : 'text-outline hover:text-ink'"
          :aria-label="clearArmed ? $t('queue.action.clearConfirm') : $t('queue.action.clear')"
          @click="clearQueue"
        >
          <IconTrash class="size-4" />
          <span v-if="clearArmed" class="armed-label bg-accent text-on-accent" aria-hidden="true">
            {{ $t('queue.action.clearConfirm') }}
          </span>
        </button>
        <button
          v-if="queue.total > 0 && permissions.can(Capability.PlaylistEdit)"
          class="tap-target rounded-control p-1 text-outline transition-colors hover:text-ink"
          :aria-label="$t('queue.action.saveAs')"
          :title="$t('queue.action.saveAs')"
          @click="picker.show({ now_playing: true })"
        >
          <IconListPlus class="size-4" />
        </button>
        <button
          v-if="queue.total > 0 && canSelect"
          class="tap-target rounded-control p-1 text-outline transition-colors hover:text-ink"
          :aria-label="$t('queue.select.start')"
          :title="$t('queue.select.start')"
          @click="selection.start()"
        >
          <IconListChecks class="size-4" />
        </button>
      </div>
    </div>

    <!-- Searching only narrows what is shown. Nothing here changes what is
         playing: the queue is where you were, and typing must not lose it. -->
    <div class="relative border-b border-surface-2 px-3 py-2">
      <IconSearch class="pointer-events-none absolute top-1/2 left-5 size-4 -translate-y-1/2 text-outline" />
      <input
        ref="searchInput"
        id="queue-search"
        v-model="term"
        name="queue-search"
        type="search"
        class="w-full rounded-control border border-surface-2 bg-transparent py-1.5 pr-10 pl-8 text-sm"
        :placeholder="$t('queue.search.placeholder')"
        :aria-label="$t('queue.search.placeholder')"
      />
      <button
        v-if="term !== ''"
        class="tap-target absolute top-1/2 right-4 -translate-y-1/2 rounded-control p-1 text-outline transition-colors hover:text-ink"
        :aria-label="$t('queue.search.clear')"
        @click="clearSearch"
      >
        <IconX class="size-4" />
      </button>
    </div>

    <p
      v-if="queue.failure"
      class="bg-danger/10 p-2 text-center text-xs text-danger"
      role="alert"
    >
      {{ $t(queue.failedRead ? 'queue.readFailed' : 'queue.failed', { reason: queue.failure }) }}
      <button
        v-if="queue.failedRead"
        class="tap-target ml-1 text-accent underline disabled:opacity-40"
        :disabled="queue.loading"
        @click="queue.load()"
      >
        {{ $t('common.retry') }}
      </button>
    </p>
    <p v-else-if="queue.stale" class="bg-accent-soft p-2 text-center text-xs text-accent">
      {{ $t('queue.reloaded') }}
    </p>

    <div v-show="rows.length > 0" v-bind="containerProps" class="flex-1">
      <div v-bind="wrapperProps" role="list" :aria-label="$t('common.nav.queue')">
        <div
        v-for="{ index, data: item } in list"
        :key="item.order"
        role="listitem"
        :aria-setsize="setSize"
        :aria-posinset="index + 1"
        data-drag-row
        :data-drag-index="index"
        class="@container flex cursor-pointer items-center gap-3 border-b border-surface-2 px-3 transition-colors hover:bg-surface-2/40 active:bg-surface-2/70"
        :class="[
          { 'opacity-40': !queue.upNext && heard(index) && !selection.has(item.order) },
          { 'bg-accent-soft': selection.has(item.order) },
          index === drag.from.value ? 'relative z-10 bg-surface shadow-lg' : 'transition-transform',
        ]"
        :style="{
          height: `${ROW_REM}rem`,
          transform: `translateY(${index === drag.from.value ? drag.offset.value : drag.shift(index)}px)`,
        }"
      >
        <button
          v-if="selection.active.value"
          role="checkbox"
          class="tap-target -ml-1 grid size-6 shrink-0 place-items-center rounded-control border transition-colors"
          :class="selection.has(item.order) ? 'border-accent bg-accent text-on-accent' : 'border-outline text-transparent'"
          :aria-checked="selection.has(item.order)"
          :aria-label="$t('queue.select.toggle', { title: item.title })"
          @click="selection.toggle(item.order, $event.shiftKey)"
        >
          <IconCheck class="size-4" />
        </button>
        <button
          v-else-if="canReorder"
          class="tap-target -ml-1 cursor-grab touch-none p-1 text-outline transition-colors hover:text-ink"
          data-drag-handle
          :aria-label="$t('queue.action.reorder', { title: item.title })"
          aria-describedby="queue-reorder-hint"
          aria-keyshortcuts="ArrowUp ArrowDown"
          @keydown="drag.nudge(index, $event)"
          @pointerdown="drag.start(index, $event)"
          @pointermove="drag.move"
          @pointerup="drag.drop"
          @pointercancel="drag.drop"
        >
          <IconGrip class="size-4" />
        </button>
        <!-- The library is cached, so the queue knows each row's cover without
             asking for anything; the playing mark rides on it rather than
             taking a column that is blank on every row but one. -->
        <div
          class="relative size-10 shrink-0 overflow-hidden rounded-control bg-surface-2 @max-[14rem]:hidden"
        >
          <AlbumArt :item="item" />
          <div
            v-if="index === playing"
            class="absolute inset-0 grid place-items-center bg-surface/90"
          >
            <PlayingIndicator class="text-accent" />
          </div>
        </div>
        <button
          class="min-w-0 flex-1 text-left"
          data-row-main
          :aria-current="index === playing || undefined"
          @click="onRowPress(item.order, $event)"
        >
          <p
            class="truncate text-sm"
            :class="index === playing ? 'font-bold text-accent' : 'font-medium'"
          >
            {{ trackLabel(item.title, item.src) }}
          </p>
          <p class="truncate text-xs text-outline">
            {{ item.artist_display || $t('common.unknown.artist') }}
          </p>
        </button>
        <span class="text-xs tabular-nums text-outline @max-[18rem]:hidden">
          {{ formatDuration(item.duration_ms) }}
        </span>
        <button
          v-if="!selection.active.value && item.src"
          class="tap-target p-2 text-outline transition-colors hover:text-accent"
          :aria-label="$t('library.info.forTrack', { title: item.title })"
          @click.stop="inspector.show({ src: item.src })"
        >
          <IconInfo class="size-4" />
        </button>
        <button
          v-if="!selection.active.value && permissions.can(Capability.QueueEdit)"
          class="tap-target p-2 text-outline transition-colors hover:text-danger"
          :aria-label="$t('queue.action.remove', { title: item.title })"
          @click="queue.remove([item.order])"
        >
          <IconX class="size-4" />
        </button>
        </div>
      </div>
    </div>

    <p id="queue-reorder-hint" class="sr-only">{{ $t('common.reorder.hint') }}</p>

    <!-- A search that matches nothing is not an empty queue, and neither is a
         queue never read: saying so would send someone looking for tracks that are there. -->
    <EmptyState
      v-if="queue.loaded && !queue.loading && !queue.failedRead && rows.length === 0"
      :icon="term ? IconNoResults : IconQueue"
      :title="term ? $t('queue.search.none', { term }) : $t(queue.upNext ? 'queue.noUpcoming' : 'queue.empty')"
      :hint="!term && !queue.upNext ? $t('queue.emptyHint') : undefined"
    >
      <button v-if="term" class="empty-action" @click="clearSearch">{{ $t('queue.search.clear') }}</button>
      <button v-else-if="queue.upNext" class="empty-action" @click="queue.setView(false)">
        {{ $t('queue.view.full') }}
      </button>
      <RouterLink v-else class="empty-action" to="/library">{{ $t('queue.browse') }}</RouterLink>
    </EmptyState>
  </div>
</template>
