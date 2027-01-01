<script setup lang="ts">
import { useMediaQuery } from '@vueuse/core'
import type { Component } from 'vue'
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { RouterLink, RouterView, useRoute, useRouter } from 'vue-router'

import IconLibrary from '~icons/lucide/library'
import IconMedia from '~icons/lucide/book-headphones'
import IconMusic from '~icons/lucide/music'
import IconPlaylists from '~icons/lucide/list'
import IconQueue from '~icons/lucide/list-music'
import IconPodcast from '~icons/lucide/podcast'
import IconRadio from '~icons/lucide/radio'

import { client } from './api/client'
import { WireEvent } from './api/ops'
import { mustPair, readPairStatus } from './api/pairing'
import { Capability, Role } from './api/permissions'
import { useInspectorStore } from './stores/inspector'
import InspectorSheet from './components/InspectorSheet.vue'
import AddToPlaylistSheet from './components/AddToPlaylistSheet.vue'
import NowPlayingBar from './components/NowPlayingBar.vue'
import SettingsMenu from './components/SettingsMenu.vue'
import ThemeToggle from './components/ThemeToggle.vue'
import { useActionFailure } from './composables/actionFailure'
import { linkNotice, linkState } from './composables/linkNotice'
import { queuedNotice as queued } from './composables/queuedNotice'
import { useAnnouncer } from './composables/useAnnouncer'
import { usePositionClock } from './composables/usePositionClock'
import { usePreferences } from './composables/usePreferences'
import { useShortcuts } from './composables/useShortcuts'
import { useUpdateWatch } from './composables/useUpdateWatch'
import { useArtistImagesStore } from './stores/artistImages'
import { useSleepTimerStore } from './stores/sleepTimer'
import { useLibraryStore } from './stores/library'
import { useMediaStore } from './stores/media'
import { usePermissionsStore } from './stores/permissions'
import { useTagsStore } from './stores/tags'
import { usePlayerStore } from './stores/player'
import { useQueueStore } from './stores/queue'
import { RouteName, mediaRedirect, wideRedirect } from './router/locations'
import NowPlayingView from './views/NowPlayingView.vue'
import PairingView from './views/PairingView.vue'

/**
 * Two layouts, not one that stretches.
 *
 * Narrow is a phone: one pane at a time behind a bottom tab bar. Wide is a
 * tablet or desktop, where a single centred column would waste most of the
 * screen: a nav rail, the browse pane, and now playing all stay on screen at
 * once, so changing what is playing never hides what you were browsing.
 */
const isWide = useMediaQuery('(min-width: 768px)')

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const tab = computed(() => route.name as RouteName)

/**
 * The page title names the place on screen, and moving to another view puts
 * focus on its heading, so a screen reader hears where it arrived. A change
 * within one view (a Library level, a search) leaves focus to that view.
 */
const appTitle = document.title
watch(
  () => [route.path, route.name] as const,
  async ([, name], previous) => {
    await nextTick()
    const heading = document.querySelector<HTMLElement>('#main h1')
    const place = heading?.textContent?.trim()
    document.title = place ? `${place} · ${appTitle}` : appTitle
    if (!heading || previous === undefined || previous[1] === name) return
    heading.tabIndex = -1
    heading.focus({ preventScroll: true })
  },
)

const needsPairing = ref(false)
const ready = ref(false)
/** Pairing to gain a Party Mode role, which the app works without. */
const pairingForRole = ref(false)

const player = usePlayerStore()
usePositionClock()
const update = useUpdateWatch()
const queue = useQueueStore()
const library = useLibraryStore()
const media = useMediaStore()
const permissions = usePermissionsStore()
const tags = useTagsStore()
const artistImages = useArtistImagesStore()
const sleepTimer = useSleepTimerStore()
const preferences = usePreferences()

interface Tab {
  id: RouteName
  to: string
  label: string
  icon: Component
  /** Whether the tab is a destination right now; always, when absent. */
  visible?: () => boolean
  /** Listed under More on the phone bar, which has room for four places. */
  more?: boolean
}

