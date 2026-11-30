<script setup lang="ts">
/**
 * The app's settings, behind one button; on the phone bar, More.
 *
 * On the bar it also lists the places the bar has no room for, and the theme,
 * which the rail shows as a button of its own. Drawn on the body and placed
 * against the button, as `QueueMenu` is, so the bar or rail it sits in never
 * clips it. A menu of items rather than a group of switches, so it takes the
 * keys every other menu here does.
 */
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import type { Component } from 'vue'
import { RouterLink } from 'vue-router'

import IconMore from '~icons/lucide/ellipsis'
import IconSettings from '~icons/lucide/settings'
import IconThemeAuto from '~icons/lucide/monitor'
import IconThemeDark from '~icons/lucide/moon'
import IconThemeLight from '~icons/lucide/sun'

import { useMenu } from '../composables/useMenu'
import { usePreferences } from '../composables/usePreferences'
import { Theme, useTheme } from '../composables/useTheme'

interface Place {
  id: string
  to: string
  label: string
  icon: Component
}

const {
  variant,
  places = [],
  current = '',
} = defineProps<{ variant: 'rail' | 'bar'; places?: Place[]; current?: string }>()

const preferences = usePreferences()
const { theme, cycle } = useTheme()

const THEME_ICON = {
  [Theme.Auto]: IconThemeAuto,
  [Theme.Light]: IconThemeLight,
  [Theme.Dark]: IconThemeDark,
}

const onBar = computed(() => variant === 'bar')
/** The bar's More lights up while one of the places it holds is open. */
const holdsCurrent = computed(() => places.some((entry) => entry.id === current))

const open = ref(false)
const trigger = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
const at = ref<{ left: number; bottom: number }>({ left: 0, bottom: 0 })
const { onKeydown } = useMenu({ open, trigger, menu: panel })

/** Matches `w-64`, and the gap the panel keeps from the window's edges. */
const PANEL_WIDTH = 256
const MARGIN = 8

/** Above the button: both places it sits are at the foot of the window. */
function place() {
  const box = trigger.value?.getBoundingClientRect()
  if (!box) return
  at.value = {
    left: Math.max(MARGIN, Math.min(box.left, window.innerWidth - PANEL_WIDTH - MARGIN)),
    bottom: window.innerHeight - box.top + 4,
  }
}

function toggle() {
  open.value = !open.value
  if (open.value) place()
}

function onDocumentPointerDown(event: PointerEvent) {
  if (!open.value) return
  const target = event.target as Node
  if (trigger.value?.contains(target) || panel.value?.contains(target)) return
  open.value = false
}

function onResize() {
  open.value = false
}

onMounted(() => {
  document.addEventListener('pointerdown', onDocumentPointerDown, true)
  window.addEventListener('resize', onResize)
})
onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onDocumentPointerDown, true)
  window.removeEventListener('resize', onResize)
})
</script>

<template>
  <button
    ref="trigger"
    class="transition-colors hover:text-ink"
    :class="[
      variant === 'rail'
        ? 'flex items-center gap-3 rounded-control px-3 py-2 text-left text-sm'
        : 'flex min-w-0 flex-1 flex-col items-center gap-1 py-2 text-2xs',
      holdsCurrent ? 'text-accent' : 'text-outline',
    ]"
    :aria-label="$t(onBar ? 'common.nav.more' : 'common.settings.label')"
    :aria-expanded="open"
    aria-haspopup="menu"
    @click.stop="toggle"
  >
    <component :is="onBar ? IconMore : IconSettings" class="size-5 shrink-0" />
    <span class="max-w-full truncate" :class="{ '@max-[22rem]:sr-only': onBar }">{{
      $t(onBar ? 'common.nav.more' : 'common.settings.label')
    }}</span>
  </button>

  <Teleport to="body">
    <div
      v-if="open"
      ref="panel"
      role="menu"
      :aria-label="$t('common.settings.label')"
      class="fixed z-50 w-64 overflow-hidden rounded-control border border-surface-2 bg-surface/85 p-1 backdrop-blur-md shadow-lg"
      :style="{ left: `${at.left}px`, bottom: `${at.bottom}px` }"
      @keydown="onKeydown"
    >
      <RouterLink
        v-for="entry in places"
        :key="entry.id"
        :to="entry.to"
        role="menuitem"
        class="flex min-h-11 w-full items-center gap-3 rounded-control px-3 py-2 text-left text-sm transition-colors hover:bg-surface-2/60"
        :class="{ 'text-accent': entry.id === current }"
        :aria-current="entry.id === current ? 'page' : undefined"
        @click="open = false"
      >
        <component :is="entry.icon" class="size-5 shrink-0" />
        <span class="min-w-0 flex-1">{{ $t(entry.label) }}</span>
      </RouterLink>
      <hr v-if="places.length > 0" class="my-1 border-surface-2" />
      <button
        v-if="onBar"
        role="menuitem"
        class="flex min-h-11 w-full items-center gap-3 rounded-control px-3 py-2 text-left text-sm transition-colors hover:bg-surface-2/60"
        :aria-label="$t(`common.theme.action.${theme}`)"
        @click="cycle"
      >
        <component :is="THEME_ICON[theme]" class="size-5 shrink-0" />
        <span class="min-w-0 flex-1">{{ $t('common.settings.theme') }}</span>
        <span class="text-outline">{{ $t(`common.theme.label.${theme}`) }}</span>
      </button>
      <button
        role="menuitemcheckbox"
        :aria-checked="preferences.showMedia"
        class="flex min-h-11 w-full items-center gap-3 rounded-control px-3 py-2 text-left text-sm transition-colors hover:bg-surface-2/60"
        @click="preferences.setShowMedia(!preferences.showMedia)"
      >
        <span class="min-w-0 flex-1">{{ $t('common.settings.showMedia') }}</span>
        <span
          class="relative h-5 w-9 shrink-0 rounded-full transition-colors"
          :class="preferences.showMedia ? 'bg-accent' : 'bg-surface-2'"
        >
          <span
            class="absolute top-0.5 left-0.5 size-4 rounded-full bg-surface shadow transition-transform"
            :class="{ 'translate-x-4': preferences.showMedia }"
          />
        </span>
      </button>
    </div>
  </Teleport>
</template>
