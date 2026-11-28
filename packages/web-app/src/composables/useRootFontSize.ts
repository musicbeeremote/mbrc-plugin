/**
 * The root font size in pixels, kept current while the page is open.
 *
 * A virtual list needs its row height in pixels, but a row sized in pixels
 * clips its text once the reader raises the browser's text size: the text is
 * in rem and grows, the row does not. Rows are sized in rem instead, and this
 * turns rem into the pixels the list maths needs. A hidden probe one rem wide
 * is watched, because nothing fires when the root font size changes.
 */

import { readonly, ref } from 'vue'
import type { Ref } from 'vue'

const FALLBACK_PX = 16

const size = ref(FALLBACK_PX)
let watching = false

function read(): number {
  const px = Number(getComputedStyle(document.documentElement).fontSize.replace('px', ''))
  return Number.isFinite(px) && px > 0 ? px : FALLBACK_PX
}

function watchProbe() {
  watching = true
  size.value = read()
  if (typeof ResizeObserver === 'undefined') return
  const probe = document.createElement('div')
  probe.setAttribute('aria-hidden', 'true')
  probe.style.cssText = 'position:absolute;visibility:hidden;width:1rem;height:0;pointer-events:none'
  document.body.append(probe)
  new ResizeObserver(() => (size.value = read())).observe(probe)
}

export function useRootFontSize(): Readonly<Ref<number>> {
  if (!watching) watchProbe()
  return readonly(size)
}
