import { computed, ref } from 'vue'
import type { ComputedRef, Ref } from 'vue'

/** The part of every paged answer the list itself reads. */
export interface PageOf<T> {
  total: number
  items: T[]
}

/** A paged list's state and the two things done to it. */
export interface PagedList<P extends PageOf<unknown>> {
  items: Ref<P['items']>
  total: Ref<number>
  loading: Ref<boolean>
  hasMore: ComputedRef<boolean>
  load: (append?: boolean) => Promise<P | undefined>
  reset: () => void
}

/**
 * A list read a page at a time, from the start or continued.
 *
 * Every read from the start opens a new generation, and an answer that comes
 * back after a newer read began is dropped: a slow first page cannot replace
 * the list a later one showed, and a late page cannot be appended to a list
 * that was read again since it was asked for.
 */
export function pagedList<P extends PageOf<unknown>>(
  read: (offset: number, fromStart: boolean) => Promise<P>,
): PagedList<P> {
  const items = ref([]) as Ref<P['items']>
  const total = ref(0)
  const loading = ref(false)
  let generation = 0

  const hasMore = computed(() => items.value.length < total.value)

  /** Reads a page; resolves to it, or to `undefined` when it came back too late. */
  async function load(append = false): Promise<P | undefined> {
    if (!append) generation += 1
    const asked = generation
    const offset = append ? items.value.length : 0
    loading.value = true
    try {
      const page = await read(offset, !append)
      if (asked !== generation || (append && items.value.length !== offset)) return undefined
      total.value = page.total
      items.value = append ? [...items.value, ...page.items] : page.items
      return page
    } finally {
      if (asked === generation) loading.value = false
    }
  }

  /** Empties the list, and drops any answer still on its way. */
  function reset(): void {
    generation += 1
    items.value = []
    total.value = 0
    loading.value = false
  }

  return { items, total, loading, hasMore, load, reset }
}
