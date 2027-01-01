<script setup lang="ts">
import { useMediaQuery } from '@vueuse/core'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'

import IconBack from '~icons/lucide/chevron-left'
import IconLibrary from '~icons/lucide/library'
import IconNoResults from '~icons/lucide/search-x'
import IconPlay from '~icons/lucide/play'
import IconSearch from '~icons/lucide/search'
import IconShuffle from '~icons/lucide/shuffle'
import IconClear from '~icons/lucide/x'

import FolderView from './FolderView.vue'
import { Op } from '../api/ops'
import type { LibraryScope } from '../api/ops'
import type { AlbumEntry } from '../api/browse'
import { formatDuration, trackLabel } from '../api/display'
import { Capability } from '../api/permissions'
import { QueueMode } from '../api/types'
import AlbumGrid from '../components/AlbumGrid.vue'
import AlbumTile from '../components/AlbumTile.vue'
import ArtistPicture from '../components/ArtistPicture.vue'
import AlbumArt from '../components/AlbumArt.vue'
import CoverPlaceholder from '../components/CoverPlaceholder.vue'
import { useSearchField } from '../composables/useSearchField'
import EmptyState from '../components/EmptyState.vue'
import PlayingIndicator from '../components/PlayingIndicator.vue'
import QueueMenu from '../components/QueueMenu.vue'
import SortMenu from '../components/SortMenu.vue'
import TrackColumns, { LENGTH_COLUMN, TRACK_COLUMNS } from '../components/TrackColumns.vue'
import { albumSummary } from '../composables/albumSummary'
import { emptyHintKey } from '../composables/emptyHint'
import { flatRowsOf } from '../composables/flatRows'
import type { FlatRow } from '../composables/flatRows'
import { useGridPaging } from '../composables/useGridPaging'
import { useLazyRows } from '../composables/useLazyRows'
import { SORT_FIELDS, albumYear, carriedSort, defaultSort, libraryTab, parentPosition } from '../composables/libraryLevels'
import { folderRoute, libraryRoute, positionFromRoute } from '../router/locations'
import { useArtistImagesStore } from '../stores/artistImages'
import { useLibraryStore, LibraryLevel } from '../stores/library'
import { usePlayerStore } from '../stores/player'
import { usePlaylistPicker } from '../stores/playlistPicker'
import { usePermissionsStore } from '../stores/permissions'
import { noteQueued } from '../composables/queuedNotice'
import { queueTrack, trackOrLevel, wholeScope } from '../composables/queueTracks'

const { t } = useI18n()
const isWide = useMediaQuery('(min-width: 768px)')
const route = useRoute()
const router = useRouter()
const library = useLibraryStore()
const permissions = usePermissionsStore()
const player = usePlayerStore()
const artistImages = useArtistImagesStore()

const folders = computed(() => route.params.level === 'folders')
const supported = computed(() => permissions.operations?.has(Op.LibraryFolder))
watch([folders, supported], ([active, available]) => {
  if (active && available === false) void router.replace('/library')
}, { immediate: true })

const TABS: LibraryLevel[] = [
  LibraryLevel.Genres,
  LibraryLevel.Artists,
  LibraryLevel.Albums,
  LibraryLevel.Tracks,
]

/**
 * The URL says where the pane is, so reading it is the only way in.
 *
 * Immediate, so the first render is a read of the address that was opened
 * rather than of a default the router is about to correct.
 */
const at = computed(() => positionFromRoute(route.params.level, route.query))

/** The part of the current address that a move to `level` keeps. */
function order(level: LibraryLevel) {
  return carriedSort(level, at.value.sort, at.value.descending)
}

/**
 * Navigating is pushing an address; nothing changes the pane directly.
 *
 * The search does not travel: a term that narrowed a list of artists would
 * almost never also match that artist's album titles, and a level that came back
 * empty would read as a library with nothing in it. The order does travel, in
 * both directions, because it is how the reader wants lists read rather than a
 * property of the one in front of them.
 */
function goTo(level: LibraryLevel, add: LibraryScope = {}) {
  const scope = { ...at.value.scope, ...add }
  void router.push(libraryRoute({ level, scope }, order(level)))
}

/**
 * Which album a tile means, not just what it is called.
 *
 * Thirteen titles in a real library name more than one record - three different
 * bands have an album called Live - so the tile's own artist has to travel with
 * it. It also beats the artist in scope, which is who was browsed through
 * rather than who the record is filed under.
 */
function albumScope(entry: AlbumEntry) {
  return { album: entry.album, artist: entry.artist }
}

