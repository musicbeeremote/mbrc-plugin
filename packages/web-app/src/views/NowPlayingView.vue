<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'

import IconBomb from '~icons/lucide/bomb'
import IconAutoDj from '~icons/lucide/audio-lines'
import IconBan from '~icons/lucide/ban'
import IconHeart from '~icons/lucide/heart'
import IconListPlus from '~icons/lucide/list-plus'
import AlbumArt from '../components/AlbumArt.vue'
import { sleeve } from '../composables/albumArt'
import IconPause from '~icons/lucide/pause'
import IconPlay from '~icons/lucide/play'
import IconRepeat from '~icons/lucide/repeat'
import IconRepeatOne from '~icons/lucide/repeat-1'
import IconShuffle from '~icons/lucide/shuffle'
import IconSkipBack from '~icons/lucide/skip-back'
import IconSkipForward from '~icons/lucide/skip-forward'
import IconVolume from '~icons/lucide/volume-2'
import IconVolumeOff from '~icons/lucide/volume-x'

import { formatDuration, nowPlayingCoverUrl } from '../api/display'
import { Capability } from '../api/permissions'
import { LastfmStatus, PlayState, RepeatMode, ShuffleMode } from '../api/types'
import ArtistLinks from '../components/ArtistLinks.vue'
import StarRating from '../components/StarRating.vue'
import TrackPanels from '../components/TrackPanels.vue'
import { useAnnouncer } from '../composables/useAnnouncer'
import { useCoverAccent } from '../composables/useCoverAccent'
import { usePlayerStore } from '../stores/player'
import { usePlaylistPicker } from '../stores/playlistPicker'
import { usePermissionsStore } from '../stores/permissions'

/** Set when it sits beside another view, whose heading is the page's `h1`. */
const { aside = false } = defineProps<{ aside?: boolean }>()

const { t } = useI18n()

function ratingText(stars: number | null) {
  if (stars === null) return t('player.rating.none')
  if (stars === 0) return t('player.rating.bomb')
  return t('player.rating.value', { stars })
}

/** The art at window size, which is the only place it is not boxed in. */
const expanded = ref(false)
const expandedArt = ref<HTMLElement | null>(null)
const artButton = ref<HTMLElement | null>(null)

// Focused on open so Escape reaches it, and handed back on close so the reader keeps their place.
watch(expanded, async (open) => {
  await nextTick()
  if (open) expandedArt.value?.focus()
  else artButton.value?.focus()
})

const player = usePlayerStore()
const permissions = usePermissionsStore()
const canRate = computed(() => Boolean(player.track?.src) && permissions.can(Capability.LibraryEdit))
const picker = usePlaylistPicker()

// The bar shows `seekValue`, which follows the position except while seeking.
const seeking = ref(false)
const seekValue = ref(0)

const coverState = ref<'pending' | 'ready' | 'missing'>('pending')
const requested = computed(() => nowPlayingCoverUrl(player.track?.cover_hash))
watch(requested, () => { coverState.value = 'pending' })
const cover = computed(() => coverState.value === 'missing' ? null : requested.value)
const fallback = computed(() => !cover.value && player.track ? sleeve(player.track) : null)

/**
 * Something is playing but has no length: a radio stream.
 *
 * Reported as a duration of zero, which a seek bar renders as a track that is
 * both empty and unseekable while the elapsed clock climbs beside it.
 */
const isLive = computed(() => player.track !== null && player.durationMs <= 0)

useCoverAccent(cover, computed(() => fallback.value?.theme ?? null))

// A track with no art closes the overlay rather than leaving it to come back on the next cover.
watch(cover, (url) => {
  if (!url) expanded.value = false
})

watch(
  () => player.positionMs,
  (value) => {
    if (!seeking.value) seekValue.value = value
  },
  { immediate: true },
)

const volumeValue = ref(0)
watch(
  () => player.shownVolume,
  (value) => {
    volumeValue.value = value
  },
  { immediate: true },
)

/** One arrow press on the seek bar, rather than the millisecond its range is counted in. */
const SEEK_STEP_MS = 1000

/**
 * Holds the bar still while a keyboard has it, so the value a screen reader
 * reads does not tick away under the reader; a pointer only holds it mid-drag.
 */
const keyboardSeek = ref(false)

function onSeekFocus(event: FocusEvent) {
  keyboardSeek.value = (event.target as HTMLElement).matches(':focus-visible')
  if (keyboardSeek.value) seeking.value = true
}

function onSeekBlur() {
  keyboardSeek.value = false
  seeking.value = false
}