const TABS: Tab[] = [
  // Now playing owns the right rail on a wide screen, so it is not a destination
  // there. A phone rotated into a tablet layout on the Playing tab would
  // otherwise land on a pane that no longer exists.
  {
    id: RouteName.Playing,
    to: '/playing',
    label: 'common.nav.playing',
    icon: IconMusic,
    visible: () => !isWide.value,
  },
  { id: RouteName.Queue, to: '/queue', label: 'common.nav.queue', icon: IconQueue },
  { id: RouteName.Library, to: '/library', label: 'common.nav.library', icon: IconLibrary },
  { id: RouteName.Playlists, to: '/lists', label: 'common.nav.playlists', icon: IconPlaylists },
  {
    id: RouteName.Podcasts,
    to: '/podcasts',
    label: 'common.nav.podcasts',
    icon: IconPodcast,
    more: true,
  },
  // Media is a place only once turned on and while MusicBee files something
  // there: most libraries have none, and a tab that always opens empty is noise.
  {
    id: RouteName.Media,
    to: '/media',
    label: 'common.nav.media',
    icon: IconMedia,
    visible: () => preferences.showMedia && media.sources.length > 0,
    more: true,
  },
  { id: RouteName.Radio, to: '/radio', label: 'common.nav.radio', icon: IconRadio, more: true },
]

/** Keys do only what the buttons for them would, so a refused key is a quiet one. */
function when(capability: Capability, action: () => void): () => void {
  return () => {
    if (permissions.can(capability)) action()
  }
}

useShortcuts(() => ({
  playPause: when(Capability.Playback, () => void player.playPause()),
  next: when(Capability.Playback, () => void player.next()),
  previous: when(Capability.Playback, () => void player.previous()),
  volume: player.volume,
  setVolume: (value) => {
    if (permissions.can(Capability.Volume)) void player.setVolume(value)
  },
  toggleMute: when(Capability.Volume, () => void player.setMuted(!player.muted)),
}))

const PARTY_NOTES: Partial<Record<Role, string>> = {
  [Role.Guest]: 'common.party.guest',
  [Role.Dj]: 'common.party.dj',
  [Role.Listener]: 'common.party.listener',
}

/** Why controls are missing, for a browser Party Mode has limited. */
const partyNote = computed(() => (permissions.role && PARTY_NOTES[permissions.role]) ?? 'common.party.on')

/** The server judges a socket by who it was when it opened, so a new role needs a new one. */
function onPairedForRole() {
  pairingForRole.value = false
  client.reconnect()
  void permissions.refresh()
}

const { message: notice, announce, announceWhen } = useAnnouncer()

// The banners below appear with their text already in them, which a screen
// reader does not reliably read, so each change is also announced.
const link = computed(() => linkState(player.connected, player.retrying))
let lossAnnounced = false
watch(link, (state) => {
  const key = linkNotice(state, lossAnnounced)
  lossAnnounced = state !== 'connected'
  if (key) announce(t(key))
})
announceWhen(
  () => update.available.value !== null,
  () => t('common.state.updated', { version: update.available.value }),
)

watch(queued, (shown) => {
  if (shown) announce(t('library.queued', shown.count))
})

const { failure } = useActionFailure()
watch(failure, (shown) => {
  if (shown) announce(t(shown.key, shown.params ?? {}))
})

/** What a screen reader hears when the track changes, which it otherwise never would. */
const announcement = computed(() => {
  const { track } = player
  if (!track?.title) return ''
  return track.artist_display
    ? t('player.announce.trackBy', { title: track.title, artist: track.artist_display })
    : t('player.announce.track', { title: track.title })
})

const tabs = computed(() => TABS.filter((entry) => entry.visible?.() ?? true))
const barTabs = computed(() => tabs.value.filter((entry) => !entry.more))
const moreTabs = computed(() => tabs.value.filter((entry) => entry.more))

// Immediate, because the redirect has to happen on the first evaluation too: a
// window that is already wide when the app loads never fires a change, and
// Playing is not a destination here, so `main` would render nothing at all.
watch(
  [isWide, tab],
  ([wide, name]) => {
    const target = wideRedirect(wide, name)
    if (target) void router.replace(target)
  },
  { immediate: true },
)

// Media turned off, or never on, is not a place: a bookmark or the switch
// itself must not leave the reader on a pane the navigation no longer offers.
watch(
  [() => preferences.showMedia, tab],
  ([show, name]) => {
    const target = mediaRedirect(show, name)
    if (target) void router.replace(target)
  },
  { immediate: true },
)