function openAlbum(entry: AlbumEntry) {
  void router.push(
    libraryRoute(
      { level: LibraryLevel.Tracks, scope: { ...at.value.scope, ...albumScope(entry) } },
      order(LibraryLevel.Tracks),
    ),
  )
}

/** This same place, with one thing about how it is being read changed. */
function addressOf(changes: {
  query?: string
  sort?: string
  descending?: boolean
  albumArtists?: boolean
}) {
  const { query, sort, descending, albumArtists } = at.value
  return libraryRoute(at.value, { query, sort, descending, albumArtists, ...changes })
}

/**
 * Whether the artist list is every credit or the tag albums are filed under.
 *
 * Two different lists rather than a filter of one: a library of a thousand
 * credits is a few hundred album artists, and "X feat. Y" is a row in the first
 * and not in the second.
 */
const canPickArtistTag = computed(() => at.value.level === LibraryLevel.Artists)

const sortFields = computed(() => SORT_FIELDS[at.value.level])
/** Nothing is marked while a search orders itself by how well it matched. */
const activeSort = computed(() =>
  at.value.sort ?? (at.value.query === '' ? defaultSort(at.value) : ''),
)

/** Picking the order already showing reverses it; picking another starts at A. */
function applySort(field: string) {
  const descending = field === activeSort.value ? !at.value.descending : false
  void router.replace(addressOf({ sort: field, descending }))
}

/**
 * The menus of the flat rows, so a right-click can open the row's own one.
 *
 * A desktop reader expects the row's menu at the pointer, and the row has no
 * way to draw one; opening the button it already carries keeps the two from
 * drifting apart.
 */
const hintKey = computed(() => emptyHintKey(library.query, library.scope))

const rowMenus = ref<InstanceType<typeof QueueMenu>[]>([])

function openRowMenu(index: number, event: MouseEvent) {
  rowMenus.value[index]?.openAt(event)
}

function sortLabel(field: string) {
  return t(`library.sort.${field}`)
}

/**
 * Typing must not put a request on the wire per keystroke: each one is a scan on
 * the server for the tracks level, and the answers would race each other back.
 */
const SEARCH_DEBOUNCE_MS = 250

const { term, clearSearch } = useSearchField()

let debounce: number | undefined = undefined

watch(
  at,
  (next) => {
    window.clearTimeout(debounce)
    if (folders.value) return
    term.value = next.query
    void library.show(
      { level: next.level, scope: next.scope },
      {
        query: next.query,
        sort: next.sort,
        descending: next.descending,
        albumArtists: next.albumArtists,
      },
    )
  },
  { immediate: true },
)

const tab = computed(() => libraryTab(at.value))
const up = computed(() => parentPosition(at.value))

/** One level out, keeping the order the list was being read in. */
function goUp() {
  if (up.value) void router.push(libraryRoute(up.value, order(up.value.level)))
}


// The search is part of the address, so a search is navigation like any other:
// that is what puts a result list in the history and keeps it across a reload.
watch(term, (value) => {
  window.clearTimeout(debounce)
  debounce = window.setTimeout(() => {
    if (value === at.value.query) return
    void router.replace(addressOf({ query: value }))
  }, SEARCH_DEBOUNCE_MS)
})

/** What the pane is showing: the scope drilled into, else the level itself. */
const heading = computed(() => {
  const { album, artist, genre } = library.scope
  const albumArtists = at.value.albumArtists && library.level === LibraryLevel.Artists
  return album ?? artist ?? genre ?? t(albumArtists ? 'library.albumArtists.label' : `library.tab.${library.level}`)
})

/** Only an album has more to say than its name. */
const albumDetail = computed(() =>
  at.value.scope.album === undefined ? '' : albumSummary(library.tracks),
)

function tabLabel(level: LibraryLevel) {
  return t(`library.tab.${level}`)
}

// The buttons play what the pane is showing, so they have to say which that is:
// "Play all" over a filtered list would read as playing the whole library.
const playAllLabel = computed(() =>
  library.scoped ? t('library.action.playThese', { scope: heading.value }) : t('library.action.playAll'),
)
const shuffleAllLabel = computed(() =>
  library.scoped
    ? t('library.action.shuffleThese', { scope: heading.value })
    : t('library.action.shuffleAll'),
)

async function queueScope(add: LibraryScope, mode: QueueMode) {
  noteQueued(await library.queueScope(add, { mode }), mode)
}

// A row's tracks for a playlist are scoped exactly as its queue actions scope them.
const picker = usePlaylistPicker()


const flatRows = computed<FlatRow[]>(() => flatRowsOf(library.level, library))

