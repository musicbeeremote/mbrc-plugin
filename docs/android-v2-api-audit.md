# Android 2.0 API readiness

Audited plugin [5a3877b3](https://github.com/musicbeeremote/mbrc-plugin/tree/5a3877b3) and Android [776a7763](https://github.com/musicbeeremote/mbrc/tree/776a7763) against [plugin #365](https://github.com/musicbeeremote/mbrc-plugin/issues/365), the [Android baseline](https://github.com/musicbeeremote/mbrc/blob/776a7763/docs/v4-baseline.md) and [Android #456](https://github.com/musicbeeremote/mbrc/issues/456). The [protocol references](protocol.md) define the wire contract. This audit records findings and proposed release criteria.

## Decision

**Start the Android V6 adapter now. Keep automatic selection and the protocol freeze pending.** All 27 baseline workflows have a route through V6 or a client-side implementation. No new transport or wholesale API redesign is indicated. The strongest candidate for a plugin addition is guarded playback identity if Android must prevent a seek from landing on the next song. The indexed album fix now has regression coverage. Verify same-title albums on MusicBee during and after indexing before relying on server-side album actions.

### Findings that affect the release

| Priority and owner | Evidence and consequence | Decision or acceptance check |
|---|---|---|
| Before Android integration · Android | Target SDK 37. The app already requests local network access. The checked source and merged manifests did not opt into cleartext HTTP. The planned OkHttp HTTP/WS path uses a different transport from the legacy TCP client. | Exercise a release-like build on a trusted LAN before enabling credentials. Test permission denial, grant, HTTP, WS and image loads. Decide whether trusted-LAN operation is acceptable. If authenticated encrypted transport is mandatory, plan a separate plugin deployment change. |
| Before catalog sign-off · plugin | In the nine-track test library, two album rows with the same title, one with an empty artist, each reported `count: 1`. Both scoped track requests returned the same three tracks. Only one owner matched. The provider sets flat counts to one. The title lookup falls back to all owners when none match. | Complete indexes now count by title and effective owner. Browse and queue share that owner rule. Confirm the transition from host rows to indexed rows on MusicBee, including empty tags, guest credits, cover selection and two same-title records. |
| Before playback sign-off · Android and plugin | A queue version guards edits. A file source guards tag writes. Neither identifies a playing occurrence. A seek contains only milliseconds. A repeated file or a stream can advance between the final check and execution. | Test A → B → A, duplicate slots, late art and stream title changes. Drop obsolete reads. If atomic targeting is required, add an advertised playing revision echoed by state, dependent reads and a conditional seek, returning `stale_track` on mismatch. This is a proposal. |
| Before large-library sign-off · Android | HTTP-RPC caps the body at 2 MiB. WS allows 16 MiB per frame and 64 MiB per message. OkHttp 5.5.1 caps the outbound queue at 16 MiB including pending data. Oversize sends can close the socket. | Measure encoded UTF-8 bytes including the envelope, bound pending writes and check the send result. Never split replacement or replay an uncertain write. Use a scope only if ordering, exclusions and start match. If arbitrary larger selections are mandatory, design staged atomic submission. |
| Before compatibility sign-off · web | Injecting a new `play_state`, `shuffle` or `repeat` string into a valid `player_status` rejected the whole response. A new play state also failed the event schema. An extra field passed. | The web parser now accepts new mode strings and keeps outgoing commands constrained. Repeat the checks in the Android adapter. |
| Before rollout · Android | The server ID is an installation hint. Two libraries can use the same paths. Main supports pre-pair identity and zero ratings. The settings QR currently omits a redeemable code. | Scope profiles, tokens, pending results, databases and art by verified endpoint and session. Check a moved host, missing ID, duplicate responders, revoked pairing and a library switch mid-sync. Require confirmation and fresh pairing at a new address. Never silently try V4. |

Platform references for [local network access](https://developer.android.com/privacy-and-security/local-network-permission), [Android network security configuration](https://developer.android.com/privacy-and-security/security-config) and the [pinned OkHttp send queue](https://github.com/square/okhttp/blob/parent-5.5.1/okhttp/src/commonJvmAndroid/kotlin/okhttp3/internal/ws/RealWebSocket.kt#L419-L422). The existing Android permission path is in [MainActivity](https://github.com/musicbeeremote/mbrc/blob/776a7763/app/src/main/kotlin/com/kelsos/mbrc/ui/MainActivity.kt). The Android HTTP policy still needs an on-device test.

Relevant implementation paths include [album lookup](../packages/plugin/Providers/LibraryDataProvider.cs), [V6 scopes](../packages/mbrc-core/src/server/commands_v6/library.rs), [playing state and seek](../packages/mbrc-core/src/server/commands_v6/nowplaying.rs), [artwork](../packages/mbrc-core/src/web/cover.rs), [QR construction](../packages/mbrc-core/src/connect_link.rs), [web enums](../packages/web-app/src/api/types.ts) and [response parsing](../packages/web-app/src/api/parse.ts).

## Android baseline

Rows follow [Android #451](https://github.com/musicbeeremote/mbrc/issues/451). Each describes the implementation path and a check for the shared device suite. Mapping an operation does not certify playback on a phone.

| Workflow | V6 route | Check before rollout |
|---|---|---|
| Discovery and verification | UDP, mDNS, QR or manual address → anonymous `GET /api/pair/status` | Verify each candidate, deduplicate results, handle sender fallback and wrong server first. No V4 probe. |
| Connection and initialization | Optional HTTP pairing → authenticated WS upgrade → handshake with ID 0 | Install event handlers before reads. Reconcile events that race snapshots. Rebuild on reconnect. No `init` request. |
| Plugin version | `system_info` | Display the build separately from protocol version. |
| Keepalive | V6 `ping` on the event socket | Honor `ping_interval_secs` during HTTP sync. Exercise missing pong, Wi-Fi resume and deliberate shutdown. |
| Errors and permissions | HTTP status, V6 error code and permissions | Separate pairing, invalid installation token, role refusal, unknown operation and temporary unavailability. Observe role changes. |
| Player state | `player_status`, `play_state_changed` | Separate disconnected, unknown and stopped. Reconcile Media3, widgets and notifications. |
| Transport | Explicit play, pause, stop or single toggle | Never replay an ambiguous toggle. |
| Next and previous | `player_next`, `player_previous` | Advance the local generation even for the same source. |
| Volume and mute | Absolute setters and value events | Serialize rapid taps. Verify 40 → 45 → 50 → 45 and muted up/down behavior. Recheck both properties. |
| Shuffle and repeat | Explicit setters, events and status | Track the requested target while AutoDJ settles. Preserve the Android cycle. |
| Scrobbling | `player_set_scrobbling` | Surface missing-account refusal separately from connectivity. |
| Outputs | `player_output`, `player_set_output` | Refresh names on opening and after switching. Handle empty or vanished outputs. |
| Current track | `now_playing_changed` → `now_playing_state` with `include_list_order` | Accept nulls and stream metadata changes. Check the slot against the current list. |
| Position and seek | `now_playing_position`, `now_playing_seek` | Use milliseconds and monotonic interpolation while playing. Poll while visible and on resume. Disable duration-based seek for unknown length. |
| Details | State track plus `now_playing_details` | Preserve null versus zero. Reject a response after the selection changes. |
| Lyrics | `now_playing_lyrics` plus readiness marker | Cover none, plain and timed lines, including late arrivals. |
| Current cover | State hash, cover change marker, HTTP image routes | The large image endpoint reads the current file. Its query key cannot guard an occurrence. Discard a late result. |
| Track rating | `now_playing_set_rating` plus source | Test null → 0 → 0.5 → 3.5 → 5 → null through restart and sync. Check locale and commit failure. |
| Last.fm | `now_playing_set_lfm` plus source | Test normal, love and ban independently of stars. Refresh after edits and resume. |
| Queue listing and changes | `now_playing_list` with `up_next: false` | Use one version across pages. Search locally. `play_match` starts playback. Treat play rank as transient. |
| Play, move and remove | Versioned list commands | Carry absolute `order` through filtering. Test duplicate sources, both drag directions, stale and uncertain edits. |
| Queue selection | `now_playing_queue` with ordered `srcs` and optional `play` | Preserve duplicates. A named start cannot pick a later occurrence of the same source. A guest may append one track per request. |
| Offline catalog | `library_changes` and paged browse | Stage pages until the last cursor. Abandon invalid continuations. Isolate old data on resync. Model many-to-many credits and genres locally. |
| Album art | `cover_hash`, `GET /api/cover/{hash}` | Coalesce requests. Re-read visible rows on cache changes because art alone does not advance sync. |
| Play all | `library_play_all` with explicit `shuffled` | Check banned tracks and queue refresh. Explicit source lists and library scopes have different exclusions. |
| Playlist list and play | `playlist_list`, `playlist_play` | Use server-scoped opaque IDs. Exercise duplicate names and queue replacement. |
| Radio | `library_radio` → one-source queue replacement | Check delayed metadata and art, unknown duration and absence of writable tags. |

The Android [track model](https://github.com/musicbeeremote/mbrc/blob/776a7763/core/data/src/main/kotlin/com/kelsos/mbrc/core/data/library/track/Track.kt) currently has a unique source index and scalar artist and genre fields. The [queue handler](https://github.com/musicbeeremote/mbrc/blob/776a7763/feature/library/src/main/kotlin/com/kelsos/mbrc/feature/library/queue/QueueHandler.kt) builds explicit ordered selections. Keep the offline model independent of V4 display strings. Store the last complete cursor with the matching database and publish a rebuilt snapshot atomically. Do not send queued paths from a previously selected server.

## Beyond baseline parity

| Area | Available today | Remaining boundary |
|---|---|---|
| Tags and copy/paste | Field metadata, labels, suggestions, typed values and read-back | Use `src`, preserve multivalue fields, and revalidate the destination per write. A sequence of edits is not a transaction. |
| Sorting and images | Album year, original year, artist/year and import-date ordering, track ratings, credits, image hashes and attribution | Album import order is available without a returned album timestamp. Derive dates from synced tracks if needed. No general release-type sort. |
| Queue and playlists | Totals, batch moves/removals, clear, filtered playlist reads and edits | Queue runtime differs from time remaining. No authoritative active-playlist identity. Keep a last-requested indicator distinct. |
| Folders and virtual tracks | Folder navigation and scoped queueing | Use server-provided folder handles. Do not parse paths. Shared-source CUE identity remains deferred under [#87](https://github.com/musicbeeremote/mbrc-plugin/issues/87). |
| Podcasts and media | Subscriptions, episode selection, audiobooks, video and inbox browsing and queueing | Refresh before acting on positional episode indices. Prove real host behavior with populated categories. |
| Party Mode and timers | Role permissions, one-track guest append, stop-after-current and auto-shutdown | Check device-specific `power_allowed` separately. Timer events omit this flag. The access policy can change. |

## Contract coverage

The [TCP and WebSocket catalog](../packages/mbrc-core/src/server/commands_v6/mod.rs) advertises 70 operation names, 20 event names and no optional feature flags. The socket list includes `pair` on WebSocket even though that operation is refused there. HTTP-RPC exposes 67 operations. Its [router](../packages/mbrc-core/src/web/router.rs) also supplies capabilities, pairing status, code redemption, two image routes, the WebSocket upgrade and SSE. SSE carries events without a command channel or replay cursor. Refresh after reconnect.

Every operation has a successful [V6 fixture](../packages/mbrc-core/tests/golden/v6). The session suite runs over loopback TCP with a temporary library. It substitutes stable values for credentials, cursors and installation-specific identifiers. The cover case verifies a cache hit and the timer write cancels an inactive timer. Neither proves image transfer or power actions.

| Area | Successful operations |
|---|---|
| Session | `handshake`, `ping`, `pair` |
| System | `system_info`, `system_auto_shutdown`, `system_set_auto_shutdown` |
| Player | `player_play`, `player_pause`, `player_play_pause`, `player_stop`, `player_next`, `player_previous`, `player_set_volume`, `player_set_mute`, `player_set_shuffle`, `player_set_repeat`, `player_set_scrobbling`, `player_set_stop_after_current`, `player_status`, `player_output`, `player_set_output` |
| Track and images | `track_get`, `cover_get` |
| Tags | `tag_fields`, `tag_values`, `now_playing_tags`, `now_playing_set_tag` |
| Queue | `now_playing_list`, `now_playing_list_play`, `now_playing_list_remove`, `now_playing_list_move`, `now_playing_list_clear`, `now_playing_list_play_match`, `now_playing_queue` |
| Playing item | `now_playing_state`, `now_playing_details`, `now_playing_position`, `now_playing_lyrics`, `now_playing_seek`, `now_playing_set_rating`, `now_playing_set_lfm` |
| Catalog and sync | `library_genres`, `library_artists`, `library_artist_images`, `library_albums`, `library_tracks`, `library_radio`, `library_play_all`, `library_queue`, `library_folder`, `library_folder_queue`, `library_changes` |
| Playlists | `playlist_list`, `playlist_play`, `playlist_tracks`, `playlist_create`, `playlist_delete`, `playlist_add_tracks`, `playlist_remove_tracks`, `playlist_move_tracks`, `playlist_set_tracks` |
| Podcasts | `podcast_subscriptions`, `podcast_subscription`, `podcast_episodes`, `podcast_episode`, `podcast_episode_play` |
| Other media | `media_sources`, `media_albums`, `media_tracks`, `media_queue` |

### Evidence and limits

- **Core** — 1,215 tests passed on Linux from an isolated archive of the audited plugin commit. The [transport tests](../packages/mbrc-core/tests/v6_transports.rs) exercise HTTP/WS/TCP parity, pairing, revocation on the next WS frame, roles, folders and duplicate queue replacement. The [web tests](../packages/mbrc-core/tests/web.rs) cover HTTP denial and SSE opening.
- **Legacy** — all 43 [dispatched contexts](../packages/mbrc-core/src/server/commands/mod.rs) appear in the [legacy reference](protocol-v4.md). The Android and iOS captures had 416 and 274 frames respectively. Both [replay tests](../packages/mbrc-core/tests/golden_replay.rs) passed. They check directional field and type coverage, excluding server ping. They cannot establish byte-for-byte equivalence for every response or live device compatibility.
- **V6** — [Golden checks](../packages/mbrc-core/tests/v6_golden.rs) now require successful responses for all 70 operations. All 20 error names and 20 events are documented. The web client adds three local notifications.
- **Web** — The [contract test](../packages/web-app/src/api/golden.test.ts) parses successful Rust fixtures for all 64 typed operations. See [web coverage](web-v6-coverage.md) for missing controls and browser alternatives.
- **VM** — the test desktop ran `b1d9a14d`, with identical Rust and provider code to the audited revision. Authentication and Party Mode were off. The read-only pass matched HTTP and WS catalogs, installation identity, application ping and the SSE greeting. All 42 HTTP operation reads in the positive probe succeeded. The 35 with corresponding web schemas passed validation. The other seven were sync pages and cursor checks. The nine-track snapshot matched paged sync at two items per page, the follow-up delta was empty and a rejected cursor returned `resync`. Additional negative probes confirmed the documented sort validation and album fallback. No live mutation, credential change or new import was performed in this audit.
- **Not established** — the library lacked cover hashes and distinct album dates or years. This run cannot certify positive image delivery, chronological order, playback transitions, writes, populated podcasts, long-running stability or device behavior. A scripted WS client identifying as Android is not the Android app.

## Reproducing the checks

1. From the audited plugin tree run `cargo test --locked -p mbrc-core`. Run `pnpm test` in `packages/web-app` with the locked dependencies. These suites do not require a live MusicBee instance.
2. Read the capability list from the response in `tests/golden/v6/handshake.jsonl` under `packages/mbrc-core`. For each JSONL case in that directory, decode both the request and response strings. Group by request operation, distinguish errors from successes, and validate successful response data against the corresponding `OpResponseSchemas` entry where present. Inject a new field and then one unknown enum value at a time into a valid status. Validate the matching event separately.
3. On a disposable server, compare HTTP capabilities with the WS handshake, excluding the three session operations from HTTP. Check an application ping and the first SSE comment. Read the catalog, queue, current state and sync pages. Compare the full set of sources with a completed sync, then request the next delta and a deliberately unrecognized cursor. Keep credentials and library content out of test reports.
4. To check album resolution, compare each album row with `library_tracks` using its exact title and artist. Compare owner, track count and source membership. Repeat with an omitted artist, empty artist and nonexistent artist. Use the same names under different owners. No playback is needed for these comparisons.

## Release sequence

1. Start [#457](https://github.com/musicbeeremote/mbrc/issues/457) with read-only observation, reconnect and the Android network-policy check. Pin the selected transport. Compare the same session scenarios with V4.
2. Verify indexed albums on MusicBee and unknown modes on Android. Decide whether strict occurrence targeting or very large explicit replacement is a release requirement. Document any optional additions before freezing.
3. Run [#458](https://github.com/musicbeeremote/mbrc/issues/458), [#459](https://github.com/musicbeeremote/mbrc/issues/459) and [#460](https://github.com/musicbeeremote/mbrc/issues/460) against two isolated installations and a large seeded library. Include protected and restricted profiles, duplicate paths across servers, interrupted sync and rollback.
4. Record the [#461](https://github.com/musicbeeremote/mbrc/issues/461) matrix on minimum and current Android versions with plugin 1.5.0 V4 and the candidate forced to V4 and V6. Run legacy iOS smoke checks or explicitly record unavailability. Keep [#365](https://github.com/musicbeeremote/mbrc-plugin/issues/365) open until evidence and decisions are recorded.
