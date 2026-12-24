import { describe, expect, it } from 'vitest'

import { pagedList } from './pagedList'
import type { PageOf } from './pagedList'

/** A read whose answers the test releases by hand, in any order. */
function controlled() {
  const pending: { offset: number; settle: (page: PageOf<number>) => void }[] = []
  const read = (offset: number) =>
    new Promise<PageOf<number>>((resolve) => {
      pending.push({ offset, settle: resolve })
    })
  return { read, pending }
}

const page = (from: number, count: number, total: number): PageOf<number> => ({
  total,
  items: Array.from({ length: count }, (_, i) => from + i),
})

describe('pagedList', () => {
  it('reads from the start, then continues where it stopped', async () => {
    const { read, pending } = controlled()
    const list = pagedList(read)

    const first = list.load()
    pending[0].settle(page(0, 2, 4))
    await first
    const second = list.load(true)

    expect(pending[1].offset).toBe(2)

    pending[1].settle(page(2, 2, 4))
    await second

    expect(list.items.value).toStrictEqual([0, 1, 2, 3])
    expect(list.hasMore.value).toBe(false)
  })

  it('drops a slow first page once a newer read has started', async () => {
    const { read, pending } = controlled()
    const list = pagedList(read)

    const slow = list.load()
    const fresh = list.load()
    pending[1].settle(page(100, 1, 1))
    await fresh
    pending[0].settle(page(0, 3, 3))

    await expect(slow).resolves.toBeUndefined()
    expect(list.items.value).toStrictEqual([100])
  })

  it('does not append a page asked for before the list was read again', async () => {
    const { read, pending } = controlled()
    const list = pagedList(read)
    const first = list.load()
    pending[0].settle(page(0, 2, 4))
    await first

    const late = list.load(true)
    const reread = list.load()
    pending[2].settle(page(50, 2, 2))
    await reread
    pending[1].settle(page(2, 2, 4))

    await expect(late).resolves.toBeUndefined()
    expect(list.items.value).toStrictEqual([50, 51])
  })

  it('drops an answer that lands after a reset', async () => {
    const { read, pending } = controlled()
    const list = pagedList(read)
    const asked = list.load()
    list.reset()
    pending[0].settle(page(0, 2, 2))

    await expect(asked).resolves.toBeUndefined()
    expect(list.items.value).toStrictEqual([])
    expect(list.loading.value).toBe(false)
  })
})
