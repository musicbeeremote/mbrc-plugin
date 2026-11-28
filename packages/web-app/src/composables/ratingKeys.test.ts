import { describe, expect, it } from 'vitest'

import { ratingForKey } from './ratingKeys'

describe('the rating slider keys', () => {
  it('steps half a star with the arrows', () => {
    expect(ratingForKey(3, 'ArrowRight')).toBe(3.5)
    expect(ratingForKey(3, 'ArrowUp')).toBe(3.5)
    expect(ratingForKey(3, 'ArrowLeft')).toBe(2.5)
    expect(ratingForKey(3, 'ArrowDown')).toBe(2.5)
  })

  it('starts an unrated track at half a star', () => {
    expect(ratingForKey(null, 'ArrowRight')).toBe(0.5)
  })

  it('clears the rating when stepped below half a star', () => {
    expect(ratingForKey(0.5, 'ArrowLeft')).toBeNull()
    expect(ratingForKey(null, 'ArrowLeft')).toBeNull()
  })

  it('stops at five stars', () => {
    expect(ratingForKey(5, 'ArrowRight')).toBe(5)
    expect(ratingForKey(4.5, 'PageUp')).toBe(5)
  })

  it('steps a whole star with Page Up and Page Down', () => {
    expect(ratingForKey(2.5, 'PageUp')).toBe(3.5)
    expect(ratingForKey(2.5, 'PageDown')).toBe(1.5)
    expect(ratingForKey(1, 'PageDown')).toBeNull()
  })

  it('clears with Delete, Backspace or Home, and goes to five with End', () => {
    expect(ratingForKey(4, 'Delete')).toBeNull()
    expect(ratingForKey(4, 'Backspace')).toBeNull()
    expect(ratingForKey(4, 'Home')).toBeNull()
    expect(ratingForKey(1, 'End')).toBe(5)
  })

  it('leaves every other key to the page', () => {
    expect(ratingForKey(3, 'Tab')).toBeUndefined()
    expect(ratingForKey(3, ' ')).toBeUndefined()
    expect(ratingForKey(3, 'Enter')).toBeUndefined()
  })
})
