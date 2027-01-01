<script setup lang="ts">
import { computed } from 'vue'
import IconExternal from '~icons/lucide/external-link'

import { commonsPage } from '../api/credits'
import type { ArtistImage } from '../api/credits'

const props = defineProps<{ image: ArtistImage }>()
const page = computed(() => commonsPage(props.image.image_credit?.page_url))
const credit = computed(() => {
  const { image_credit: info, image_source: source } = props.image
  return [info?.author, info?.license, source === 'wikidata' ? 'Wikimedia Commons' : source]
    .filter(Boolean).join(' · ')
})
</script>

<template>
  <div class="text-xs leading-relaxed wrap-anywhere text-ink-soft">
    <span v-if="credit">{{ credit }}</span>
    <a
      v-if="page"
      :href="page"
      target="_blank"
      rel="noopener noreferrer"
      class="mt-1 flex items-center gap-1 font-medium text-accent hover:underline"
    >
      {{ $t('library.info.source') }} <IconExternal class="size-3" />
    </a>
  </div>
</template>