function commitSeek() {
  seeking.value = keyboardSeek.value
  void player.seek(seekValue.value)
}

/** The label says which mode is on, since the icon alone cannot. */
const shuffleLabel = computed(() => {
  if (player.shuffle === null) return t('player.action.shuffleUnknown')
  if (player.shuffle === ShuffleMode.AutoDj) return t('player.action.autoDj')
  return player.shuffle === ShuffleMode.Shuffle
    ? t('player.action.shuffleOn')
    : t('player.action.shuffleOff')
})

const REPEAT_LABELS: Record<RepeatMode, string> = {
  [RepeatMode.None]: 'player.action.repeat',
  [RepeatMode.All]: 'player.action.repeatAll',
  [RepeatMode.One]: 'player.action.repeatOne',
}

/** Says which repeat is on, since pressed alone cannot tell all from one. */
const repeatLabel = computed(() => player.repeat === null ? t('player.action.repeatUnknown') : t(REPEAT_LABELS[player.repeat]))

const { announce } = useAnnouncer()

/** Which mode button was pressed last, so its new mode is read out: the label of a focused button is not re-read when it changes. */
let pressed: 'shuffle' | 'repeat' | null = null
watch([shuffleLabel, repeatLabel], ([shuffle, repeat]) => {
  if (pressed) announce(pressed === 'shuffle' ? shuffle : repeat)
  pressed = null
})

function cycleShuffle() {
  if (player.shuffle === null) return
  pressed = 'shuffle'
  void player.cycleShuffle()
}

function cycleRepeat() {
  if (player.repeat === null) return
  pressed = 'repeat'
  void player.cycleRepeat()
}

const volumeText = computed(() =>
  player.muted ? t('player.muted') : t('player.volumePercent', { value: volumeValue.value }),
)
</script>

