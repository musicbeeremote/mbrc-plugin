<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'

import { dateTime, formatDuration } from '../api/display'
import { useArtistImagesStore } from '../stores/artistImages'
import { useInspectorStore } from '../stores/inspector'
import AlbumArt from './AlbumArt.vue'
import ArtistPicture from './ArtistPicture.vue'
import CoverPlaceholder from './CoverPlaceholder.vue'
import ImageAttribution from './ImageAttribution.vue'
import PanelSheet from './PanelSheet.vue'

const inspector = useInspectorStore()
const images = useArtistImagesStore()
const { t, locale } = useI18n()
const selected = computed(() => inspector.selection)
const picture = computed(() => selected.value?.kind === 'artist' ? images.imageFor(selected.value.artist) : undefined)
const track = computed(() => selected.value?.kind === 'track' ? selected.value.track : null)
const fields = computed(() => {
  const item = track.value
  if (!item) return []
  const rows: [string, string | number | null | undefined][] = [
    [t('library.sort.album_artist'), item.album_artist],
    [t('library.info.disc'), item.disc_no || null],
    [t('library.info.track'), item.track_no || null],
    [t('library.info.original'), item.original_year],
    [t('library.info.genre'), item.genre.join(' · ')],
    [t('library.info.composer'), item.composer.join(' · ')],
    [t('library.info.rating'), item.rating === null ? null : `${item.rating} / 5`],
    [t('library.info.added'), item.date_added && dateTime(item.date_added, locale.value)],
  ]
  return rows.filter(([, value]) => value !== undefined && value !== null && value !== '')
})
</script>

<template>
  <PanelSheet
    :open="selected !== null"
    :title="selected?.kind === 'artist' ? t('library.info.picture') : t('library.info.title')"
    @close="inspector.close"
  >
    <p v-if="selected?.kind === 'loading'" role="status">{{ t('common.state.loading') }}</p>
    <div v-else-if="selected?.kind === 'unavailable'" role="status" class="space-y-3 text-sm">
      <p>{{ t('library.info.unavailable') }}</p>
      <button class="rounded-control bg-accent px-4 py-2 text-on-accent" @click="inspector.show({ src: selected.src })">
        {{ t('common.retry') }}
      </button>
    </div>
    <div v-else-if="selected?.kind === 'artist'" class="space-y-3">
      <div class="relative mx-auto aspect-square max-w-72 overflow-hidden rounded-art bg-surface-2">
        <ArtistPicture :hash="picture?.image_hash" image-class="size-full object-contain">
          <CoverPlaceholder :name="selected.artist" large />
        </ArtistPicture>
      </div>
      <h3 class="text-xl font-semibold wrap-anywhere">{{ selected.artist }}</h3>
      <ImageAttribution v-if="picture" :image="picture" />
      <p v-else role="status">{{ t('library.info.removed') }}</p>
    </div>
    <article v-else-if="track" class="space-y-5 text-sm wrap-anywhere">
      <header class="flex items-center gap-4 rounded-art bg-surface-2/50 p-3">
        <div class="relative size-20 shrink-0 overflow-hidden rounded-control shadow-sm">
          <AlbumArt :item="track" />
        </div>
        <div class="min-w-0">
          <h3 class="text-lg leading-tight font-semibold">{{ track.title || t('library.untitled') }}</h3>
          <p class="mt-1 text-accent">{{ track.artist_display || t('common.unknown.artist') }}</p>
          <p class="text-xs text-ink-soft">{{ [track.album, track.year, formatDuration(track.duration_ms)].filter(Boolean).join(' · ') }}</p>
        </div>
      </header>
      <dl class="divide-y divide-surface-2">
        <div v-for="[label, value] in fields" :key="label" class="grid grid-cols-[36%_1fr] gap-3 py-2">
          <dt class="text-ink-soft">{{ label }}</dt>
          <dd class="font-medium">{{ value }}</dd>
        </div>
      </dl>
      <section v-if="track.artist_credits.length" class="space-y-3">
        <h4 class="font-semibold">{{ t('library.info.credits') }}</h4>
        <div v-for="(person, index) in track.artist_credits" :key="index" class="flex items-start gap-3">
          <div class="relative size-11 shrink-0 overflow-hidden rounded-full">
            <ArtistPicture :hash="person.image_hash" image-class="size-full object-cover">
              <CoverPlaceholder :name="person.name" />
            </ArtistPicture>
          </div>
          <div>
            <p class="font-medium">{{ person.name }}</p>
            <p class="text-xs text-ink-soft capitalize">{{ [person.role, person.detail].filter(Boolean).join(' · ') }}</p>
            <ImageAttribution v-if="person.image_hash" :image="person" />
          </div>
        </div>
      </section>
    </article>
  </PanelSheet>
</template>
