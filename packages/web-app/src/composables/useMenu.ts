/**
 * Keyboard behaviour for a menu opened from a button.
 *
 * Opening moves focus to the first item. ArrowUp and ArrowDown step through the
 * items and wrap, Home and End jump to either end. Escape and Tab close the menu
 * and put focus back on the button, as does any close while focus was inside
 * it, so choosing an item does not drop focus on the page body. A close from a
 * tap elsewhere leaves focus where the tap put it.
 *
 * The menu is often teleported to the body, so Tab from its last item would
 * land at the end of the document rather than after the button: closing on Tab
 * is what keeps the tab order where the reader left it.
 *
 * Items load late in one menu (the output devices), so focus moves in on the
 * first item that appears rather than only at the moment of opening.
 */

import { nextTick, onBeforeUnmount, onMounted, watch } from 'vue'
import type { Ref } from 'vue'

/** What counts as an item. A disabled one is skipped, as a menu skips it. */
const ITEM_SELECTOR = '[role^="menuitem"]:not([disabled])'

export interface MenuRefs {
  open: Ref<boolean>
  trigger: Ref<HTMLElement | null>
  menu: Ref<HTMLElement | null>
}

export interface Menu {
  /** Bound to the menu element's `keydown`. */
  onKeydown: (event: KeyboardEvent) => void
}

function items(menu: HTMLElement | null): HTMLElement[] {
  return menu ? [...menu.querySelectorAll<HTMLElement>(ITEM_SELECTOR)] : []
}

export function useMenu({ open, trigger, menu }: MenuRefs): Menu {
  let observer: MutationObserver | null = null

  function focusFirst(): boolean {
    const [first] = items(menu.value)
    first?.focus()
    return first !== undefined
  }

  function close() {
    open.value = false
  }

  // Post, so the menu has rendered and its ref is set.
  watch(
    open,
    (isOpen) => {
      observer?.disconnect()
      observer = null
      if (!isOpen || focusFirst() || !menu.value) return
      observer = new MutationObserver(() => {
        if (focusFirst()) observer?.disconnect()
      })
      observer.observe(menu.value, { childList: true, subtree: true })
    },
    { flush: 'post' },
  )

  // Sync, so focus is read before the menu leaves the DOM and takes it along.
  watch(
    open,
    async (isOpen) => {
      const active = document.activeElement
      const wasInside = active !== null && menu.value?.contains(active) === true
      if (isOpen || !wasInside) return
      await nextTick()
      trigger.value?.focus({ preventScroll: true })
    },
    { flush: 'sync' },
  )

  function onKeydown(event: KeyboardEvent) {
    const list = items(menu.value)
    const at = list.indexOf(document.activeElement as HTMLElement)
    const go = (index: number) => {
      event.preventDefault()
      list[(index + list.length) % list.length]?.focus()
    }
    switch (event.key) {
      case 'ArrowDown': {
        go(at + 1)
        break
      }
      case 'ArrowUp': {
        go(at === -1 ? -1 : at - 1)
        break
      }
      case 'Home': {
        go(0)
        break
      }
      case 'End': {
        go(-1)
        break
      }
      case 'Tab': {
        event.preventDefault()
        close()
        break
      }
      default:
    }
  }

  /** Escape closes from anywhere, including the button itself. */
  function onDocumentKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && open.value) close()
  }

  onMounted(() => document.addEventListener('keydown', onDocumentKeydown))
  onBeforeUnmount(() => {
    document.removeEventListener('keydown', onDocumentKeydown)
    observer?.disconnect()
  })

  return { onKeydown }
}
