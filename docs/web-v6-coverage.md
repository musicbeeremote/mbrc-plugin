# Web client V6 coverage

The [V6 catalog](protocol-v6.md) advertises 70 operations. The [web request map](../packages/web-app/src/api/ops.ts) and [response schemas](../packages/web-app/src/api/responses.ts) cover 64. Of those, 59 have production call sites. Three session operations live outside the map, and the browser reads images over HTTP. Two operations lack web implementations and five have schemas without callers. All 20 advertised events have handlers. These counts describe code paths. They cannot establish runtime delivery or complete UI coverage.

## Track details and artist photos

Open **Track details** from a track menu in Library, Folders, Playlists or Media, or use the information button on a queue row. The [inspector](../packages/web-app/src/stores/inspector.ts) reads `track_get` for the selected source. It ignores late replies after dismissal or another selection. Playback continues independently. When a file is outside the library, MusicBee may return no details. The panel offers a retry.

Open **Artist photo** from the artist row menu when a picture is available. The [image store](../packages/web-app/src/stores/artistImages.ts) keeps the photo hash, source and credit together. The [attribution component](../packages/web-app/src/components/ImageAttribution.vue) also shows credits for performer images in the track panel. It links to HTTPS Wikimedia Commons file pages when provided. Older servers may omit attribution.

## What users cannot do yet

| Priority | Feature | Current behavior and implementation path |
|---|---|---|
| Next | Replace a playlist in one operation | `playlist_set_tracks` has a schema. The [playlist store](../packages/web-app/src/stores/playlist.ts) supports creation, append, reorder, remove and delete. Replacement needs a clear confirmation with the destination and current version. Reload on conflict and never retry a write automatically. |
| Next | Shuffle folders or other media | `library_folder_queue` accepts `shuffled` but the folder action omits it. The media store has the option but the view does not offer it. Keep chapter order by default. Media album and track requests also lack user-facing search and sorting controls. |
| Optional | Play the first matching queue entry immediately | `now_playing_list_play_match` is absent from the request map. [Queue search](../packages/web-app/src/views/QueueView.vue) loads the queue and lets users select a versioned row. Server matching suits a separate first-match command. It cannot replace choosing a specific duplicate. |
| Optional | Browse an offline catalog | `library_changes` has no caller or schema. The web client pages the live catalog and refreshes on events. A persistent mirror would need per-installation storage, cursor recovery, deletion handling and sign-out cleanup. The browser does not need this for remote control. |

## Existing alternatives and partial support

- `player_play` and `player_pause` have schemas. The controls and keyboard use `player_play_pause`. Explicit commands would matter for separate play and pause media keys.
- `podcast_subscription` and `podcast_episode` have schemas. [Podcast browsing](../packages/web-app/src/stores/podcast.ts) reads pages instead. A single-item refresh could support deeper links. Refresh before relying on an episode index that may have moved.
- [Handshake and ping](../packages/web-app/src/api/client.ts) use the WebSocket session. [Pairing](../packages/web-app/src/views/PairingView.vue) uses HTTP because native `pair` is refused on WebSocket. The browser uses [HTTP image URLs](../packages/web-app/src/api/display.ts) in place of `cover_get`.
- The playlist append flow omits the optional version. Positional edits carry a version. The library uses the change event as an invalidation signal even when the server includes a cursor.

## Architecture and interface

Keep wire validation in the API layer, playback transitions in the store and labels and accessibility in the view. The current changes share mode transitions, constrain playlist sources to one form and keep unknown modes out of commands. The [contract test](../packages/web-app/src/api/golden.test.ts) parses successful Rust fixtures and checks every typed operation. It complements store and browser tests because a schema alone can pass without a control.

The tablet navigation rail uses stacked icons and labels to leave more room for the queue. The transport controls share one row, with ratings and track actions grouped separately. The phone retains its mini-player and the desktop retains its playback pane.

Chromium checks use synthetic data at 390, 820 and 1366 pixels. They exercise track inspection from five views, artist photos, attribution links, zero ratings, Escape dismissal and panel overflow. They do not establish live MusicBee behavior or actual artwork delivery.
