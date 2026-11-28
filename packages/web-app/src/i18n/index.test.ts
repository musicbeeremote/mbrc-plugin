import { describe, expect, it } from 'vitest'

import { setLocale } from './index'

describe('setLocale', () => {
  it('puts the locale on the html element, for a screen reader to pick its voice', async () => {
    document.documentElement.lang = 'xx'

    await setLocale('en')

    expect(document.documentElement.lang).toBe('en')
  })

  it('leaves the html element alone for a locale it does not have', async () => {
    document.documentElement.lang = 'en'

    await setLocale('tlh')

    expect(document.documentElement.lang).toBe('en')
  })
})
