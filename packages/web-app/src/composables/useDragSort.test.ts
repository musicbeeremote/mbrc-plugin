import { nextTick } from 'vue'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { useDragSort } from './useDragSort'

const ROW = 40

/**
 * A handle inside a real row, in the markup the queue actually renders.
 *
 * Built rather than faked: a stub that answers every `closest` hid a selector
 * naming a tag the virtual list does not render, so no drag ever started.
 */
function handleInARow(): HTMLElement {
  const row = document.createElement('div')
  row.dataset.dragRow = ''
  row.getBoundingClientRect = () => ({ height: ROW }) as DOMRect
  const handle = document.createElement('button')
  handle.setPointerCapture = () => undefined
  row.append(handle)
  document.body.append(row)
  return handle
}

let handle: HTMLElement = handleInARow()

beforeEach(() => {
  document.body.innerHTML = ''
  handle = handleInARow()
})

function pointer(clientY: number): PointerEvent {
  return {
    clientY,
    pointerId: 1,
    currentTarget: handle,
    preventDefault: () => undefined,
  } as unknown as PointerEvent
}

describe('dragging a row to a new place', () => {
  it('lands where the pointer travelled, in whole rows', () => {
    const onDrop = vi.fn<(from: number, to: number) => undefined>()
    const drag = useDragSort(() => 5, onDrop)

    drag.start(1, pointer(0))
    drag.move(pointer(ROW * 2))

    expect(drag.to.value).toBe(3)

    drag.drop()

    expect(onDrop).toHaveBeenCalledWith(1, 3)
  })

  // The handle finds its row by an attribute the row carries. A selector that
  // named a tag found nothing in the virtual list, so `start` returned before
  // it had picked anything up and every drag was silently refused.
  it('picks the row up when the handle sits in one', () => {
    const drag = useDragSort(() => 5, vi.fn<(from: number, to: number) => undefined>())

    drag.start(2, pointer(0))

    expect(drag.from.value).toBe(2)
  })

  // A tap on the handle must not reorder anything: without a threshold, a
  // pointer that wobbles by a pixel would still round to the same row and fire.
  it('does not report a move that never left the row', () => {
    const onDrop = vi.fn<(from: number, to: number) => undefined>()
    const drag = useDragSort(() => 5, onDrop)

    drag.start(2, pointer(0))
    drag.move(pointer(2))
    drag.drop()

    expect(onDrop).not.toHaveBeenCalled()
    expect(drag.from.value).toBe(-1)
  })

  it('cannot be dragged off either end of the list', () => {
    const onDrop = vi.fn<(from: number, to: number) => undefined>()
    const drag = useDragSort(() => 3, onDrop)

    drag.start(0, pointer(0))
    drag.move(pointer(-ROW * 4))

    expect(drag.to.value).toBe(0)

    drag.move(pointer(ROW * 9))

    expect(drag.to.value).toBe(2)
  })

  // The rows between the source and the target move out of the way by exactly
  // one row, in the direction opposite the drag.
  it('opens a gap by shifting the rows it passes', () => {
    const drag = useDragSort(() => 5, vi.fn<(from: number, to: number) => undefined>())

    drag.start(1, pointer(0))
    drag.move(pointer(ROW * 2))

    expect(drag.shift(0)).toBe(0)
    expect(drag.shift(2)).toBe(-ROW)
    expect(drag.shift(3)).toBe(-ROW)
    expect(drag.shift(4)).toBe(0)
    expect(drag.shift(1)).toBe(0)
  })
})

/** Rows as the virtual list renders them, each with its handle, put in `list`. */
function rowsIn(list: HTMLElement, count: number): HTMLElement[] {
  list.replaceChildren()
  const handles = Array.from({ length: count }, (_, index) => {
    const row = document.createElement('div')
    row.dataset.dragRow = ''
    row.dataset.dragIndex = String(index)
    const button = document.createElement('button')
    button.dataset.dragHandle = ''
    row.append(button)
    list.append(row)
    return button
  })
  return handles
}

function handleAt(handles: HTMLElement[], index: number): HTMLElement {
  const found = handles[index]
  if (!found) throw new Error(`no row ${index}`)
  return found
}

