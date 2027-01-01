import { describe, expect, it } from 'vitest'

import { OpError, decodeJson, parseError, parseResponse } from './parse'
import { EventPayloadSchemas, OpResponseSchemas } from './responses'

const STATUS = {
  play_state: 'playing',
  volume: 42,
  muted: false,
  shuffle: 'off',
  repeat: 'none',
  scrobbling: true,
  stop_after_current: false,
}

describe('folder page validation', () => {
  const page = {
    total: 1,
    offset: 0,
    breadcrumbs: [{ folder_id: null, name: 'Root' }],
    version: 'v1',
    folder_count: 0,
    items: [{ kind: 'future' }],
  }

  it('skips unknown kinds without accepting malformed tracks or folders', () => {
    expect(parseResponse('library_folder', page).items).toStrictEqual([null])

    for (const kind of ['folder', 'track', 1]) {
      expect(() => parseResponse('library_folder', { ...page, items: [{ kind }] })).toThrow(OpError)
    }
  })

  it('rejects invalid counts, empty identifiers and missing breadcrumbs', () => {
    const invalid = [
      { folder_count: -1 },
      { folder_count: 0.5 },
      { version: '' },
      { library_id: '' },
      { breadcrumbs: [] },
    ]

    for (const fields of invalid) {
      expect(() => parseResponse('library_folder', { ...page, ...fields })).toThrow(OpError)
    }
  })
})

describe('parsing an op response', () => {
  it('keeps library cursors and attribution on image updates and artist pages', () => {
    const artist = {
      artist: 'Example',
      image_hash: 'abc',
      image_source: 'commons',
      image_credit: { author: 'A', license: 'CC', license_url: '', page_url: 'https://example.org' },
    }
    const page = { total: 1, offset: 0, items: [{ ...artist, count: 2 }] }

    expect(EventPayloadSchemas.library_changed.parse({ head: 'next' })).toStrictEqual({ head: 'next' })
    expect(EventPayloadSchemas.library_artist_image_updated.parse(artist)).toStrictEqual(artist)
    expect(parseResponse('library_artists', page)).toStrictEqual(page)
  })

  it('keeps status and events usable with future playback modes', () => {
    const future = { ...STATUS, play_state: 'buffering', shuffle: 'smart', repeat: 'range' }

    expect(parseResponse('player_status', future)).toStrictEqual({
      ...STATUS, play_state: 'undefined', shuffle: null, repeat: null,
    })
    expect(EventPayloadSchemas.shuffle_changed.parse(future)).toStrictEqual({ shuffle: null })
    expect(EventPayloadSchemas.repeat_changed.parse(future)).toStrictEqual({ repeat: null })
    expect(EventPayloadSchemas.play_state_changed.parse(future)).toStrictEqual({ play_state: 'undefined' })

    for (const key of ['play_state', 'shuffle', 'repeat']) {
      expect(() => parseResponse('player_status', { ...STATUS, [key]: 42 })).toThrow(OpError)
    }
  })

  it('returns the payload when it is the shape the op promises', () => {
    expect(parseResponse('player_status', STATUS)).toStrictEqual(STATUS)
  })

  // The wire is the one place data arrives unchecked. A payload that is not the
  // promised shape would otherwise surface much later, as a render of
  // `undefined` somewhere unrelated to the op that returned it.
  it('refuses a payload that is missing a field, naming the field', () => {
    expect(() => parseResponse('player_status', { volume: 42 })).toThrow(OpError)
    expect(() => parseResponse('player_status', { volume: 42 })).toThrow(
      expect.objectContaining({ code: 'internal_error', field: 'play_state' }),
    )
  })

  it('refuses a field of the wrong type', () => {
    expect(() => parseResponse('player_set_volume', { volume: '42' })).toThrow(OpError)
  })

  // V6 grows additively, so a field this build has not heard of is dropped
  // rather than treated as an error: a client that refused one could never have
  // anything added to it.
  it('drops a field this build does not know and keeps the rest', () => {
    expect(parseResponse('player_status', { ...STATUS, invented_later: true })).toStrictEqual(
      STATUS,
    )
  })

  // A command answers `{}` today and may answer something later.
  it('accepts anything for an op that answers nothing', () => {
    expect(parseResponse('player_play', {})).toStrictEqual({})
    expect(parseResponse('player_play', undefined)).toStrictEqual({})
  })

  it('parses a page by parsing every item in it', () => {
    const page = { total: 1, offset: 0, items: [{ genre: 'Jazz', count: 5 }] }

    expect(parseResponse('library_genres', page)).toStrictEqual(page)
    expect(() => parseResponse('library_genres', { total: 1, offset: 0, items: [{}] })).toThrow(
      OpError,
    )
  })

  it('reads lyrics with nothing to show as an empty list', () => {
    const none = { type: 'none', lines: [] }

    expect(parseResponse('now_playing_lyrics', none)).toStrictEqual(none)
  })
})