/** Whether the stores and the app's own listeners are bound; `start` runs again after re-pairing. */
let bound = false

function bind() {
  bound = true
  useInspectorStore().bind()
  player.bind()
  queue.bind()
  library.bind()
  media.bind()
  update.bind()
  permissions.bind()
  tags.bind()
  artistImages.bind()
  sleepTimer.bind()
  client.on(WireEvent.AuthRequired, async () => {
    // A refusal is only the user's to fix while pairing is enforced. With it off
    // there is no code to enter, so reconnect rather than show a screen that
    // cannot help; the client has already stopped retrying on its own.
    if (!mustPair(await readPairStatus())) {
      client.connect()
      return
    }
    needsPairing.value = true
    ready.value = false
  })
  client.on(WireEvent.ServerShutdown, () => {
    // A deliberate stop, not a dropped cable: retrying into a MusicBee that is
    // closing achieves nothing, so stop until the user reloads.
    client.disconnect()
    player.connected = false
  })
}

function start() {
  if (!bound) bind()
  client.connect()
  ready.value = true
}

onMounted(async () => {
  needsPairing.value = mustPair(await readPairStatus())
  if (!needsPairing.value) start()
})

onUnmounted(() => client.disconnect())

/** Focus rather than navigate: the URL is the app's state, and `#main` is not part of it. */
function skipToMain() {
  document.querySelector<HTMLElement>('#main')?.focus()
}

/** Reloading is what picks up the bundle the new plugin serves. */
function reload() {
  globalThis.location.reload()
}

function onPaired() {
  needsPairing.value = false
  start()
}
</script>