/** A track row carries a cover and a second line, so it is the taller of the two. */
/**
 * A flat track list reads as a table where there is room for one.
 *
 * A two-line row with the artist and album crammed under the title is a phone's
 * answer to a narrow column; given a window, every desktop player gives each
 * its own, which fits more of the library on screen and lets a column heading
 * be the thing you sort by.
 */
const asTable = computed(() => isWide.value && library.level === LibraryLevel.Tracks)

/** Row heights in rem, so a row grows with the reader's text size instead of clipping it. */
const rowRem = computed(() => {
  if (library.level !== LibraryLevel.Tracks) return 3.0625
  return asTable.value ? 2.75 : 3.75
})

const hasMore = computed(() => library.hasMore)
const loading = computed(() => library.loading)

const { list, containerProps, wrapperProps, scrollTo } = useLazyRows(flatRows, {
  rowRem,
  hasMore,
  loading,
  loadMore: () => library.load(true),
})

// The artists on screen are named each time they change; the store asks once
// they hold still.
watch(list, (rows) => {
  artistImages.want(rows.flatMap((row) => (row.data.kind === 'artist' ? [row.data.artist] : [])))
})

// A new level, a drill-down or a new search is a different list: staying at the
// old offset would open it halfway down.
watch(
  () => [library.level, library.scope, library.query],
  () => scrollTo(0),
)

const onGridScroll = useGridPaging({
  hasMore: () => library.hasMore,
  loading: () => library.loading,
  loadMore: () => library.load(true),
})

</script>

