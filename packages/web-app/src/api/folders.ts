import { z } from 'zod/mini'

import { pageSchema, TrackSchema } from './types'

const identifier = z.string().check(z.minLength(1))
const BreadcrumbSchema = z.object({ folder_id: z.nullable(identifier), name: z.string() })
const unknownKind = z.string().check(z.refine(kind => kind !== 'folder' && kind !== 'track'))
const FolderItemSchema = z.union([
  z.object({ kind: z.literal('folder'), folder_id: identifier, name: z.string() }),
  z.object({ kind: z.literal('track'), track: TrackSchema }),
  z.pipe(z.object({ kind: unknownKind }), z.transform(() => null)),
])

export const FolderPageSchema = z.extend(pageSchema(FolderItemSchema), {
  library_id: z.optional(identifier),
  breadcrumbs: z.array(BreadcrumbSchema).check(z.minLength(1)),
  version: identifier,
  folder_count: z.int().check(z.nonnegative()),
})
