<script setup lang="ts">
import { storeToRefs } from 'pinia'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'

import IconFolder from '~icons/lucide/folder'
import IconRight from '~icons/lucide/chevron-right'

import { client } from '../api/client'
import { Op, WireEvent } from '../api/ops'
import type { FolderScope } from '../api/ops'
import { QueueMode } from '../api/types'
import { formatDuration } from '../api/display'
import EmptyState from '../components/EmptyState.vue'
import AlbumArt from '../components/AlbumArt.vue'
import QueueMenu from '../components/QueueMenu.vue'
import { useLazyRows } from '../composables/useLazyRows'
import { noteQueued } from '../composables/queuedNotice'
import { queueTrack, trackOrLevel, wholeScope } from '../composables/queueTracks'
import { folderRoute } from '../router/locations'
import { useFoldersStore } from '../stores/folders'
import { usePermissionsStore } from '../stores/permissions'
import { usePlayerStore } from '../stores/player'
import { usePlaylistPicker } from '../stores/playlistPicker'

const { folderId } = defineProps<{ folderId: string | null }>()
const router = useRouter()
const folders = useFoldersStore()
const permissions = usePermissionsStore()
const player = usePlayerStore()
const picker = usePlaylistPicker()
const { items, page, loading, failure, missing, hasMore } = storeToRefs(folders)
const modes = [QueueMode.Now, QueueMode.Next, QueueMode.Last]
const canQueue = computed(() => permissions.operations?.has(Op.LibraryFolderQueue))
const scopes = computed<FolderScope[]>(() => {
  if (!folderId || !canQueue.value || !page.value) return []
  const result: FolderScope[] = []
  if (page.value.total > page.value.folder_count) result.push('direct')
  if (page.value.folder_count > 0) result.push('recursive')
  return result
})

const { list, containerProps, wrapperProps } = useLazyRows(items, {
  rowRem: ref(3.75),
  hasMore,
  loading,
  loadMore: folders.load,
})

async function queue(scope: FolderScope, mode: QueueMode, play?: string) {
  const count = await folders.queue(scope, mode, play)
  if (count !== undefined) noteQueued(count, mode)
}

function select(src: string, mode: QueueMode) {
  return mode === QueueMode.AddAll ? queue('direct', mode, src) : queueTrack(src, mode)
}

watch(missing, (gone) => {
  if (gone) void router.replace(folderRoute())
})

const position = history.state?.position
let restoring = true
watch([page, loading], () => {
  const el = containerProps.ref.value
  if (!el || !page.value || loading.value || failure.value) return
  const saved = restoring ? folders.scrollPosition(position) : 0
  if (el.scrollHeight - el.clientHeight <= saved && hasMore.value) {
    void folders.load()
    return
  }
  if (restoring) el.scrollTop = saved
  restoring = false
}, { flush: 'post' })

const unsubscribe = client.on(WireEvent.LibraryChanged, () => void folders.open(folderId))
const disconnect = client.on(WireEvent.ConnectionChanged, ({ connected }) => {
  if (connected && !loading.value) void folders.open(folderId)
})
onMounted(() => folders.open(folderId))
onBeforeUnmount(() => {
  unsubscribe()
  disconnect()
  folders.savePosition(position, containerProps.ref.value?.scrollTop ?? 0)
  folders.reset()
})
</script>

<template>
  <nav class="flex flex-wrap items-center gap-1 border-b border-surface-2 px-3 py-2 text-sm" :aria-label="$t('library.tab.folders')">
    <template v-for="(crumb, index) in page?.breadcrumbs" :key="crumb.folder_id ?? ''">
      <IconRight v-if="index" class="size-4 text-outline" />
      <button
        class="max-w-full truncate rounded-control px-1 py-2 text-accent disabled:text-ink"
        :disabled="crumb.folder_id === folderId"
        :aria-current="crumb.folder_id === folderId ? 'page' : undefined"
        @click="router.push(folderRoute(crumb.folder_id))"
      >
        {{ crumb.folder_id === null ? $t('library.tab.folders') : crumb.name }}
      </button>
    </template>
  </nav>
  <div v-if="scopes.length" class="flex flex-wrap border-b border-surface-2 text-xs">
    <QueueMenu
      v-for="scope in scopes"
      :key="scope"
      :label="$t(`library.action.${scope}`)"
      :tracks="wholeScope"
      :modes="modes"
      @select="queue(scope, $event)"
    >
      <span class="text-accent">{{ $t(`library.action.${scope}`) }}</span>
    </QueueMenu>
  </div>
  <div v-show="items.length > 0" v-bind="containerProps" class="min-h-0 flex-1">
    <div v-bind="wrapperProps" role="list">
      <div v-for="{ data, index } in list" :key="index" role="listitem" class="flex h-15 items-center gap-3 border-b border-surface-2 pl-3">
        <button
          v-if="data.kind === 'folder'"
          class="flex h-full w-full items-center gap-3 pr-3 text-left text-sm font-medium transition-colors hover:text-accent"
          @click="router.push(folderRoute(data.folder_id))"
        >
          <IconFolder class="size-10 shrink-0 rounded-control bg-accent-soft p-2 text-accent" />
          <span class="flex-1 truncate">{{ data.name }}</span>
          <IconRight class="size-4 text-outline" />
        </button>
        <template v-else>
          <div class="relative size-10 shrink-0 overflow-hidden rounded-control bg-surface-2">
            <AlbumArt :item="data.track" />
          </div>
          <button
            class="min-w-0 flex-1 text-left"
            :class="{ 'text-accent': player.track?.src === data.track.src }"
            :disabled="!permissions.canQueue(QueueMode.Now, 1)"
            @click="select(data.track.src, QueueMode.Now)"
          >
            <span class="block truncate text-sm font-medium">{{ data.track.title || $t('library.untitled') }}</span>
            <span class="block truncate text-xs text-outline">{{ data.track.artist_display || $t('common.unknown.artist') }} · {{ data.track.album || $t('common.unknown.album') }}</span>
          </button>
          <span class="text-2xs tabular-nums text-outline">{{ formatDuration(data.track.duration_ms) }}</span>
          <QueueMenu
            :inspect="{ src: data.track.src }"
            :label="$t('library.action.more', { title: data.track.title })"
            :tracks="trackOrLevel"
            :modes="canQueue ? undefined : modes"
            playlist
            @select="select(data.track.src, $event)"
            @playlist="picker.show({ srcs: [data.track.src] })"
          />
        </template>
      </div>
    </div>
  </div>
  <p v-if="loading" class="loading-pill" role="status">{{ $t('common.state.loading') }}</p>
  <p v-else-if="failure" class="p-3 text-center text-sm text-danger" role="alert">
    {{ $t('library.failed', { reason: failure }) }}
    <button class="p-2 text-accent" @click="folders.load()">{{ $t('common.retry') }}</button>
  </p>
  <EmptyState v-else-if="!items.length" :icon="IconFolder" :title="$t('library.emptyFolder')">
    <button v-if="folderId" class="empty-action" @click="router.push(folderRoute())">
      {{ $t('library.allFolders') }}
    </button>
  </EmptyState>
</template>
