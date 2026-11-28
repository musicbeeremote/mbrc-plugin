<script setup lang="ts">
import { computed, ref, watch } from 'vue'

import IconStar from '~icons/lucide/star'

import { RATING_MAX, ratingForKey } from '../composables/ratingKeys'

/**
 * The track rating, in half stars.
 *
 * MusicBee stores half values and the server accepts them, so a control that
 * could only set whole ones was quietly rounding the user's library.
 *
 * The whole row is one target rather than ten: half a star is a few pixels
 * wide, and a control you have to aim at is one you set wrong. Pointing
 * anywhere along the row previews the value under the finger and releasing
 * commits it, so precision comes from seeing the answer before you let go.
 * Choosing the value already set clears the rating, which is the only way back
 * to unrated by pointer.
 *
 * For the keyboard and a screen reader the row is one slider, stepped in half
 * stars by the arrows and cleared by Delete (see `ratingForKey`).
 */
/** `readonly` shows the rating to a Party Mode role that may not change it. */
const props = defineProps<{
  rating: number | null
  label: string
  /** What the value is read out as, such as "3.5 of 5 stars". `0` is unrated. */
  valueText: (stars: number) => string
  readonly?: boolean
}>()
const emit = defineEmits<{ set: [rating: number | null] }>()

const STARS = Array.from({ length: RATING_MAX }, (_, index) => index + 1)

const row = ref<HTMLElement | null>(null)
/** The value under the pointer, which is what the stars show while pointing. */
const preview = ref<number | null>(null)

/**
 * The value a key last set, until the server's answer replaces it.
 *
 * Without it, two presses before the first one is echoed would both step from
 * the same stale value.
 */
const typed = ref<number | null | undefined>(undefined)
watch(
  () => props.rating,
  () => (typed.value = undefined),
)

const current = computed(() => (typed.value === undefined ? props.rating : typed.value) ?? 0)
const shown = computed(() => preview.value ?? current.value)

/** How much of one star is filled, as a percentage of its width. */
function fill(star: number): number {
  return Math.min(Math.max(shown.value - (star - 1), 0), 1) * 100
}

/** The half-star value at a point along the row. */
function valueAt(clientX: number): number {
  const box = row.value?.getBoundingClientRect()
  if (!box || box.width === 0) return 0
  const share = (clientX - box.left) / box.width
  const halves = Math.ceil(Math.min(Math.max(share, 0), 1) * 10)
  return Math.max(halves, 1) / 2
}

function choose(value: number) {
  emit('set', current.value === value ? null : value)
}

function onMove(event: PointerEvent) {
  if (props.readonly) return
  preview.value = valueAt(event.clientX)
}

function onDown(event: PointerEvent) {
  if (props.readonly) return
  onMove(event)
  try {
    ;(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId)
  } catch {
    // The pointer is gone; the row still sees moves while it is over it.
  }
}

function onKeydown(event: KeyboardEvent) {
  if (props.readonly || event.altKey || event.ctrlKey || event.metaKey) return
  const next = ratingForKey(current.value, event.key)
  if (next === undefined) return
  event.preventDefault()
  if ((next ?? 0) === current.value) return
  typed.value = next
  emit('set', next)
}

function onUp(event: PointerEvent) {
  if (props.readonly) return
  const value = valueAt(event.clientX)
  preview.value = null
  choose(value)
}
</script>

<template>
  <div
    ref="row"
    role="slider"
    tabindex="0"
    class="flex touch-none items-center rounded-control select-none"
    :class="{ 'opacity-40': readonly }"
    :aria-label="label"
    aria-valuemin="0"
    :aria-valuemax="RATING_MAX"
    :aria-valuenow="current"
    :aria-valuetext="valueText(current)"
    :aria-readonly="readonly || undefined"
    @keydown="onKeydown"
    @pointerdown="onDown"
    @pointermove="onMove"
    @pointerup="onUp"
    @pointercancel="preview = null"
    @pointerleave="preview = null"
  >
    <div v-for="star in STARS" :key="star" class="relative h-11 w-8">
      <!-- The outline, and over it the same star in the same place, clipped to
           the filled share. Clipping rather than sizing keeps the two exactly
           aligned however wide the container is. -->
      <IconStar class="absolute inset-0 m-auto size-5 text-outline" />
      <IconStar
        class="absolute inset-0 m-auto size-5 fill-current text-accent transition-[clip-path] duration-100"
        :style="{ clipPath: `inset(0 ${100 - fill(star)}% 0 0)` }"
      />
    </div>
  </div>
</template>
