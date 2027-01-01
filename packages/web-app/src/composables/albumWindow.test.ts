import { expect, test } from 'vitest'

import { albumWindow } from './albumWindow'

test('reserves the full grid height including a partial last row', () => {
  expect(albumWindow(1000, { columns: 6, stride: 200, top: 0, height: 600 })).toStrictEqual({ first: 0, last: 48, before: 0, after: 31800 })
  expect(albumWindow(1000, { columns: 6, stride: 200, top: 16000, height: 600 })).toStrictEqual({ first: 468, last: 516, before: 15600, after: 16200 })
})

test('clamps a stale scroll position after filtering or resizing', () => {
  expect(albumWindow(3, { columns: 2, stride: 200, top: 8000, height: 600 })).toStrictEqual({ first: 0, last: 3, before: 0, after: 0 })
  expect(albumWindow(0, { columns: 2, stride: 200, top: 8000, height: 600 })).toStrictEqual({ first: 0, last: 0, before: 0, after: 0 })
})
