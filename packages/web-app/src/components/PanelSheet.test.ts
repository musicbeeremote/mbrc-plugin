import { assert, expect, test, vi } from 'vitest'
import { createApp, h, nextTick, ref } from 'vue'

import PanelSheet from './PanelSheet.vue'

test('opens an initially requested sheet and dismisses it only once', async () => {
  const open = ref(true)
  const close = vi.fn<() => void>(() => {
    open.value = false
  })
  const root = document.createElement('div')
  document.body.append(root)
  const app = createApp(() => h(PanelSheet, { title: 'Details', open: open.value, onClose: close }))
  app.config.globalProperties.$t = (key: string) => key
  app.mount(root)
  try {
    await nextTick()
    const dialog = root.querySelector('dialog')
    assert(dialog)

    expect(dialog.open).toBe(true)

    dialog.getAnimations = () => []
    root.querySelector('button')?.click()
    await nextTick()

    expect(dialog.open).toBe(false)

    dialog.dispatchEvent(new Event('close'))

    expect(close).toHaveBeenCalledTimes(1)

    open.value = true
    await nextTick()
    dialog.dispatchEvent(new Event('close'))

    expect(dialog.open).toBe(true)
    expect(close).toHaveBeenCalledTimes(1)
  } finally {
    app.unmount()
    root.remove()
  }
})
