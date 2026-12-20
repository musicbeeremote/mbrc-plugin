import { z } from 'zod'

import { pageSchema, TrackSchema } from './types'

const folderId = z.string().min(1)
const BreadcrumbSchema = z.object({ folder_id: folderId.nullable(), name: z.string() })
const FolderItemSchema = z.union([
  z.object({ kind: z.literal('folder'), folder_id: folderId, name: z.string() }),
  z.object({ kind: z.literal('track'), track: TrackSchema }),
  z.object({ kind: z.string().refine(kind => kind !== 'folder' && kind !== 'track') }).transform(() => null),
])

export const FolderPageSchema = pageSchema(FolderItemSchema).extend({
  library_id: z.string().min(1).optional(),
  breadcrumbs: z.array(BreadcrumbSchema).min(1),
  version: z.string().min(1),
  folder_count: z.number().int().nonnegative(),
})