<template>
  <div class="relative isolate flex h-full flex-col overflow-hidden">
    <component :is="aside ? 'h2' : 'h1'" class="sr-only">{{ $t('player.heading') }}</component>
    <!-- The art again, blown out and blurred: it tints the pane with the record
         being played rather than with a colour we chose in advance. -->
    <img
      v-if="cover"
      :src="cover"
      alt=""
      aria-hidden="true"
      class="absolute -z-10 h-full w-full scale-125 object-cover opacity-25 blur-3xl saturate-150"
    />

    <div
      v-else-if="fallback"
      aria-hidden="true"
      class="pointer-events-none absolute inset-0 -z-10 opacity-25"
      :style="{ background: `radial-gradient(ellipse at 50% 20%, ${fallback.accent}, transparent 72%)` }"
    />

    <!-- Centred safely: a column taller than the pane spills equally both ways,
         and the half above the scroll origin is somewhere `overflow-y` can
         never reach. `safe` falls back to the start exactly then, so the art
         keeps its top rather than being centred out of the window. -->
    <div
      class="flex h-full flex-col items-center justify-center-safe gap-4 overflow-y-auto p-4 sm:gap-7 sm:p-6"
    >
      <!-- The art takes what the rest of the pane does not want, rather than a
           fixed size the pane may not have: everything below it is a row of
           text or controls that cannot usefully be smaller, so the art is the
           only thing that can give, and on a short phone something has to.
           Capped at each width so it fills the pane it is in without swelling
           past it: the pane itself is what widens on a large screen. -->
      <div
        class="flex min-h-0 w-full max-w-xs flex-1 items-center justify-center sm:max-w-sm lg:max-w-lg"
      >
        <button
          ref="artButton"
          class="flex h-full max-h-80 [container-type:size] min-h-40 w-full items-center justify-center transition-transform sm:max-h-96 lg:max-h-128 enabled:hover:scale-[1.02]"
          :disabled="!cover"
          :aria-label="$t('player.art.expand')"
          @click="expanded = true"
        >
          <!-- Sized by the sleeve itself, clamped on both axes: an explicit
               height would win over the width cap and stretch a square record
               into a rectangle on whichever pane is the narrower. -->
          <img
            v-if="cover"
            :key="cover"
            fetchpriority="high"
            :src="cover"
            :class="{ 'size-[min(100cqw,100cqh)] bg-surface-2': coverState === 'pending' }"
            @load="coverState = 'ready'"
            @error="coverState = 'missing'"
            alt=""
            class="max-h-full max-w-full rounded-art object-contain shadow-2xl ring-1 ring-outline/20"
          />
          <div
            v-else
            class="relative flex size-[min(100cqw,100cqh)] max-h-full max-w-full items-center justify-center overflow-hidden rounded-art bg-surface-2 shadow-2xl ring-1 ring-outline/20"
          >
            <AlbumArt :item="player.track" generated-only />
          </div>
        </button>
      </div>

      <div class="w-full max-w-sm space-y-1 text-center lg:max-w-lg">
        <p class="truncate text-xl leading-tight font-semibold tracking-tight">
          {{ player.track?.title || $t('player.nothingPlaying') }}
        </p>
        <!-- A line holds its height when empty, so a stream or an albumless
             track does not resize the art above it. -->
        <p class="min-h-lh truncate text-sm font-medium text-ink-soft"><ArtistLinks :track="player.track" /></p>
        <p class="min-h-lh truncate text-xs text-ink-soft">{{ player.track?.album }}</p>
      </div>

      <!-- Rows used together sit closer than the groups do, so the pane reads as
           a few blocks rather than a stack of equal rows: position with
           transport, volume with the track's rating. -->
      <div class="flex w-full max-w-sm flex-col items-center gap-2 lg:max-w-lg">
        <!-- A stream has no length, so there is no position to show or seek to.
             A bar pinned at zero under a rising clock is worse than no bar. Both
             share one cell, the idle one hidden, so the pane keeps its height. -->
        <div class="grid w-full">
          <div
            class="flex w-full items-center justify-center gap-2 [grid-area:1/1]"
            :class="{ invisible: !isLive }"
          >
            <span class="size-1.5 rounded-full bg-accent"></span>
            <span class="text-2xs font-medium tracking-wide text-accent uppercase">
              {{ $t('player.live') }}
            </span>
            <span class="text-2xs tabular-nums text-outline">{{ formatDuration(seekValue) }}</span>
          </div>

          <div class="w-full [grid-area:1/1]" :class="{ invisible: isLive }">
            <input
              type="range"
              class="w-full disabled:opacity-40"
              :aria-label="$t('player.position')"
              :aria-valuetext="`${formatDuration(seekValue)} / ${formatDuration(player.durationMs)}`"
              min="0"
              :max="player.durationMs || 1"
              :step="SEEK_STEP_MS"
              :style="{ '--progress': (seekValue / (player.durationMs || 1)) * 100 + '%' }"
              v-model.number="seekValue"
              :disabled="!player.durationMs || !permissions.can(Capability.Playback)"
              @pointerdown="seeking = true"
              @focus="onSeekFocus"
              @blur="onSeekBlur"
              @change="commitSeek"
            />
            <div class="flex justify-between text-2xs tabular-nums text-outline">
              <span>{{ formatDuration(seekValue) }}</span>
              <span>{{ formatDuration(player.durationMs) }}</span>
            </div>
          </div>
        </div>

        <div class="flex w-full max-w-80 items-center justify-evenly">
          <button
            v-if="permissions.can(Capability.Modes)"
            class="tap-target p-2 transition-colors"
            :class="
              player.shuffle !== null && player.shuffle !== ShuffleMode.Off
                ? 'text-accent'
                : 'text-outline hover:text-ink'
  "
            :disabled="player.shuffle === null"
            :aria-label="shuffleLabel"
            :title="shuffleLabel"
            @click="cycleShuffle"
          >
            <IconAutoDj v-if="player.shuffle === ShuffleMode.AutoDj" class="size-5" />
            <IconShuffle v-else class="size-5" />
          </button>
          <button
            v-if="permissions.can(Capability.Playback)"
            class="p-2 transition-transform active:scale-90"
            :aria-label="$t('player.action.previous')"
            @click="player.previous()"
          >
            <IconSkipBack class="size-7 fill-current" />
          </button>
          <button
            v-if="permissions.can(Capability.Playback)"
            class="rounded-full bg-accent p-4 text-on-accent shadow-lg transition-transform active:scale-95"
            :aria-label="$t(player.playState === PlayState.Playing ? 'player.action.pause' : 'player.action.play')"
            @click="player.playPause()"
          >
            <IconPause v-if="player.playState === PlayState.Playing" class="size-7 fill-current" />
            <IconPlay v-else class="size-7 fill-current" />
          </button>
          <button
            v-if="permissions.can(Capability.Playback)"
            class="p-2 transition-transform active:scale-90"
            :aria-label="$t('player.action.next')"
            @click="player.next()"
          >
            <IconSkipForward class="size-7 fill-current" />
          </button>
          <button
            v-if="permissions.can(Capability.Modes)"
            class="tap-target p-2 transition-colors"
            :class="
              player.repeat !== null && player.repeat !== RepeatMode.None
                ? 'text-accent'
                : 'text-outline hover:text-ink'
  "
            :disabled="player.repeat === null"
            :aria-label="repeatLabel"
            :title="repeatLabel"
            @click="cycleRepeat"
          >
            <IconRepeatOne v-if="player.repeat === RepeatMode.One" class="size-5" />
            <IconRepeat v-else class="size-5" />
          </button>
        </div>
      </div>

      <div class="flex w-full max-w-sm flex-col items-center gap-1 lg:max-w-lg">
        <div class="flex w-full items-center gap-3">
          <button
            class="tap-target text-outline transition-colors hover:text-ink disabled:opacity-40"
            :aria-label="$t('player.action.mute')"
            :aria-pressed="player.muted"
            :disabled="!permissions.can(Capability.Volume)"
            @click="player.setMuted(!player.muted)"
          >
            <IconVolumeOff v-if="player.muted" class="size-5" />
            <IconVolume v-else class="size-5" />
          </button>
          <input
            type="range"
            class="flex-1 disabled:opacity-40"
            :aria-label="$t('player.volume')"
            :aria-valuetext="volumeText"
            min="0"
            max="100"
            :style="{ '--progress': volumeValue + '%' }"
            v-model.number="volumeValue"
            :disabled="!permissions.can(Capability.Volume)"
            @change="player.setVolume(volumeValue)"
          />
          <span class="w-9 text-right text-2xs tabular-nums text-outline">
            {{ $t('player.volumePercent', { value: player.shownVolume }) }}
          </span>
        </div>

        <div class="flex max-w-full flex-col items-center gap-1">
          <div class="flex items-center gap-1">
            <button
              type="button"
              class="p-3 transition-colors disabled:opacity-40"
              :class="player.rating === 0 ? 'text-accent' : 'text-outline'"
              :aria-label="$t('player.rating.bomb')"
              :title="$t('player.rating.bomb')"
              :aria-pressed="player.rating === 0"
              :disabled="!canRate"
              @click="player.setRating(player.rating === 0 ? null : 0)"
            >
              <IconBomb class="size-5" :class="{ 'fill-current': player.rating === 0 }" />
            </button>
            <StarRating
              :rating="player.rating"
              :label="$t('player.rating.label')"
              :value-text="ratingText"
              :readonly="!canRate"
              @set="player.setRating"
            />
          </div>
          <div class="flex items-center gap-1">
            <button
              class="p-3 transition-colors disabled:opacity-40"
              :class="
                player.lastfm === LastfmStatus.Love
                  ? 'text-rose-500'
                  : 'text-outline hover:text-rose-500'
              "
              :aria-pressed="player.lastfm === LastfmStatus.Love"
              :aria-label="$t('player.action.love')"
              :disabled="!canRate || player.lastfm === null"
              @click="player.setLastfm(LastfmStatus.Love)"
            >
              <IconHeart
                class="size-5"
                :class="{ 'fill-current': player.lastfm === LastfmStatus.Love }"
              />
            </button>
            <button
              class="p-3 transition-colors disabled:opacity-40"
              :class="player.lastfm === LastfmStatus.Ban ? 'text-ink' : 'text-outline hover:text-ink'"
              :aria-pressed="player.lastfm === LastfmStatus.Ban"
              :aria-label="$t('player.action.ban')"
              :disabled="!canRate || player.lastfm === null"
              @click="player.setLastfm(LastfmStatus.Ban)"
            >
              <IconBan class="size-5" />
            </button>

            <button
              v-if="player.track?.src && permissions.can(Capability.PlaylistEdit)"
              class="p-3 text-outline transition-colors hover:text-ink"
              :aria-label="$t('playlists.action.addTo')"
              :title="$t('playlists.action.addTo')"
              @click="picker.show({ srcs: [player.track.src] })"
            >
              <IconListPlus class="size-5" />
            </button>
          </div>
        </div>
      </div>

      <TrackPanels />
    </div>

    <!-- Nothing but the record: no controls to dodge, and a click anywhere
         closes it, so it needs no chrome of its own. -->
    <div
      v-if="expanded && cover"
      ref="expandedArt"
      tabindex="-1"
      role="dialog"
      aria-modal="true"
      :aria-label="$t('player.art.expanded')"
      class="fade-in fixed inset-0 z-30 flex items-center justify-center bg-surface/95 p-6 backdrop-blur-xl"
      @click="expanded = false"
      @keydown.esc="expanded = false"
    >
      <img
        :src="cover"
        alt=""
        class="pop-in max-h-full max-w-full rounded-art object-contain shadow-2xl"
      />
    </div>
  </div>
</template>
