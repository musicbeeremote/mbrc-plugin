<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue'
import IconMusic from '~icons/lucide/music'

import { coverUrl } from '../api/display'
import { sleeve } from '../composables/albumArt'
import type { CoverItem } from '../composables/albumArt'

const props = defineProps<{ item: CoverItem | null; generatedOnly?: boolean }>()
const source = computed(() => props.generatedOnly ? null : coverUrl(props.item?.cover_hash))
const failed = shallowRef(false)
watch(source, () => { failed.value = false })
const art = computed(() => props.item && sleeve(props.item))
</script>

<template>
  <img
    v-if="source && !failed"
    :key="source"
    :src="source"
    alt=""
    loading="lazy"
    class="size-full object-cover"
    @error="failed = true"
  />
  <svg
    v-else-if="art"
    class="size-full"
    viewBox="0 0 100 100"
    preserveAspectRatio="xMidYMid slice"
    aria-hidden="true"
  >
    <rect width="100" height="100" :fill="art.paper" />
    <g v-if="art.pattern === 0">
      <circle cx="70" cy="33" r="20" :fill="art.light" />
      <path d="M-5 91 45 14 95 91Z" :fill="art.ink" />
      <path d="M12 100 74 42 122 100Z" :fill="art.accent" />
      <path d="M0 72 Q32 61 64 82 T128 78 V100 H0Z" :fill="art.paper" />
      <path v-for="i in 5" :key="i" :d="`M0 ${72+i*4} Q32 ${61+i*4} 64 ${82+i*4} T128 78`" :stroke="art.light" fill="none" />
    </g>
    <g v-else-if="art.pattern === 1">
      <rect x="50" width="50" height="100" :fill="art.accent" />
      <path d="M0 0A50 50 0 0 1 50 50H0M50 50A50 50 0 0 1 100 100H50" :fill="art.light" />
      <path d="M50 50A50 50 0 0 1 100 0V50M0 100A50 50 0 0 1 50 50V100" :fill="art.ink" />
      <circle cx="50" cy="50" r="19" :fill="art.paper" />
      <circle cx="50" cy="50" r="5" :fill="art.light" />
    </g>
    <g v-else-if="art.pattern === 2">
      <circle cx="25" cy="24" r="13" :fill="art.accent" />
      <g transform="rotate(-32 50 50)">
        <rect v-for="i in 8" :key="i" :x="i*12-9" :y="56-i*5" width="9" height="100" rx="4.5" :fill="i % 2 ? art.light : art.ink" />
      </g>
    </g>
    <g v-else-if="art.pattern === 3">
      <path d="M0 0H100V100H0Z" :fill="art.ink" />
      <circle cx="66" cy="60" r="46" :fill="art.paper" />
      <circle v-for="i in 9" :key="i" cx="66" cy="60" :r="19+i*2.7" fill="none" :stroke="art.ink" stroke-width=".55" />
      <circle cx="66" cy="60" r="17" :fill="art.accent" />
      <circle cx="66" cy="60" r="3" :fill="art.paper" />
      <path d="M0 0H28L0 75Z" :fill="art.light" />
    </g>
    <g v-else-if="art.pattern === 4">
      <circle cx="62" cy="38" r="24" :fill="art.light" />
      <path d="M0 44 Q24 22 52 47 T110 39V100H0Z" :fill="art.ink" />
      <path d="M0 56 Q22 77 55 54 T110 59V100H0Z" :fill="art.accent" />
      <path d="M0 74 Q25 52 58 73 T112 63V100H0Z" :fill="art.paper" />
      <path v-for="i in 6" :key="i" :d="`M0 ${74+i*4} Q25 ${52+i*4} 58 ${73+i*4} T112 ${63+i*4}`" :stroke="art.ink" fill="none" />
    </g>
    <g v-else>
      <path v-for="i in 7" :key="i" :d="`M${i*6} 100V50a${50-i*6} ${50-i*6} 0 0 1 ${100-i*12} 0V100`" fill="none" :stroke="i < 4 ? art.accent : art.light" stroke-width="4" />
      <circle cx="50" cy="73" r="15" :fill="art.ink" />
    </g>
  </svg>
  <IconMusic v-else class="absolute inset-0 m-auto size-1/3 text-outline opacity-50" aria-hidden="true" />
</template>
