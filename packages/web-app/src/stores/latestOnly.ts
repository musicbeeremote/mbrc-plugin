/**
 * Wraps a read so that only the reply to the latest call is applied.
 *
 * A burst of track changes starts several reads of the same thing, and one that
 * answers late must not put the previous track's state back on screen.
 */
export function latestOnly<T>(
  read: () => Promise<T>,
  apply: (value: T) => void,
): () => Promise<void> {
  let latest = 0
  return async () => {
    latest += 1
    const mine = latest
    const value = await read()
    if (mine === latest) apply(value)
  }
}
