import { defineStore } from 'pinia'
import { computed, ref, shallowRef } from 'vue'

import { client } from '../api/client'
import { Op } from '../api/ops'
import { queuePlacement } from '../api/queue'
import type { FolderScope } from '../api/ops'
import { OpError, reasonOf } from '../api/parse'
import type { OpResponses } from '../api/responses'
import { ErrorCode } from '../api/types'
import type { QueueMode } from '../api/types'
import { PAGE_SIZE } from './libraryTypes'
import { usePermissionsStore } from './permissions'

type Page = OpResponses['library_folder']

export const useFoldersStore = defineStore('folders', () => {
  const permissions = usePermissionsStore()
  const page = shallowRef<Page>()
  const items = computed(() => page.value?.items.filter(item => item !== null) ?? [])
  const loading = ref(false)
  const failure = ref<string>()
  const missing = ref(false)
  const hasMore = computed(() => page.value !== undefined && page.value.items.length < page.value.total)
  let current: string | null = null
  let generation = 0
  const positions = new Map<number, { folder: string | null; top: number }>()
  let libraryId: string | undefined = undefined
  let retry: ReturnType<typeof setTimeout> | undefined = undefined
  let retries = 0

  function scrollPosition(entry: number) {
    const saved = positions.get(entry)
    return saved?.folder === current ? saved.top : 0
  }

  function savePosition(entry: number, top: number) {
    if (!page.value) return
    if (positions.size >= 100) positions.delete(positions.keys().next().value ?? entry)
    positions.set(entry, { folder: current, top })
  }

  function reset() {
    clearTimeout(retry)
    retries = 0
    generation += 1
    page.value = undefined
    loading.value = false
    failure.value = undefined
    missing.value = false
    current = null
  }

  function request(previous?: Page) {
    return client.call(Op.LibraryFolder, {
      ...(current === null ? {} : { folder_id: current }),
      ...(previous && { version: previous.version }),
      offset: previous?.items.length ?? 0,
      limit: PAGE_SIZE,
    })
  }

  function accept(result: Page, previous?: Page) {
    if (libraryId !== result.library_id) positions.clear()
    libraryId = result.library_id
    page.value = previous ? { ...previous, items: [...previous.items, ...result.items] } : result
    retries = 0
  }

  function failed(error: unknown, retryRead: () => void) {
    if (current !== null && error instanceof OpError && error.code === ErrorCode.NotFound) {
      missing.value = true
      return
    }
    failure.value = reasonOf(error)
    if (error instanceof OpError && [ErrorCode.Unavailable, ErrorCode.StaleList].some(code => code === error.code)) {
      const delay = Math.min(500 * 2 ** retries, 15_000)
      retries += 1
      retry = setTimeout(retryRead, delay)
    }
  }

  async function read(asked: number, retryRead: () => void, previous?: Page): Promise<void> {
    let result: Page | undefined = undefined
    try {
      result = await request(previous)
    } catch (error) {
      if (asked !== generation) return
      if (previous && error instanceof OpError && error.code === ErrorCode.StaleList) {
        page.value = undefined
        return read(asked, retryRead)
      }
      failed(error, retryRead)
      return
    }
    if (asked !== generation) return
    if (previous && (previous.version !== result.version || previous.library_id !== result.library_id)) {
      page.value = undefined
      return read(asked, retryRead)
    }
    if (result.offset !== (previous?.items.length ?? 0) || (result.items.length === 0 && result.offset < result.total)) {
      failed(new OpError({ code: ErrorCode.Internal, message: 'library_folder' }), retryRead)
      return
    }
    accept(result, previous)
    if (hasMore.value && result.items.every(item => item === null)) return read(asked, retryRead, page.value)
  }

  async function load() {
    if (loading.value || (page.value && !hasMore.value)) return
    clearTimeout(retry)
    const asked = generation
    loading.value = true
    failure.value = undefined
    try {
      await read(asked, () => void load(), page.value)
    } finally {
      if (asked === generation) loading.value = false
    }
  }

  async function open(id: string | null) {
    reset()
    current = id
    await load()
  }

  async function queue(scope: FolderScope, mode: QueueMode, play?: string) {
    if (!current || !page.value || !permissions.operations?.has(Op.LibraryFolderQueue)
      || !permissions.canQueue(mode, null)) return
    const asked = generation
    try {
      const result = await client.call(Op.LibraryFolderQueue, {
        folder_id: current, version: page.value.version, scope, ...queuePlacement(mode, play),
      })
      return result.count
    } catch (error) {
      if (asked === generation && error instanceof OpError && (error.code === ErrorCode.StaleList || error.code === ErrorCode.NotFound)) {
        await open(current)
      }
      throw error
    }
  }

  return { scrollPosition, savePosition, page, items, loading, failure, missing, hasMore, open, load, queue, reset }
})
