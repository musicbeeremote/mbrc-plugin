import { getCurrentScope, onScopeDispose, ref } from 'vue'
import type { Ref } from 'vue'

/** How long an armed button waits for its second press before it forgets the first. */
export const ARMED_MS = 4000

export interface ArmedAction {
  armed: Ref<boolean>
  /** Arms on the first press and answers `false`; answers `true` on the second, which should act. */
  press: () => boolean
  /** Forgets a first press, as when the thing it was aimed at goes away. */
  disarm: () => void
}

/**
 * A button that takes two presses, for an action nothing here can undo.
 *
 * The arming lapses on its own, so a button armed by a stray press is not
 * still waiting to fire minutes later.
 */
export function useArmedAction(onArm: () => void, ms = ARMED_MS): ArmedAction {
  const armed = ref(false)
  let lapse: ReturnType<typeof setTimeout> | undefined = undefined

  function disarm(): void {
    clearTimeout(lapse)
    armed.value = false
  }

  function press(): boolean {
    clearTimeout(lapse)
    if (armed.value) {
      armed.value = false
      return true
    }
    armed.value = true
    onArm()
    lapse = setTimeout(() => {
      armed.value = false
    }, ms)
    return false
  }

  if (getCurrentScope()) onScopeDispose(() => clearTimeout(lapse))
  return { armed, press, disarm }
}
