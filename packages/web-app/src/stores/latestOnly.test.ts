import { describe, expect, it } from 'vitest'

import { latestOnly } from './latestOnly'

describe('latestOnly', () => {
  it('applies the newest reply even when an older one lands after it', async () => {
    const answers: ((value: string) => void)[] = []
    const shown: string[] = []
    const refresh = latestOnly(
      () =>
        new Promise<string>((resolve) => {
          answers.push(resolve)
        }),
      (value) => shown.push(value),
    )

    const older = refresh()
    const newer = refresh()
    answers[1]?.('second')
    await newer
    answers[0]?.('first')
    await older

    expect(shown).toStrictEqual(['second'])
  })

  it('applies every reply that answers in turn', async () => {
    let n = 0
    const shown: number[] = []
    const refresh = latestOnly(
      () => Promise.resolve((n += 1)),
      (value) => shown.push(value),
    )
    await refresh()
    await refresh()

    expect(shown).toStrictEqual([1, 2])
  })
})
