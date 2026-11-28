import { describe, expect, it } from 'vitest'

import { useRootFontSize } from './useRootFontSize'

describe('useRootFontSize', () => {
  it('reads the root font size in pixels', () => {
    document.documentElement.style.fontSize = '20px'

    expect(useRootFontSize().value).toBe(20)
  })
})