<template>
  <div class="relative flex h-full flex-col">
    <h1 class="sr-only">{{ $t('common.nav.library') }}</h1>
    <nav class="flex flex-wrap border-b border-surface-2" :aria-label="$t('common.nav.sections')">
      <button
        v-for="entry in TABS"
        :key="entry"
        class="flex-1 border-b-2 px-2 py-3 text-xs font-medium transition-colors hover:bg-surface-2/40"
        :class="
          !folders && tab === entry
            ? 'border-accent text-accent'
            : 'border-transparent text-outline hover:text-ink'
        "
        :aria-current="!folders && tab === entry ? 'page' : undefined"
        @click="router.push(libraryRoute({ level: entry, scope: {} }))"
      >
        {{ tabLabel(entry) }}
      </button>
      <button
        v-if="supported !== false"
        :disabled="!supported"
        class="flex-1 border-b-2 px-2 py-3 text-xs font-medium transition-colors hover:bg-surface-2/40"
        :class="[
          { invisible: !supported },
          folders ? 'border-accent text-accent' : 'border-transparent text-outline hover:text-ink',
        ]"
        :aria-current="folders ? 'page' : undefined"
        @click="router.push(folderRoute())"
      >
        {{ $t('library.tab.folders') }}
      </button>
    </nav>
    <template v-if="folders">
      <FolderView
        v-if="supported"
        :key="route.fullPath"
        :folder-id="typeof route.query.folder === 'string' ? route.query.folder : null"
      />
      <p v-else class="loading-pill" role="status">{{ $t('common.state.loading') }}</p>
    </template>
    <template v-else>
    <div class="flex flex-wrap items-center gap-2 px-4 pt-3 pb-1">
      <button
        v-if="up"
        class="tap-target -ml-1 rounded-control p-1 text-accent transition-colors"
        :aria-label="$t('common.action.back')"
        @click="goUp"
      >
        <IconBack class="size-5" />
      </button>

      <div class="relative min-w-24 flex-1">
        <IconSearch class="pointer-events-none absolute top-1/2 left-2 size-4 -translate-y-1/2 text-outline" />
        <input
          ref="searchInput"
          id="library-search"
          v-model="term"
          name="library-search"
          type="search"
          class="w-full rounded-control border border-surface-2 bg-transparent py-1.5 pr-10 pl-8 text-sm"
          :placeholder="$t('library.search.placeholder', { level: heading })"
          :aria-label="$t('library.search.placeholder', { level: heading })"
        />
        <button
          v-if="term !== ''"
          class="tap-target absolute top-1/2 right-1 -translate-y-1/2 rounded-control p-1 text-outline transition-colors hover:text-ink"
          :aria-label="$t('library.search.clear')"
          @click="clearSearch"
        >
          <IconClear class="size-4" />
        </button>
      </div>

      <!-- The artist switch only where it means something: the other levels
           have one list. -->
      <SortMenu
        :label="$t('library.sort.label')"
        :fields="sortFields"
        :active="activeSort"
        :descending="at.descending"
        :name="sortLabel"
        :toggle="
          canPickArtistTag
            ? {
                label: $t('library.albumArtists.label'),
                hint: $t('library.albumArtists.hint'),
                checked: at.albumArtists ?? false,
              }
            : undefined
        "
        @select="applySort"
        @toggle="router.replace(addressOf({ albumArtists: !at.albumArtists }))"
      />

      <button
        v-if="permissions.can(Capability.QueueReplace)"
        class="tap-target rounded-control p-2 text-outline transition-colors hover:text-ink"
        :aria-label="playAllLabel"
        :title="playAllLabel"
        @click="library.playAll(false)"
      >
        <IconPlay class="size-4 fill-current" />
      </button>
      <button
        v-if="permissions.can(Capability.QueueReplace)"
        class="tap-target rounded-control p-2 text-outline transition-colors hover:text-ink"
        :aria-label="shuffleAllLabel"
        :title="shuffleAllLabel"
        @click="library.playAll(true)"
      >
        <IconShuffle class="size-4" />
      </button>
    </div>

    <div class="flex items-center gap-2 px-4 pt-3 pb-2 text-xs text-ink-soft">
      <span class="truncate text-sm font-semibold tracking-tight text-ink">{{ heading }}</span>
      <span v-if="albumDetail" class="min-w-0 truncate opacity-70">{{ albumDetail }}</span>
      <span class="ml-auto min-w-14 text-center shrink-0 rounded-full bg-surface-2 px-2 py-0.5 font-medium tabular-nums">{{ library.total }}</span>
    </div>

    <TrackColumns
      v-if="asTable"
      :active="activeSort"
      :descending="at.descending"
      @sort="applySort"
    />

    <!-- Albums are a cover grid, so they page on their own; the flat levels go
         through one virtual list that renders only the rows on screen. -->
    <div
      v-if="library.level === LibraryLevel.Albums"
      v-show="library.albums.length > 0"
      class="flex-1 overflow-y-auto"
      @scroll="onGridScroll"
    >
      <AlbumGrid v-slot="{ entry }" :albums="library.albums">
        <AlbumTile
          :entry="entry"
          :label="$t('library.action.more', { title: entry.album })"
          playlist
          :detail="albumYear(entry, activeSort)"
          @open="openAlbum(entry)"
          @select="(mode) => queueScope(albumScope(entry), mode)"
          @playlist="picker.show({ ...library.scope, ...albumScope(entry) })"
        />
      </AlbumGrid>
    </div>

    <div v-else :key="library.level" v-show="library.total > 0" v-bind="containerProps" class="flex-1">
      <div v-bind="wrapperProps" role="list" :aria-label="tabLabel(tab)">
        <div
          v-for="row in list"
          :key="row.index"
          role="listitem"
          :aria-setsize="library.total"
          :aria-posinset="row.index + 1"
          class="@container flex cursor-pointer items-center border-b border-surface-2 transition-colors hover:bg-surface-2/40 active:bg-surface-2/70"
          :style="{ height: `${rowRem}rem` }"
          @contextmenu.prevent="openRowMenu(row.index, $event)"
        >
          <template v-if="row.data.kind === 'genre'">
            <button
              class="min-w-0 flex-1 px-3 text-left"
              @click="goTo(LibraryLevel.Artists, { genre: row.data.genre })"
            >
              <!-- Tracks with no genre tag are a real group worth opening, so
                   the row is named rather than left blank and unclickable-looking. -->
              <span class="block truncate" :class="{ 'text-outline italic': !row.data.genre }">
                {{ row.data.genre || $t('common.unknown.genre') }}
              </span>
            </button>
            <span class="text-2xs tabular-nums text-outline">{{ row.data.count }}</span>
            <QueueMenu
              :label="$t('library.action.more', { title: row.data.genre })"
              :ref="(el) => (rowMenus[row.index] = el as InstanceType<typeof QueueMenu>)"
              playlist
              :tracks="wholeScope"
              @select="queueScope({ genre: row.data.genre }, $event)"
              @playlist="picker.show({ ...library.scope, genre: row.data.genre })"
            />
          </template>

          <template v-else-if="row.data.kind === 'artist'">
            <div
              v-if="artistImages.showsPictures"
              class="relative ml-3 size-8 shrink-0 overflow-hidden rounded-full bg-surface-2"
            >
              <ArtistPicture
                :hash="artistImages.hashFor(row.data.artist)"
                image-class="h-full w-full object-cover"
              >
                <CoverPlaceholder :name="row.data.artist" />
              </ArtistPicture>
            </div>
            <button
              class="min-w-0 flex-1 px-3 text-left"
              @click="goTo(LibraryLevel.Albums, { artist: row.data.artist })"
            >
              <span class="block truncate">
                {{ row.data.artist || $t('common.unknown.artist') }}
              </span>
            </button>
            <span class="text-2xs tabular-nums text-outline">{{ row.data.count }}</span>
            <QueueMenu
              :inspect="artistImages.hashFor(row.data.artist) ? { artist: row.data.artist } : undefined"
              :label="$t('library.action.more', { title: row.data.artist })"
              :ref="(el) => (rowMenus[row.index] = el as InstanceType<typeof QueueMenu>)"
              playlist
              :tracks="wholeScope"
              @select="queueScope({ artist: row.data.artist }, $event)"
              @playlist="picker.show({ ...library.scope, artist: row.data.artist })"
            />
          </template>

          <template v-else-if="row.data.kind === 'track'">
            <!-- The playing mark sits on the cover rather than beside it: given
                 a column of its own it would be blank on every row but one. -->
            <div
              class="relative ml-3 size-10 shrink-0 overflow-hidden rounded-control bg-surface-2 @max-[14rem]:hidden"
            >
              <AlbumArt :item="row.data" />
              <div
                v-if="row.data.src === player.track?.src"
                class="absolute inset-0 grid place-items-center bg-surface/90"
              >
                <PlayingIndicator class="text-accent" />
              </div>
            </div>
            <!-- Wide enough for columns, so the artist and the album take one
                 each rather than sharing a second line under the title. -->
            <button
              class="min-w-0 flex-1 px-3 text-left"
              :class="asTable ? TRACK_COLUMNS : ''"
              :aria-current="row.data.src === player.track?.src || undefined"
              @click="queueTrack(row.data.src, QueueMode.Now)"
            >
              <span
                class="block min-w-0 truncate text-sm/tight font-medium"
                :class="{ 'font-semibold text-accent': row.data.src === player.track?.src }"
              >
                <!-- The number is where a track sits, not what it is called, so
                     it stays out of the way of the name it is read with. -->
                <span
                  v-if="row.data.track_no"
                  class="mr-1.5 text-2xs tabular-nums text-outline"
                >
                  {{ row.data.track_no }}
                </span>{{ trackLabel(row.data.title, row.data.src) }}
              </span>

              <template v-if="asTable">
                <span class="min-w-0 truncate text-xs text-ink-soft">
                  {{ row.data.artist_display || $t('common.unknown.artist') }}
                </span>
                <span class="min-w-0 truncate text-xs text-outline">
                  {{ row.data.album || $t('common.unknown.album') }}
                </span>
              </template>

              <span v-else class="mt-0.5 block truncate text-xs/tight text-ink-soft">
                {{ row.data.artist_display || $t('common.unknown.artist') }} &middot;
                {{ row.data.album || $t('common.unknown.album') }}
              </span>
            </button>
            <span
              class="text-2xs tabular-nums text-outline @max-[18rem]:hidden"
              :class="{ [LENGTH_COLUMN]: asTable }"
            >
              {{ formatDuration(row.data.duration_ms) }}
            </span>
            <QueueMenu
              :inspect="{ src: row.data.src }"
              :label="$t('library.action.more', { title: row.data.title })"
              :ref="(el) => (rowMenus[row.index] = el as InstanceType<typeof QueueMenu>)"
              playlist
              :tracks="trackOrLevel"
              @select="queueTrack(row.data.src, $event)"
              @playlist="picker.show({ srcs: [row.data.src] })"
            />
          </template>
        </div>
      </div>
    </div>

    <p
      v-if="library.error"
      class="border-t border-surface-2 bg-danger/10 p-3 text-center text-xs text-danger"
      role="alert"
    >
      {{ $t('library.failed', { reason: library.error }) }}
    </p>

    <EmptyState
      v-else-if="!library.loading && library.total === 0"
      :icon="library.query === '' ? IconLibrary : IconNoResults"
      :title="
        library.query === ''
          ? $t('library.empty')
          : $t('library.search.empty', { query: library.query })
      "
      :hint="hintKey ? $t(hintKey) : undefined"
    >
      <button v-if="library.query" class="empty-action" @click="clearSearch">
        {{ $t('library.search.clear') }}
      </button>
      <button v-else-if="up" class="empty-action" @click="goUp">
        {{ $t('common.action.back') }}
      </button>
    </EmptyState>

    <p v-if="library.loading" class="loading-pill" role="status">
      {{ $t('common.state.loading') }}
    </p>
    </template>
  </div>
</template>