function listOf(count: number): HTMLElement[] {
  document.body.innerHTML = ''
  const list = document.createElement('div')
  document.body.append(list)
  return rowsIn(list, count)
}

function key(target: HTMLElement, name: string, init: Partial<KeyboardEvent> = {}) {
  const preventDefault = vi.fn<() => void>()
  const event = { key: name, currentTarget: target, preventDefault, ...init } as unknown as KeyboardEvent
  return { event, preventDefault }
}

describe('moving a row from the keyboard', () => {
  it('moves the row one place for each arrow press', () => {
    const handles = listOf(4)
    const onDrop = vi.fn<(from: number, to: number) => undefined>()
    const drag = useDragSort(() => 4, onDrop)

    drag.nudge(1, key(handleAt(handles, 1), 'ArrowDown').event)
    drag.nudge(1, key(handleAt(handles, 1), 'ArrowUp').event)

    expect(onDrop.mock.calls).toStrictEqual([
      [1, 2],
      [1, 0],
    ])
  })

  it('takes the arrow with Alt held as well', () => {
    const handles = listOf(3)
    const onDrop = vi.fn<(from: number, to: number) => undefined>()
    const drag = useDragSort(() => 3, onDrop)

    drag.nudge(0, key(handleAt(handles, 0), 'ArrowDown', { altKey: true }).event)

    expect(onDrop).toHaveBeenCalledWith(0, 1)
  })

  // The arrow still must not scroll the list out from under the focused row.
  it('does nothing past either end, but still keeps the key', () => {
    const handles = listOf(3)
    const onDrop = vi.fn<(from: number, to: number) => undefined>()
    const drag = useDragSort(() => 3, onDrop)

    const up = key(handleAt(handles, 0), 'ArrowUp')
    drag.nudge(0, up.event)
    drag.nudge(2, key(handleAt(handles, 2), 'ArrowDown').event)

    expect(onDrop).not.toHaveBeenCalled()
    expect(up.preventDefault).toHaveBeenCalledWith()
  })

  it('leaves other keys and browser shortcuts alone', () => {
    const handles = listOf(3)
    const onDrop = vi.fn<(from: number, to: number) => undefined>()
    const drag = useDragSort(() => 3, onDrop)

    const enter = key(handleAt(handles, 1), 'Enter')
    drag.nudge(1, enter.event)
    drag.nudge(1, key(handleAt(handles, 1), 'ArrowDown', { ctrlKey: true }).event)
    drag.nudge(1, key(handleAt(handles, 1), 'ArrowDown', { shiftKey: true }).event)

    expect(onDrop).not.toHaveBeenCalled()
    expect(enter.preventDefault).not.toHaveBeenCalled()
  })

  // The list is re-read after a move and its rows replaced, which drops focus
  // on the page; settling puts it on the moved row's handle in its new place.
  it('puts focus on the moved row and reports its new position once the move is applied', async () => {
    const handles = listOf(5)
    const onSettled = vi.fn<(position: number, total: number) => void>()
    const drag = useDragSort(
      () => 5,
      async () => {
        rowsIn(document.body.firstElementChild as HTMLElement, 5)
        return true
      },
      onSettled,
    )

    drag.nudge(2, key(handleAt(handles, 2), 'ArrowDown').event)
    await nextTick()
    await nextTick()

    const reread = [...document.querySelectorAll<HTMLElement>('[data-drag-handle]')]

    expect(document.activeElement).toBe(handleAt(reread, 3))
    expect(onSettled).toHaveBeenCalledWith(4, 5)
  })

  it('reports nothing and keeps focus when the server refuses the move', async () => {
    const handles = listOf(5)
    const grip = handleAt(handles, 2)
    grip.focus()
    const onSettled = vi.fn<(position: number, total: number) => void>()
    const drag = useDragSort(() => 5, async () => false, onSettled)

    drag.nudge(2, key(grip, 'ArrowDown').event)
    await nextTick()
    await nextTick()

    expect(onSettled).not.toHaveBeenCalled()
    expect(document.activeElement).toBe(grip)
  })
})
