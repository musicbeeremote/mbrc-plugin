import { z } from 'zod/mini'

export const artistImageFields = {
  image_hash: z.optional(z.string()),
  image_source: z.optional(z.string()),
  image_credit: z.optional(z.object({
    author: z.string(),
    license: z.string(),
    license_url: z.string(),
    page_url: z.string(),
  })),
}

/** One credited name on a track. List pages leave out performers. */
export const CreditSchema = z.object({
  name: z.string(),
  role: z.string(),
  ...artistImageFields,
  /** A performer's instrument or part. */
  detail: z.optional(z.string()),
})
export type Credit = z.infer<typeof CreditSchema>

/**
 * Who is on a track. A row shows `artist_display`, the user's own text;
 * `artist` names each artist and guest to browse by.
 */
export const peopleFields = {
  artist: z.array(z.string()),
  artist_display: z.string(),
  artist_credits: z.array(CreditSchema),
  composer: z.array(z.string()),
}

export type ArtistImage = Pick<Credit, 'image_hash' | 'image_credit' | 'image_source'>

export function commonsPage(page: string | undefined): string | undefined {
  if (!page?.startsWith('https://commons.wikimedia.org/wiki/File:')) return undefined
  const url = new URL(page)
  if (url.origin !== 'https://commons.wikimedia.org' || url.username || url.password) return undefined
  return url.pathname.startsWith('/wiki/File:') ? url.href : undefined
}
