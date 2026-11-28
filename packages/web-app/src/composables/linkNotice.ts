/** Where the socket to MusicBee stands, as the banner at the top shows it. */
export type LinkState = 'connected' | 'retrying' | 'lost'

export function linkState(connected: boolean, retrying: boolean): LinkState {
  if (connected) return 'connected'
  return retrying ? 'retrying' : 'lost'
}

/**
 * The message key to announce when the link changes to `next`, or null.
 *
 * Getting connected is news only after a loss was announced: the first connect
 * on page load would otherwise be read out on every visit.
 */
export function linkNotice(next: LinkState, lossAnnounced: boolean): string | null {
  if (next === 'retrying') return 'common.state.reconnecting'
  if (next === 'lost') return 'common.state.disconnected'
  return lossAnnounced ? 'common.state.reconnected' : null
}