describe('parsing the auto-shutdown status', () => {
  const TIMER = {
    active: true,
    action: 'sleep',
    remaining_ms: 1_740_000,
    final_countdown: false,
    waiting_for_track: false,
    fade_out: true,
    complete_last_track: true,
  }

  it('reads a running timer with the power grant', () => {
    const status = { ...TIMER, power_allowed: true }

    expect(parseResponse('system_auto_shutdown', status)).toStrictEqual(status)
    expect(parseResponse('system_set_auto_shutdown', status)).toStrictEqual(status)
  })

  // A null action is how the server says no timer is set; it is not a missing field.
  it('reads no timer as a null action', () => {
    const off = { ...TIMER, active: false, action: null, remaining_ms: 0, power_allowed: false }

    expect(parseResponse('system_auto_shutdown', off).action).toBeNull()
    expect(() => parseResponse('system_auto_shutdown', { ...off, action: undefined })).toThrow(
      expect.objectContaining({ field: 'action' }),
    )
  })

  it('refuses an op answer without the power grant', () => {
    expect(() => parseResponse('system_auto_shutdown', TIMER)).toThrow(
      expect.objectContaining({ field: 'power_allowed' }),
    )
  })

  it('distinguishes an unsupported action from an inactive timer', () => {
    const status = parseResponse('system_auto_shutdown', { ...TIMER, action: 'reboot', power_allowed: true })

    expect(status.action).toBe('unknown')
    expect(status.remaining_ms).toBe(TIMER.remaining_ms)
  })

  it('reads the event, which leaves the power grant out', () => {
    const parsed = EventPayloadSchemas.auto_shutdown_changed.parse({ ...TIMER, power_allowed: true })

    expect(parsed).toStrictEqual(TIMER)
  })
})

describe('parsing an error', () => {
  it('reads a well-formed protocol error', () => {
    expect(parseError({ code: 'stale_list', message: 'the queue moved' })).toStrictEqual({
      code: 'stale_list',
      message: 'the queue moved',
    })
  })

  // Refusing to parse an error would turn a server that reported a problem into
  // a client that reports nothing, so an unknown code is kept as it arrived.
  it('keeps a code this build predates', () => {
    expect(parseError({ code: 'invented_later', message: 'hm' })).toMatchObject({
      code: 'invented_later',
    })
  })

  it('yields nothing for something that is not an error at all', () => {
    expect(parseError({ message: 'no code' })).toBeNull()
    expect(parseError(undefined)).toBeNull()
  })
})

describe('decoding a frame', () => {
  // One malformed frame must not take the socket down with it.
  it('yields nothing rather than throwing on a frame that is not JSON', () => {
    expect(decodeJson('not json')).toBeNull()
    expect(decodeJson('{"a":1}')).toStrictEqual({ a: 1 })
  })
})

/** A stream has no length; the server says so with a null duration. */
describe('a stream playing', () => {
  const stream = {
    src: 'http://radio.example/live.pls',
    artist: ['Primus'],
    artist_display: 'Primus',
    artist_credits: [{ name: 'Primus', role: 'artist' }],
    title: 'Live song',
    album: 'Station',
    album_artist: '',
    track_no: 0,
    disc_no: 0,
    genre: ['Rock'],
    composer: [],
    year: null,
    original_year: null,
    duration_ms: null,
    rating: null,
    date_added: null,
  }

  it('defaults missing composers but rejects malformed credits', () => {
    const legacy = { ...stream, composer: undefined, original_year: undefined }

    expect(parseResponse('track_get', legacy).composer).toStrictEqual([])
    expect(parseResponse('track_get', { ...stream, composer: ['Composer'] }).composer).toStrictEqual(['Composer'])
    expect(() => parseResponse('track_get', { ...stream, composer: null })).toThrow(OpError)
    expect(() => parseResponse('track_get', { ...stream, composer: [42] })).toThrow(OpError)
  })

  it('is a now-playing state with a track and no duration', () => {
    const state = OpResponseSchemas.now_playing_state.parse({
      track: stream,
      list_order: 0,
      position_ms: 14_718,
      duration_ms: null,
      lfm_status: 'normal',
    })

    expect(state.track?.title).toBe('Live song')
    expect(state.duration_ms).toBeNull()
  })

  it('has a position with no duration', () => {
    const position = OpResponseSchemas.now_playing_position.parse({
      position_ms: 1000,
      duration_ms: null,
    })

    expect(position.duration_ms).toBeNull()
  })
})
