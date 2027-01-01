import { RepeatMode, ShuffleMode } from '../api/types'

const SHUFFLE_CYCLE: Record<ShuffleMode, ShuffleMode> = {
  [ShuffleMode.Off]: ShuffleMode.Shuffle,
  [ShuffleMode.Shuffle]: ShuffleMode.AutoDj,
  [ShuffleMode.AutoDj]: ShuffleMode.Off,
}

export function nextShuffle(mode: ShuffleMode): ShuffleMode {
  return SHUFFLE_CYCLE[mode]
}

const REPEAT_CYCLE: Record<RepeatMode, RepeatMode> = {
  [RepeatMode.None]: RepeatMode.All,
  [RepeatMode.All]: RepeatMode.One,
  [RepeatMode.One]: RepeatMode.None,
}

export function nextRepeat(mode: RepeatMode): RepeatMode {
  return REPEAT_CYCLE[mode]
}