<template>
  <PairingView v-if="needsPairing" @paired="onPaired" />
  <PairingView
    v-else-if="pairingForRole"
    optional
    @paired="onPairedForRole"
    @cancel="pairingForRole = false"
  />

  <!-- Installed, the app draws under the status bar (iOS asks for that, so the
       artwork reaches the top edge), so the shell keeps the inset clear. -->
  <div v-else-if="ready" class="relative flex h-full flex-col pt-[env(safe-area-inset-top)]">
    <a
      href="#main"
      @click.prevent="skipToMain"
      class="sr-only z-50 rounded-control bg-accent px-3 py-2 text-sm text-on-accent focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
    >
      {{ $t('common.nav.skip') }}
    </a>
    <!-- Announced through the live region when it appears, so not a status itself. -->
    <p
      v-if="failure && link === 'connected'"
      class="fade-in pointer-events-none absolute inset-x-0 top-[calc(env(safe-area-inset-top)+0.5rem)] z-40 mx-auto w-fit max-w-[90%] rounded-full bg-surface-2 px-3 py-1 text-center text-2xs tracking-wide text-ink shadow-lg"
    >
      {{ $t(failure.key, failure.params ?? {}) }}
    </p>
    <!-- Floats rather than taking a row: most drops last a second, and a row
         that comes and goes moves the whole app under the reader's finger. -->
    <p
      v-if="link === 'retrying'"
      class="fade-in pointer-events-none absolute inset-x-0 top-[calc(env(safe-area-inset-top)+0.5rem)] z-40 mx-auto w-fit rounded-full bg-surface-2 px-3 py-1 text-2xs tracking-wide text-ink-soft shadow-lg"
      role="status"
    >
      {{ $t('common.state.reconnecting') }}
    </p>

    <!-- Chased for about two minutes and not there. A button rather than a
         spinner: the reader knows whether MusicBee is running and the page
         does not, and retrying at them forever only costs battery. -->
    <button
      v-else-if="link === 'lost'"
      class="bg-surface-2 px-3 py-2.5 text-center text-xs font-medium text-accent"
      @click="client.connect()"
    >
      {{ $t('common.state.disconnected') }}
    </button>

    <!-- Party Mode hid some controls; say so, and offer the way to more. -->
    <p
      v-if="permissions.mayPair"
      class="flex items-center justify-center gap-2 bg-surface-2 p-1.5 text-center text-2xs text-ink-soft"
      role="status"
    >
      {{ $t(partyNote) }}
      <button class="text-accent underline" @click="pairingForRole = true">
        {{ $t('pairing.title') }}
      </button>
    </p>

    <!-- The plugin was replaced under this page, so what it is running is a
         build the server no longer serves. Reloading is the whole fix. -->
    <button
      v-if="update.available.value"
      class="bg-accent-soft px-3 py-2.5 text-center text-xs font-medium text-accent"
      @click="reload()"
    >
      {{ $t('common.state.updated', { version: update.available.value }) }}
    </button>

    <div class="flex min-h-0 flex-1">
      <!-- Wide: a persistent nav rail instead of the bottom bar. -->
      <nav
        v-if="isWide"
        class="flex w-20 shrink-0 flex-col gap-2 border-r border-surface-2 p-2 lg:w-44 lg:p-3"
        :aria-label="$t('common.nav.label')"
      >
        <RouterLink
          v-for="entry in tabs"
          :key="entry.id"
          :to="entry.to"
          class="flex flex-col items-center gap-1 rounded-control py-2 text-2xs transition-colors lg:flex-row lg:gap-3 lg:px-3 lg:text-sm"
          :class="
            tab === entry.id
              ? 'bg-accent-soft text-accent font-medium'
              : 'text-ink-soft hover:bg-surface-2/50'
          "
          :aria-current="tab === entry.id ? 'page' : undefined"
        >
          <component :is="entry.icon" class="size-5 shrink-0" />
          {{ $t(entry.label) }}
        </RouterLink>

        <ThemeToggle variant="rail" />
        <SettingsMenu variant="rail" />
      </nav>

      <main id="main" class="relative min-w-0 flex-1" tabindex="-1">
        <RouterView />
        <!-- Announced through the live region, so this copy is only for the eye. -->
        <Transition
          enter-from-class="translate-y-2 opacity-0"
          leave-to-class="translate-y-2 opacity-0"
          enter-active-class="transition duration-150 motion-reduce:transition-none"
          leave-active-class="transition duration-300 motion-reduce:transition-none"
        >
          <p
            v-if="queued"
            class="pointer-events-none absolute inset-x-0 bottom-3 mx-auto w-fit max-w-[calc(100%-1.5rem)] rounded-full bg-ink px-4 py-2 text-center text-sm text-surface shadow-lg"
            aria-hidden="true"
          >
            {{ $t('library.queued', queued.count) }}
          </p>
        </Transition>
      </main>

      <!-- Wide: now playing is always on screen, never a place you navigate to. -->
      <aside
        v-if="isWide"
        :aria-label="$t('player.heading')"
        class="w-[clamp(20rem,30vw,32rem)] shrink-0 overflow-y-auto border-l border-surface-2"
      >
        <NowPlayingView aside />
      </aside>
    </div>

    <!-- Narrow: a compact bar so transport is reachable from every tab. -->
    <NowPlayingBar
      v-if="!isWide && tab !== RouteName.Playing"
      role="region"
      :aria-label="$t('player.heading')"
      @open="router.push('/playing')"
    />

    <!-- Four places and More, which holds the rest and the settings. Narrower
         than 22rem, which a large text size makes a phone, the labels go and
         every item gets an equal share. -->
    <nav
      v-if="!isWide"
      class="@container flex border-t border-surface-2 pb-[env(safe-area-inset-bottom)]"
      :aria-label="$t('common.nav.label')"
    >
      <div class="flex min-w-0 flex-1" :style="{ flexGrow: barTabs.length }">
        <RouterLink
          v-for="entry in barTabs"
          :key="entry.id"
          :to="entry.to"
          class="mobile-tab flex min-w-0 flex-1 flex-col items-center gap-1 py-2 text-2xs font-medium transition-colors"
          :class="tab === entry.id ? 'text-accent' : 'text-outline'"
          :aria-current="tab === entry.id ? 'page' : undefined"
        >
          <component :is="entry.icon" class="size-5" />
          <span class="max-w-full truncate @max-[22rem]:sr-only">{{ $t(entry.label) }}</span>
        </RouterLink>
      </div>

      <SettingsMenu variant="bar" :places="moreTabs" :current="tab" />
    </nav>

    <InspectorSheet />
    <AddToPlaylistSheet />

    <p class="sr-only" role="status">{{ announcement }}</p>
    <p class="sr-only" role="status">{{ notice }}</p>
  </div>
</template>
