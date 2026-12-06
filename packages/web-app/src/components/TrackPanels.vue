<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { usePreferredReducedMotion } from '@vueuse/core'
import { useI18n } from 'vue-i18n'

import IconCheck from '~icons/lucide/check'
import IconDetails from '~icons/lucide/info'
import IconLyrics from '~icons/lucide/mic-vocal'
import IconOutput from '~icons/lucide/speaker'
import IconPlayback from '~icons/lucide/sliders-horizontal'
import IconScrobble from '~icons/lucide/radio-tower'
import IconSleep from '~icons/lucide/moon'
import IconStopAfter from '~icons/lucide/circle-stop'
import IconTags from '~icons/lucide/tags'

import { activeLyricLine } from '../composables/lyrics'
import { useMenu } from '../composables/useMenu'
import { useOutputStore } from '../stores/output'
import { usePlayerStore } from '../stores/player'
import { usePermissionsStore } from '../stores/permissions'
import { useSleepTimerStore } from '../stores/sleepTimer'
import { useTagsStore } from '../stores/tags'

import EmptyState from './EmptyState.vue'
import PanelSheet from './PanelSheet.vue'
import SleepTimerPanel from './SleepTimerPanel.vue'
import TagEditor from './TagEditor.vue'
import { Capability } from '../api/permissions'
import { dateTime, fileSize, formatDuration } from '../api/display'

/**
 * The things about playback worth more than a row of their own.
 *
 * Lyrics and the tag list are content and open a sheet, which is the only way
 * either gets the room it needs: a rail is narrow, and words in a letterbox are
 * the worst version of that feature. Output and playback modes are controls,
 * not content, so they stay popovers anchored to their own buttons.
 *
 * A mode belongs here rather than in the transport row for two reasons: the row
 * seats two controls either side of the play button and a sixth would push it
 * off centre, and no icon says "stop after this track" on its own. Every player
 * that ships this one either writes it out or hides it in a menu. Scrobbling sits
 * beside it: a player setting, not something said about the track.
 *
 * The sleep timer is a mode too, but setting one takes more room than a menu
 * row, so its row says what is set and opens a sheet.
 *
 * Details and outputs fetch only while open: they are per-track, and would
 * otherwise be round trips on every track change for panels nobody has looked
 * at. Lyrics are the exception, fetched with the track, because whether a track
 * has any is on the button before the panel is ever opened.
 */
const { t, locale } = useI18n()
const player = usePlayerStore()
const output = useOutputStore()
const permissions = usePermissionsStore()
const tags = useTagsStore()
const sleep = useSleepTimerStore()

const motion = usePreferredReducedMotion()

/** Icon over label in a narrow pane, side by side once there is room for all five. */
const CHIP =
  'flex flex-col items-center gap-1 rounded-control px-2 py-1.5 text-2xs transition-colors @lg:flex-row @lg:gap-1.5 @lg:px-3'

/** One row of the Playback and Output menus. */
const MENU_ROW =
  'flex w-full items-center gap-2 px-3 py-2 text-left text-sm transition-colors hover:bg-surface-2/60'

const showLyrics = ref(false)
const showDetails = ref(false)
const showOutput = ref(false)
const showPlayback = ref(false)
const showSleep = ref(false)

const lyricsBox = ref<HTMLElement | null>(null)

const outputTrigger = ref<HTMLElement | null>(null)
const outputMenu = ref<HTMLElement | null>(null)
const playbackTrigger = ref<HTMLElement | null>(null)
const playbackMenu = ref<HTMLElement | null>(null)
const outputKeys = useMenu({ open: showOutput, trigger: outputTrigger, menu: outputMenu })
const playbackKeys = useMenu({ open: showPlayback, trigger: playbackTrigger, menu: playbackMenu })

/** Whether the track has any, which the button shows without being opened. */
const hasLyrics = computed(() => player.lyrics.lines.length > 0)

function openLyrics() {
  showLyrics.value = true
}

function openDetails() {
  showDetails.value = true
  void player.refreshDetails()
}

function toggleOutput() {
  showOutput.value = !showOutput.value
  if (showOutput.value) void output.refreshOutputs()
}

function togglePlayback() {
  showPlayback.value = !showPlayback.value
}

function openSleep() {
  playbackTrigger.value?.focus({ preventScroll: true })
  showPlayback.value = false
  showSleep.value = true
}

/** Whether the menu holds anything this browser may use or should see. */
const showPlaybackMenu = computed(() => permissions.can(Capability.Modes) || sleep.relevant)

/** The synced line the playhead is in, so the words follow the music. */
const activeLine = computed(() => activeLyricLine(player.lyrics, player.positionMs))

// Synced lyrics that do not scroll are lyrics you have to chase by hand.
watch(activeLine, async (index) => {
  if (!showLyrics.value || index < 0) return
  await nextTick()
  const behavior = motion.value === 'reduce' ? 'auto' : 'smooth'
  lyricsBox.value?.children[index]?.scrollIntoView({ block: 'center', behavior })
})

