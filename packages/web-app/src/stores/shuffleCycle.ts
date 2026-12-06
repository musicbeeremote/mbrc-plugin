import { ShuffleMode } from '../api/types'

/**
 * off -> shuffle -> autodj -> off, the order MusicBee's own button cycles in.
 *
 * Auto-DJ is a shuffle mode rather than a separate toggle: it keeps feeding the
 * queue from the library instead of only reordering what is in it.
 */
const SHUFFLE_CYCLE: Record<ShuffleMode, ShuffleMode> = {
  [ShuffleMode.Off]: ShuffleMode.Shuffle,
  [ShuffleMode.Shuffle]: ShuffleMode.AutoDj,
  [ShuffleMode.AutoDj]: ShuffleMode.Off,
}

/** The mode the shuffle button moves to from `mode`. */
export function nextShuffle(mode: ShuffleMode): ShuffleMode {
  return SHUFFLE_CYCLE[mode]
}
