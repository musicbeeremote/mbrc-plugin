// V6 op catalog for the Direct panel (selected when Protocol = 6).
//
// V6 is the strict clean-slate protocol (MBRCIP-0003 / issue #118): a JSON
// envelope `{id, kind:"request", op, data}`, newline-framed, with typed
// `kind:"response"` replies. Unlike the legacy `{context,data}` catalog, entries
// here are ops; the composer template carries `kind`/`op`/`data`, and the store
// injects a per-connection `id` at send time.
//
// The `handshake` op is sent automatically by the backend on connect (a second one
// is a protocol error), so it is not a manual entry. On a fresh V6 connection the
// store also replays `V6_INIT_OPS` (see below) to mirror a real client's warm-up.

export interface V6CommandDef {
  op: string;
  label: string;
  /** Envelope template WITHOUT `id` - the store injects the correlation id. */
  template: string;
  hint: string;
}

export interface V6CommandGroup {
  name: string;
  commands: V6CommandDef[];
}

function v6cmd(op: string, label: string, data: unknown, hint: string): V6CommandDef {
  return { op, label, template: JSON.stringify({ kind: "request", op, data }), hint };
}

export const V6_COMMAND_CATALOG: V6CommandGroup[] = [
  {
    name: "Spine",
    commands: [
      v6cmd("ping", "Ping (echo)", {}, "any object - echoed back in the response's data"),
    ],
  },
  {
    name: "System",
    commands: [
      v6cmd("system_info", "System info", {}, "no data · returns { plugin_version, protocol_version }"),
    ],
  },
  {
    name: "Library",
    commands: [
      v6cmd("library_genres", "Browse genres", { offset: 0, limit: 100 }, "{ offset?, limit? }"),
      v6cmd("library_artists", "Browse artists", { offset: 0, limit: 100 }, "{ offset?, limit?, album_artists?, genre? } · genre filters"),
      v6cmd("library_albums", "Browse albums", { offset: 0, limit: 100 }, "{ offset?, limit?, artist? } · artist filters · items carry cover_hash"),
      v6cmd("library_tracks", "Browse tracks", { offset: 0, limit: 100 }, "{ offset?, limit?, album? } · album filters · canonical typed tracks"),
      v6cmd("library_folder", "Browse folders", { offset: 0, limit: 100 }, "{ folder_id?, version?, offset?, limit? }"),
      v6cmd("library_folder_queue", "Queue folder", { folder_id: "", version: "", scope: "direct", mode: "last" }, "{ folder_id, version, scope, mode, play? }"),
      v6cmd("library_radio", "Radio stations", { offset: 0, limit: 50 }, "{ offset?, limit? }"),
      v6cmd("library_play_all", "Play all", { shuffled: false }, "{ shuffled? }"),
    ],
  },
  {
    name: "Playlist",
    commands: [
      v6cmd("playlist_list", "List playlists", { offset: 0, limit: 100 }, "{ offset?, limit? }"),
      v6cmd("playlist_play", "Play playlist", { playlist_id: "" }, "{ playlist_id } · from playlist_list"),
      v6cmd("playlist_tracks", "Playlist tracks", { playlist_id: "", offset: 0, limit: 100 }, "{ playlist_id, offset?, limit?, query?, query_field?, totals? }"),
      v6cmd("playlist_create", "Create playlist", { name: "New Playlist", srcs: [] }, "{ name, folder?, srcs | scope | now_playing? }"),
      v6cmd("playlist_delete", "Delete playlist", { playlist_id: "" }, "{ playlist_id }"),
      v6cmd("playlist_add_tracks", "Add tracks", { playlist_id: "", srcs: [] }, "{ playlist_id, srcs | genre/artist/album/query | now_playing, version? }"),
      v6cmd("playlist_remove_tracks", "Remove tracks", { playlist_id: "", orders: [0], version: "" }, "{ playlist_id, orders: number[], version }"),
      v6cmd("playlist_move_tracks", "Move tracks", { playlist_id: "", orders: [0], to: 1, version: "" }, "{ playlist_id, orders: number[], to, version }"),
      v6cmd("playlist_set_tracks", "Replace tracks", { playlist_id: "", srcs: [] }, "{ playlist_id, srcs | scope | now_playing, version? }"),
    ],
  },
  {
    name: "Track",
    commands: [
      v6cmd("track_get", "Get track by path", { src: "C:\\Music\\song.mp3" }, "{ src } · returns the canonical typed track"),
      v6cmd("cover_get", "Get cover by hash", { hash: "", client_hash: "" }, "{ hash, client_hash? } · base64 image or not_modified"),
    ],
  },
  {
    name: "Now Playing",
    commands: [
      v6cmd("now_playing_state", "State", {}, "current track (canonical) + position + lfm_status"),
      v6cmd("now_playing_details", "Extended details", {}, "publisher/composer/counts/format/..."),
      v6cmd("now_playing_position", "Position", {}, "{ position_ms, duration_ms }"),
      v6cmd("now_playing_lyrics", "Lyrics", {}, "structured { type, lines:[{text, at_ms?}] } (#113)"),
      v6cmd("now_playing_seek", "Seek", { position_ms: 30000 }, "{ position_ms }"),
      v6cmd("now_playing_set_rating", "Set rating", { src: "<track.src>", rating: 4 }, "{ src, rating: 0-5 | null }"),
      v6cmd("now_playing_set_lfm", "Set last.fm", { src: "<track.src>", lfm_status: "love" }, '{ src, lfm_status: "normal"|"love"|"ban" }'),
      v6cmd("now_playing_tags", "Tags", { keys: ["genre", "custom1"] }, "{ keys? } · { src, tags: { key: string | string[] } }"),
      v6cmd("now_playing_set_tag", "Edit tag", { src: "", key: "genre", value: ["Rock"] }, "{ src, key, value: string | string[] } · stale_track when src is no longer playing"),
      v6cmd("tag_fields", "Tag fields", {}, "{ fields: [{ key, name, multi_value }] }"),
      v6cmd("tag_values", "Tag values", { key: "genre" }, "{ key } · { key, values: [{ value, count }] }"),
      v6cmd("now_playing_list", "Queue (list)", { offset: 0, limit: 100, up_next: false }, "{ offset?, limit?, up_next? } · up_next=true → shuffle play order (drops played); items carry order (mutation key) + position + play_position (-1 = played)"),
      v6cmd("now_playing_list_play", "Play list item", { order: 0, version: "" }, "{ order, version } · 0-based order"),
      v6cmd("now_playing_list_remove", "Remove list items", { orders: [0], version: "" }, "{ orders: number[], version }"),
      v6cmd("now_playing_list_move", "Move list item", { orders: [0], to: 1, version: "" }, "{ orders: number[], to, version } · the first lands at to"),
      v6cmd("now_playing_list_play_match", "Play first match", { query: "" }, "{ query } · plays the first queued match"),
      v6cmd("now_playing_queue", "Queue files", { srcs: ["file:///path.mp3"], mode: "next" }, '{ srcs, mode: "next"|"last"|"now"|"add_all", play? }'),
    ],
  },
  {
    name: "Player",
    commands: [
      v6cmd("player_play_pause", "Play / Pause", {}, "no data · play_state_changed event follows"),
      v6cmd("player_play", "Play", {}, "no data"),
      v6cmd("player_pause", "Pause", {}, "no data"),
      v6cmd("player_stop", "Stop", {}, "no data"),
      v6cmd("player_next", "Next track", {}, "no data"),
      v6cmd("player_previous", "Previous track", {}, "no data"),
      v6cmd("player_set_volume", "Set volume", { volume: 50 }, "{ volume: 0-100 }"),
      v6cmd("player_set_mute", "Set mute", { muted: true }, "{ muted: bool }"),
      v6cmd("player_set_shuffle", "Set shuffle", { shuffle: "shuffle" }, '{ shuffle: "off"|"shuffle"|"autodj" }'),
      v6cmd("player_set_repeat", "Set repeat", { repeat: "all" }, '{ repeat: "none"|"all"|"one" }'),
      v6cmd("player_set_scrobbling", "Set scrobbling", { scrobbling: true }, "{ scrobbling: bool }"),
      v6cmd("player_status", "Player status", {}, "no data · returns the full typed state"),
      v6cmd("player_output", "Output devices", {}, "no data · returns { active, devices }"),
      v6cmd("player_set_output", "Switch output", { device: "Speakers" }, "{ device: string }"),
    ],
  },
];

/**
 * The read ops a real client fires right after the handshake to warm its UI.
 * V4 clients send an `init` burst (`nowplayingtrack`/`nowplayingrating`/
 * `nowplayinglfmrating`/`playerstatus`/`nowplayinglyrics`/`pluginversion`/
 * `nowplayingposition`); V6 collapses those into these ops. All take empty data,
 * so the store can fire them without a per-op template. Order mirrors the trace:
 * plugin/protocol first, then transport state, then the now-playing snapshot.
 */
export const V6_INIT_OPS: readonly string[] = [
  "system_info",
  "player_status",
  "now_playing_state",
  "now_playing_position",
  "now_playing_lyrics",
];

/** Find the V6 catalog entry for a composed envelope's op, if any. */
export function findV6Command(json: string): V6CommandDef | undefined {
  let op: unknown;
  try {
    op = (JSON.parse(json) as { op?: unknown }).op;
  } catch {
    return undefined;
  }
  if (typeof op !== "string") return undefined;
  for (const g of V6_COMMAND_CATALOG) {
    const found = g.commands.find((c) => c.op === op);
    if (found) return found;
  }
  return undefined;
}
