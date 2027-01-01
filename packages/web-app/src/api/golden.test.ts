import { describe, expect, it } from 'vitest'
import { z } from 'zod/mini'

import { OpResponseSchemas } from './responses'

const fixtures = import.meta.glob<string>('../../../mbrc-core/tests/golden/v6/*.jsonl', {
  eager: true,
  query: '?raw',
  import: 'default',
})
const record = z.object({ request: z.string(), response: z.string() })
const request = z.object({ op: z.string() })
const response = z.object({ error: z.optional(z.unknown()), data: z.optional(z.unknown()) })
const schemas = new Map(Object.entries(OpResponseSchemas))

function successfulOperations() {
  const covered = new Set<string>()
  for (const body of Object.values(fixtures)) {
    for (const line of body.trim().split('\n')) {
      const fixture = record.parse(JSON.parse(line))
      const { op } = request.parse(JSON.parse(fixture.request))
      const schema = schemas.get(op)
      const reply = response.parse(JSON.parse(fixture.response))
      if (schema && !reply.error) {
        schema.parse(reply.data)
        covered.add(op)
      }
    }
  }
  return covered
}

describe('web client V6 contract', () => {
  it('accepts a successful Rust fixture for every web operation', () => {
    expect(successfulOperations()).toStrictEqual(new Set(schemas.keys()))
  })
})
