<script setup lang="ts">
import type { Component } from 'vue'

/**
 * What a pane shows when it has nothing to show.
 *
 * A bare line of text in a list reads as something that failed to load. An icon
 * with it says the pane worked and the answer was nothing, which is a different
 * thing and the one that is usually true.
 */
defineProps<{
  icon: Component
  title: string
  /** The line under it, for saying why it is empty when that is not obvious. */
  hint?: string
}>()
</script>

<template>
  <div class="empty-state flex min-h-0 flex-1 flex-col items-center overflow-y-auto px-6 py-6 text-center">
    <div class="my-auto flex max-w-xs flex-col items-center">
      <div class="mb-4 grid size-14 place-items-center rounded-full bg-accent-soft text-accent">
        <component :is="icon" class="size-7" aria-hidden="true" />
      </div>
      <p class="text-base leading-snug font-semibold tracking-tight text-balance wrap-anywhere">{{ title }}</p>
      <p v-if="hint" class="mt-1.5 text-sm text-pretty text-ink-soft">{{ hint }}</p>
      <slot />
    </div>
  </div>
</template>
