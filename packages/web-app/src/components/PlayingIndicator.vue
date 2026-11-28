<script setup lang="ts">
import { usePreferredReducedMotion } from '@vueuse/core'
import { computed } from 'vue'

import { PlayState } from '../api/types'
import { usePlayerStore } from '../stores/player'

/**
 * The mark on the row that is playing.
 *
 * Bars that move, because the thing it marks is moving: a static glyph says
 * "this one" where the point is "this one, now". They hold still while paused,
 * which is the same information without the lie.
 *
 * Still, the bars stand at uneven heights, paused or under reduced motion, so
 * the mark keeps the shape of a meter rather than shrinking to three dots. The
 * shape is what tells the row apart: its colour alone is not enough.
 */
const player = usePlayerStore()

const BARS = [0, 1, 2]

/** The heights the bars hold while still, uneven so they read as a meter. */
const STILL = ['h-2', 'h-4', 'h-3']

/** Each bar is offset so they never rise together, which reads as a meter. */
const DELAYS_MS = [0, 220, 440]

const motion = usePreferredReducedMotion()

const animating = computed(
  () => player.playState === PlayState.Playing && motion.value !== 'reduce',
)
</script>

<template>
  <span class="flex size-5 shrink-0 items-end justify-center gap-[3px]" role="img" :aria-label="$t('queue.playing')">
    <span
      v-for="bar in BARS"
      :key="bar"
      class="w-[3px] rounded-full bg-current"
      :class="animating ? 'animate-[equalize_900ms_ease-in-out_infinite]' : STILL[bar]"
      :style="animating ? { animationDelay: `${DELAYS_MS[bar]}ms` } : undefined"
    />
  </span>
</template>
