import { defineComponent, h, nextTick, ref } from 'vue'
import { mount } from '@vue/test-utils'
import { afterEach, describe, expect, it } from 'vitest'

import { useMenu } from './useMenu'

const ITEMS = ['First', 'Second', 'Off', 'Last']

/** A button and the menu it opens, built the way the app's menus are. */
function menuButton(items: string[] = ITEMS) {
  const open = ref(false)
  const shown = ref(items)
  const component = defineComponent({
    setup() {
      const trigger = ref<HTMLElement | null>(null)
      const menu = ref<HTMLElement | null>(null)
      const { onKeydown } = useMenu({ open, trigger, menu })
      return () => [
        h('button', { ref: trigger, id: 'trigger', onClick: () => (open.value = !open.value) }),
        open.value
          ? h(
              'div',
              { ref: menu, role: 'menu', onKeydown },
              shown.value.map((label) =>
                h('button', { role: 'menuitem', disabled: label === 'Off' }, label),
              ),
            )
          : null,
        h('button', { id: 'elsewhere' }),
      ]
    },
  })
  const wrapper = mount(component, { attachTo: document.body })
  const focused = () => document.activeElement?.textContent ?? ''
  const press = async (key: string) => {
    const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })
    document.activeElement?.dispatchEvent(event)
    await nextTick()
    await nextTick()
    return event
  }
  const openMenu = async () => {
    const trigger = document.querySelector<HTMLElement>('#trigger')
    trigger?.focus()
    trigger?.click()
    await nextTick()
  }
  return { wrapper, open, shown, focused, press, openMenu }
}

let unmount: () => void = () => undefined

afterEach(() => {
  unmount()
  document.body.innerHTML = ''
})

function setUp(items?: string[]) {
  const menu = menuButton(items)
  unmount = () => menu.wrapper.unmount()
  return menu
}

describe('a menu on the keyboard', () => {
  it('puts focus on the first item when it opens', async () => {
    const menu = setUp()
    await menu.openMenu()

    expect(menu.focused()).toBe('First')
  })

  it('steps with the arrows, skips a disabled item and wraps at either end', async () => {
    const menu = setUp()
    await menu.openMenu()

    await menu.press('ArrowDown')

    expect(menu.focused()).toBe('Second')

    await menu.press('ArrowDown')

    expect(menu.focused()).toBe('Last')

    await menu.press('ArrowDown')

    expect(menu.focused()).toBe('First')

    await menu.press('ArrowUp')

    expect(menu.focused()).toBe('Last')
  })

  it('jumps to either end with Home and End', async () => {
    const menu = setUp()
    await menu.openMenu()

    await menu.press('End')

    expect(menu.focused()).toBe('Last')

    await menu.press('Home')

    expect(menu.focused()).toBe('First')
  })

  it('closes on Escape and gives focus back to its button', async () => {
    const menu = setUp()
    await menu.openMenu()
    await menu.press('ArrowDown')

    await menu.press('Escape')

    expect(menu.open.value).toBe(false)
    expect(document.activeElement?.id).toBe('trigger')
  })

  // Teleported to the body, the menu's next tab stop is the end of the page.
  it('closes on Tab and gives focus back to its button rather than moving on', async () => {
    const menu = setUp()
    await menu.openMenu()

    const event = await menu.press('Tab')

    expect(event.defaultPrevented).toBe(true)
    expect(menu.open.value).toBe(false)
    expect(document.activeElement?.id).toBe('trigger')
  })

  it('gives focus back to its button when an item closes it', async () => {
    const menu = setUp()
    await menu.openMenu()

    menu.open.value = false
    await nextTick()
    await nextTick()

    expect(document.activeElement?.id).toBe('trigger')
  })

  it('leaves focus alone when it closes while focus is somewhere else', async () => {
    const menu = setUp()
    await menu.openMenu()
    document.querySelector<HTMLElement>('#elsewhere')?.focus()

    menu.open.value = false
    await nextTick()
    await nextTick()

    expect(document.activeElement?.id).toBe('elsewhere')
  })

  // The output devices arrive after the menu has opened.
  it('moves focus in when its items arrive after it opened', async () => {
    const menu = setUp([])
    await menu.openMenu()

    expect(document.activeElement?.id).toBe('trigger')

    menu.shown.value = ['Speakers']
    await nextTick()
    await new Promise((resolve) => {
      setTimeout(resolve, 0)
    })

    expect(menu.focused()).toBe('Speakers')
  })
})

describe('a menu under a pointer', () => {
  /** A press and the click it ends in, as a tap delivers them. */
  function tap(target: Element | null) {
    target?.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))
    const click = new MouseEvent('click', { bubbles: true, cancelable: true })
    target?.dispatchEvent(click)
    return click
  }

  it('closes on a tap outside without the tap acting on what it landed on', async () => {
    const menu = setUp()
    await menu.openMenu()
    let reached = false
    document.querySelector('#elsewhere')?.addEventListener('click', () => (reached = true))

    const click = tap(document.querySelector('#elsewhere'))

    expect(menu.open.value).toBe(false)
    expect(reached).toBe(false)
    expect(click.defaultPrevented).toBe(true)
  })

  it('lets the next tap through once the menu is closed', async () => {
    const menu = setUp()
    await menu.openMenu()
    tap(document.querySelector('#elsewhere'))
    let reached = false
    document.querySelector('#elsewhere')?.addEventListener('click', () => (reached = true))

    tap(document.querySelector('#elsewhere'))

    expect(reached).toBe(true)
  })

  it('stays open for a tap on one of its own items', async () => {
    const menu = setUp()
    await menu.openMenu()

    const click = tap(document.querySelector('[role="menuitem"]'))

    expect(menu.open.value).toBe(true)
    expect(click.defaultPrevented).toBe(false)
  })
})