/** A number in the reader's locale, so 44100 reads as their own digits and separators. */
function count(value: number): string {
  return new Intl.NumberFormat(locale.value).format(value)
}

/** The tag rows worth showing: the ones this track actually has. */
const detailRows = computed(() => {
  const { details } = player
  if (!details) return []
  return (
    [
      ['format', details.format],
      ['bitrate', details.bitrate === null ? '' : t('player.detail.bitrateValue', { value: count(details.bitrate) })],
      ['sampleRate', details.sample_rate === null ? '' : t('player.detail.sampleRateValue', { value: count(details.sample_rate) })],
      ['channels', details.channels === null ? '' : String(details.channels)],
      ['size', details.size === null ? '' : fileSize(details.size, locale.value)],
      ['kind', details.kind],
      ['publisher', details.publisher],
      ['composer', player.track?.composer.join(', ') ?? ''],
      ['grouping', details.grouping],
      ['comment', details.comment],
      ['encoder', details.encoder],
      ['playCount', details.play_count === null ? '' : String(details.play_count)],
      ['skipCount', details.skip_count === null ? '' : String(details.skip_count)],
      ['lastPlayed', details.last_played === null ? '' : dateTime(details.last_played, locale.value)],
      ['dateModified', details.date_modified === null ? '' : dateTime(details.date_modified, locale.value)],
    ] as const
  )
    .filter(([, value]) => value !== '' && value !== undefined)
    .map(([key, value]) => ({ label: t(`player.detail.${key}`), value }))
})

/** The track a sheet is about, for its title. */
const trackTitle = computed(() => player.track?.title ?? t('player.nothingPlaying'))

/** Stop-after or a sleep timer is set, which the Playback chip shows while closed. */
const playbackSet = computed(() => player.stopAfterCurrent || sleep.action !== null)
</script>

