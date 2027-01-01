<script setup lang="ts">
import { useEventListener, useResizeObserver } from '@vueuse/core'
import { computed, ref, useTemplateRef, watch } from 'vue'

import type { AlbumEntry } from '../api/browse'
import { albumWindow } from '../composables/albumWindow'

const props = defineProps<{ albums: AlbumEntry[] }>()
const grid = useTemplateRef('grid')
const viewport = computed(() => grid.value?.parentElement)
const columns = ref(2)
const stride = ref(220)
const top = ref(0)
const height = ref(800)
const range = computed(() =>
  albumWindow(props.albums.length, {
    columns: columns.value,
    stride: stride.value,
    top: top.value,
    height: height.value,
  }),
)
const entries = computed(() => props.albums.slice(range.value.first, range.value.last))

function measure() {
  const el = grid.value
  const parent = viewport.value
  const tile = el?.firstElementChild
  if (!el || !parent || !tile || !parent.clientHeight) return
  const style = getComputedStyle(el)
  const step = tile.getBoundingClientRect().height + Number(style.rowGap.replace('px', ''))
  if (!(step > 0)) return
  columns.value = style.gridTemplateColumns.split(' ').length
  stride.value = step
  height.value = parent.clientHeight
  top.value = parent.scrollTop
}

useResizeObserver(viewport, measure)
useResizeObserver(grid, measure)
useEventListener(viewport, 'scroll', () => {
  top.value = viewport.value?.scrollTop ?? 0
})
watch(() => props.albums[0], measure, { flush: 'post' })
</script>

<template>
  <ul
    ref="grid"
    class="album-grid grid gap-x-4 gap-y-6 p-4"
    :style="{ paddingTop: `calc(1rem + ${range.before}px)`, paddingBottom: `calc(1rem + ${range.after}px)` }"
  >
    <li
      v-for="(entry, index) in entries"
      :key="JSON.stringify([entry.artist, entry.album])"
      :aria-posinset="range.first + index + 1"
      :aria-setsize="albums.length"
    >
      <slot :entry="entry" />
    </li>
  </ul>
</template>
