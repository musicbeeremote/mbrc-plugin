<script setup lang="ts">
import { computed, ref, watch } from 'vue'

import IconMore from '~icons/lucide/ellipsis-vertical'

import { Capability } from '../api/permissions'
import { QueueMode } from '../api/types'
import { useMenu } from '../composables/useMenu'
import { useInspectorStore } from '../stores/inspector'
import type { Inspection } from '../stores/inspector'
import { usePermissionsStore } from '../stores/permissions'

/**
 * The four ways to queue something, on any row that can be queued.
 *
 * The player takes four placements and the app has only ever used two of them,
 * so a row that plays on tap has no way to say "after this one". A menu is what
 * makes the other two reachable without a second tap target per row.
 *
 * It is rendered on the body rather than in the row. A virtualised row carries
 * a transform, which makes it a stacking context, and inside one no z-index can
 * lift the menu over the navigation bar - so it is positioned against the
 * button from outside instead.
 */
const {
  label,
  inspect,
  modes,
  playlist,
  tracks = () => 1,
} = defineProps<{
  label: string
  inspect?: Inspection
  modes?: QueueMode[]
  /** Offer "Add to playlist" after the placements, for a row whose tracks can go in one. */
  playlist?: boolean
  /**
   * How many tracks a placement queues: one for a track, `null` for a scope
   * whose size only the server knows. Party Mode judges a placement by it.
   */
  tracks?: (mode: QueueMode) => number | null
}>()
const emit = defineEmits<{ select: [mode: QueueMode]; playlist: [] }>()

const inspector = useInspectorStore()
const permissions = usePermissionsStore()

const open = ref(false)
const trigger = ref<HTMLElement | null>(null)
/** Where the menu was opened from, when that was a point rather than the button. */
const from = ref<{ top: number; left: number } | null>(null)
const menu = ref<HTMLElement | null>(null)
const at = ref({ top: 0, left: 0, below: true })
const { onKeydown } = useMenu({ open, trigger, menu })

/** Matches `w-44`, and the gap the menu keeps from the window's edges. */
const MENU_WIDTH = 176
const MARGIN = 8

const LABELS: Record<QueueMode, string> = {
  [QueueMode.Now]: 'library.action.now',
  [QueueMode.Next]: 'library.action.next',
  [QueueMode.Last]: 'library.action.last',
  [QueueMode.AddAll]: 'library.action.addAll',
}

/**
 * The placements offered: all four unless a caller names fewer, less any this
 * browser's Party Mode role may not use.
 *
 * A row that stands for one track has no "add all" to offer, and a menu
 * entry that does nothing distinct is worse than one that is not there.
 */
const entries = computed(() =>
  (modes ?? [QueueMode.Now, QueueMode.Next, QueueMode.Last, QueueMode.AddAll])
    .filter((mode) => permissions.canQueue(mode, tracks(mode)))
    .map((mode) => ({ mode, label: LABELS[mode] })),
)

const offersPlaylist = computed(() => playlist && permissions.can(Capability.PlaylistEdit))

/** A menu with nothing in it is not drawn, rather than drawn empty. */
const offersAnything = computed(() => entries.value.length > 0 || offersPlaylist.value || Boolean(inspect))

/** Matches the menu's own padding plus one row per entry. */
const menuHeight = computed(
  () => (entries.value.length + (offersPlaylist.value ? 1 : 0) + (inspect ? 1 : 0)) * 40 + 8,
)

/** Under whatever opened it, or above when the window has no room below. */
function place() {
  const box = trigger.value?.getBoundingClientRect()
  const anchor = from.value ?? (box && { top: box.bottom, left: box.right })
  if (!anchor) return
  const below = anchor.top + menuHeight.value + MARGIN < window.innerHeight
  at.value = {
    below,
    top: below ? anchor.top + 4 : Math.max(MARGIN, anchor.top - menuHeight.value - 4),
    left: Math.max(
      MARGIN,
      Math.min(anchor.left - MENU_WIDTH, window.innerWidth - MENU_WIDTH - MARGIN),
    ),
  }
}

function toggle() {
  from.value = null
  open.value = !open.value
  if (open.value) place()
}

/**
 * Opens the menu at a point, for a right-click on the row it belongs to.
 *
 * A desktop reader expects the row's own menu there, and the row has no way to
 * draw one; the button it already carries is the menu, so it is opened rather
 * than duplicated.
 */
function openAt(event: MouseEvent) {
  if (!offersAnything.value) return
  from.value = { top: event.clientY, left: event.clientX + MENU_WIDTH }
  open.value = true
  place()
}

defineExpose({ openAt })

function choose(mode: QueueMode) {
  open.value = false
  emit('select', mode)
}

function details() {
  trigger.value?.focus({ preventScroll: true })
  open.value = false
  if (inspect) void inspector.show(inspect)
}

function choosePlaylist() {
  trigger.value?.focus({ preventScroll: true })
  open.value = false
  emit('playlist')
}

// Anchored to a button that scrolls, so the menu closes rather than drifting
// away from the row it belongs to.
function onScroll(event: Event) {
  if (event.target === menu.value) return
  open.value = false
}

watch(open, (shown, _, onCleanup) => {
  if (!shown) return
  window.addEventListener('scroll', onScroll, true)
  window.addEventListener('resize', onScroll)
  onCleanup(() => {
    window.removeEventListener('scroll', onScroll, true)
    window.removeEventListener('resize', onScroll)
  })
})
</script>

<template>
  <!-- Padded to two ends at once. The right is the room a 44px target needs to
       fall on screen at all, and 8px is the least that does it; the left is what
       keeps the count beside it from reading as part of the button. Both are
       carried here so a row only has to place the menu. -->
  <div v-if="offersAnything" class="shrink-0 pr-2 pl-1">
    <button
      ref="trigger"
      class="tap-target rounded-control p-2 text-outline transition-colors hover:text-ink"
      :aria-label="label"
      :aria-expanded="open"
      aria-haspopup="menu"
      @click.stop="toggle"
    >
      <slot><IconMore class="size-4" /></slot>
    </button>

    <Teleport to="body">
      <div
        v-if="open"
        ref="menu"
        role="menu"
        :aria-label="label"
        class="pop-in fixed z-50 max-h-[calc(100dvh-1rem)] w-44 overflow-y-auto rounded-control border border-surface-2 bg-surface py-1 shadow-lg"
        :class="at.below ? 'origin-top-right' : 'origin-bottom-right'"
        :style="{ top: `${at.top}px`, left: `${at.left}px` }"
        @keydown="onKeydown"
      >
        <button
          v-for="entry in entries"
          :key="entry.mode"
          role="menuitem"
          class="block w-full px-3 py-2 text-left text-sm transition-colors hover:bg-surface-2/60"
          @click.stop="choose(entry.mode)"
        >
          {{ $t(entry.label) }}
        </button>
        <button
          v-if="inspect"
          role="menuitem"
          class="block w-full px-3 py-2 text-left text-sm hover:bg-surface-2/60"
          @click.stop="details"
        >
          {{ $t('artist' in inspect ? 'library.info.picture' : 'library.info.title') }}
        </button>
        <button
          v-if="offersPlaylist"
          role="menuitem"
          class="block w-full border-t border-surface-2 px-3 py-2 text-left text-sm transition-colors hover:bg-surface-2/60"
          @click.stop="choosePlaylist"
        >
          {{ $t('playlists.action.addTo') }}
        </button>
      </div>
    </Teleport>
  </div>
</template>