<template>
  <!-- Icon over label until the pane fits all five side by side. They wrap only
       when even that does not fit, as at a large text size. -->
  <div class="@container w-full">
    <div class="flex flex-wrap justify-center gap-1">
      <!-- Colour alone does not say "there are lyrics", so a dot and the name
           say it too. -->
      <button
        :class="[CHIP, 'relative', hasLyrics ? 'text-accent' : 'text-outline hover:text-ink']"
        :aria-label="hasLyrics ? $t('player.panel.lyricsAvailable') : undefined"
        aria-haspopup="dialog"
        @click="openLyrics"
      >
        <IconLyrics class="size-4" />
        {{ $t('player.panel.lyrics') }}
        <span v-if="hasLyrics" class="chip-dot" aria-hidden="true"></span>
      </button>

      <button
        :class="CHIP"
        class="text-outline hover:text-ink"
        aria-haspopup="dialog"
        @click="openDetails"
      >
        <IconDetails class="size-4" />
        {{ $t('player.panel.details') }}
      </button>

      <button
        :class="CHIP"
        class="text-outline hover:text-ink"
        aria-haspopup="dialog"
        @click="tags.show()"
      >
        <IconTags class="size-4" />
        {{ $t('player.panel.tags') }}
      </button>

      <div v-if="showPlaybackMenu" class="relative">
        <button
          ref="playbackTrigger"
          :class="[
            CHIP,
            'relative',
            showPlayback || playbackSet ? 'bg-accent-soft text-accent' : 'text-outline hover:text-ink',
          ]"
          :aria-label="playbackSet ? $t('player.panel.playbackSet') : undefined"
          :aria-expanded="showPlayback"
          aria-haspopup="menu"
          @click="togglePlayback"
        >
          <IconPlayback class="size-4" />
          {{ $t('player.panel.playback') }}
          <span v-if="playbackSet" class="chip-dot" aria-hidden="true"></span>
        </button>

        <div
          v-if="showPlayback"
          ref="playbackMenu"
          role="menu"
          :aria-label="$t('player.panel.playback')"
          @keydown="playbackKeys.onKeydown"
          class="pop-in absolute right-0 bottom-full z-10 mb-1 w-60 origin-bottom-right overflow-hidden rounded-control border border-surface-2 bg-surface py-1 shadow-lg"
        >
          <template v-if="permissions.can(Capability.Modes)">
            <button
              role="menuitemcheckbox"
              :aria-checked="player.stopAfterCurrent"
              :class="[MENU_ROW, player.stopAfterCurrent ? 'text-accent' : 'text-ink-soft']"
              @click="player.setStopAfterCurrent(!player.stopAfterCurrent)"
            >
              <IconStopAfter class="size-4 shrink-0" />
              <span class="truncate">{{ $t('player.action.stopAfterCurrent') }}</span>
              <IconCheck v-if="player.stopAfterCurrent" class="ml-auto size-4 shrink-0" />
            </button>
            <!-- The only setting here that needs an account, so the only one the
                 server can refuse; the reason is shown under it. -->
            <button
              role="menuitemcheckbox"
              :aria-checked="player.scrobbling"
              :aria-describedby="player.scrobblingRefusal ? 'scrobble-refusal' : undefined"
              :class="[MENU_ROW, player.scrobbling ? 'text-accent' : 'text-ink-soft']"
              @click="player.setScrobbling(!player.scrobbling)"
            >
              <IconScrobble class="size-4 shrink-0" />
              <span class="truncate">{{ $t('player.action.scrobble') }}</span>
              <IconCheck v-if="player.scrobbling" class="ml-auto size-4 shrink-0" />
            </button>
            <p
              v-if="player.scrobblingRefusal"
              id="scrobble-refusal"
              class="px-3 pb-2 text-2xs text-outline"
              role="status"
            >
              {{ player.scrobblingRefusal }}
            </p>
          </template>
          <button
            role="menuitem"
            aria-haspopup="dialog"
            :class="[MENU_ROW, sleep.action ? 'text-accent' : 'text-ink-soft']"
            @click="openSleep"
          >
            <IconSleep class="size-4 shrink-0" />
            <span class="truncate">{{ $t('player.sleep.title') }}</span>
            <span
              class="ml-auto shrink-0 text-2xs tabular-nums"
              :class="sleep.action ? '' : 'text-outline'"
            >
              {{ sleep.action ? formatDuration(sleep.remainingMs) : $t('player.sleep.menuOff') }}
            </span>
          </button>
        </div>
      </div>

      <div v-if="permissions.can(Capability.Output)" class="relative">
        <button
          ref="outputTrigger"
          :class="[
            CHIP,
            showOutput ? 'bg-accent-soft text-accent' : 'text-outline hover:text-ink',
          ]"
          :aria-expanded="showOutput"
          aria-haspopup="menu"
          @click="toggleOutput"
        >
          <IconOutput class="size-4" />
          {{ $t('player.panel.output') }}
        </button>

        <div
          v-if="showOutput"
          ref="outputMenu"
          role="menu"
          :aria-label="$t('player.panel.output')"
          @keydown="outputKeys.onKeydown"
          class="pop-in absolute right-0 bottom-full z-10 mb-1 w-60 origin-bottom-right overflow-hidden rounded-control border border-surface-2 bg-surface py-1 shadow-lg"
        >
          <p v-if="output.outputs.devices.length === 0" class="px-3 py-2 text-2xs text-outline">
            {{ $t('player.empty.outputs') }}
          </p>
          <button
            v-for="device in output.outputs.devices"
            v-else
            :key="device"
            role="menuitemradio"
            :aria-checked="device === output.outputs.active"
            :class="[MENU_ROW, device === output.outputs.active ? 'text-accent' : 'text-ink-soft']"
            @click="output.setOutput(device)"
          >
            <IconCheck v-if="device === output.outputs.active" class="size-4 shrink-0" />
            <span v-else class="size-4 shrink-0" />
            <span class="truncate">{{ device }}</span>
          </button>
        </div>
      </div>
    </div>
  </div>

  <PanelSheet :open="showLyrics" :title="trackTitle" @close="showLyrics = false">
    <EmptyState
      v-if="player.lyrics.lines.length === 0"
      :icon="IconLyrics"
      :title="$t('player.empty.lyrics')"
    />
    <div v-else ref="lyricsBox" class="space-y-2 py-2">
      <!-- The line being sung is larger as well as brighter, so it is findable
           without reading. It scales rather than changing font size: a size
           change reflows every line below it, and the list is scrolling itself
           at the same time. -->
      <p
        v-for="(line, index) in player.lyrics.lines"
        :key="index"
        class="origin-center text-center text-base transition-all duration-200"
        :class="
          index === activeLine
            ? 'scale-110 font-semibold text-accent'
            : 'text-ink-soft opacity-60'
        "
      >
        {{ line.text || ' ' }}
      </p>
    </div>
  </PanelSheet>

  <PanelSheet :open="showSleep" :title="$t('player.sleep.title')" @close="showSleep = false">
    <SleepTimerPanel v-if="showSleep" />
  </PanelSheet>

  <PanelSheet :open="tags.open" :title="trackTitle" @close="tags.hide()">
    <TagEditor />
  </PanelSheet>

  <PanelSheet :open="showDetails" :title="trackTitle" @close="showDetails = false">
    <EmptyState
      v-if="detailRows.length === 0"
      :icon="IconDetails"
      :title="$t('player.empty.details')"
    />
    <dl v-else class="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
      <template v-for="row in detailRows" :key="row.label">
        <dt class="text-outline">{{ row.label }}</dt>
        <dd class="break-words text-ink-soft">{{ row.value }}</dd>
      </template>
    </dl>
  </PanelSheet>
</template>
