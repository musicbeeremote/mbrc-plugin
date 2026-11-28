/**
 * What a key does to a half-star rating on the rating slider.
 *
 * Zero is "not rated", the slider's minimum, so stepping down from half a star
 * clears the rating the same way Delete does.
 */

export const RATING_MAX = 5
const STEP = 0.5

/** `undefined` for a key the slider does not take; `null` clears the rating. */
export function ratingForKey(rating: number | null, key: string): number | null | undefined {
  const now = rating ?? 0
  const to = (value: number) => {
    const clamped = Math.min(Math.max(value, 0), RATING_MAX)
    return clamped === 0 ? null : clamped
  }
  switch (key) {
    case 'ArrowRight':
    case 'ArrowUp': {
      return to(now + STEP)
    }
    case 'ArrowLeft':
    case 'ArrowDown': {
      return to(now - STEP)
    }
    case 'PageUp': {
      return to(now + 1)
    }
    case 'PageDown': {
      return to(now - 1)
    }
    case 'Home':
    case 'Delete':
    case 'Backspace': {
      return null
    }
    case 'End': {
      return RATING_MAX
    }
    default: {
      return undefined
    }
  }
}
