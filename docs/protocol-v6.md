# MusicBee Remote Protocol - V6

V6 is the **clean-slate** MusicBee Remote protocol (MBRCIP-0003 /
[#118](https://github.com/musicbeeremote/mbrc-plugin/issues/118)). It runs in parallel with
the frozen legacy [V4/V5 protocol](protocol-v4.md) on the same TCP port (default 3000); the
server routes each connection by the shape of its first frame.

Unlike V4/V5 (whose quirks are preserved byte-for-byte and never changed), V6 is what new
client work should target.

- **Status:** the contract is fixed from plugin 2.0.0. It grows only by the additions the
  [compatibility rules](#compatibility-rules) allow, and every server says what it offers in
  the handshake `capabilities`.
- **Design goals:** a strict, uniform envelope; string enums (not magic ints); typed numeric
  fields; correlation ids; out-of-order responses; best-effort events; capability negotiation.

## Framing

Raw TCP uses newline-delimited (`\n`) JSON with one complete JSON object per
line. The server routes by first-frame keys. WebSocket uses one JSON envelope
per text message. HTTP-RPC and SSE use the [transport rules](#transports).

## Envelope

Every frame is a JSON object with a `kind`:

| `kind` | Direction | Shape |
|--------|-----------|-------|
| `request` | client -> server | `{"id":N,"kind":"request","op":"<op>","data":{...}}` |
| `response` | server -> client | `{"id":N,"kind":"response","data":{...}}` **or** `{"id":N,"kind":"response","error":{"code":"..","message":".."}}` |
| `event` | server -> client | `{"kind":"event","event":"<name>","data":{...}}` (no `id`) |

Rules:

- **`id`** is a client-chosen correlation id echoed on the matching response. It is *not* a
  sequence number: responses may arrive out of order, and the client correlates by `id`.
  - It is an integer from 1 to 2^53 - 1, the largest a JavaScript number holds exactly.
    Anything else is `invalid_field` with `field: "id"`.
  - **`0` is the handshake's and nothing else's.** A handshake with another id is refused
    and closed. Any other request with `id:0` is `invalid_field`. So a reply with `id:0`
    always answers the handshake.
  - Its scope is one connection. Do not reuse an id while its request is outstanding.
  - A frame the server could not read an id from is answered with **`"id":null`**. Such an
    error answers no request: log it, and do not fail a pending call with it.
- A response carries **exactly one** of `data` or `error`.
- A structurally invalid frame (bad `kind`, missing `op`, not an object) gets a typed error.
  Unknown keys are ignored, see [Compatibility rules](#compatibility-rules).
- Events have **no `id`** and are best-effort broadcasts to subscribed connections.

## Compatibility rules

V6 changes only by addition, so a client built today keeps working against every later
server. That holds only if the client tolerates what it has not seen yet:

**A client MUST:**

- **ignore unknown keys** at every level: in `data`, in nested objects, in track and list
  items, in `error`, in `capabilities` and in `permissions`.
- **ignore a frame whose `kind` it does not know**.
- **ignore an event it does not know** (see [Events](#events)).
- **accept an enum value it does not know** in a response or event, and show it as unknown
  rather than fail the whole reply. A `play_state` it cannot read is best shown as stopped.
- **treat an error `code` it does not know** as a failure of that one request, with no
  retry. It is never a reason to drop the connection.
- **treat a capability, `features` name or Party Mode capability it does not know** as
  absent, or as gating nothing.
- **drop its sync cursor and sync again from the start** when `library_changes` sends a
  `change` it does not know. Skipping the item would silently leave its copy wrong.

A JSON decoder that refuses unknown keys by default (kotlinx.serialization, for one) has to be
told not to.

**What the server promises:**

- **Additions need no version bump:** a new op, event, key, enum value, error code or
  `features` name. A client learns of a new op or event from `capabilities`.
- **A name keeps its meaning.** A key, value or code is never reused for something else,
  and a field's type never changes. A change that cannot be made by addition is V7.
- **A request that was valid stays valid** and means the same. The server may accept more
  than it did, never less.
- **An event that can fire often** (more than about once a second) is added opt-in: it
  reaches only a client that asks for it, through a key added with it.
- **`features`**, in `capabilities`, names optional behaviours beyond the op catalog. It is
  `[]` in this revision, and its absence means the same.

## Transports

The same port (default 3000) serves all four transports. TCP and WebSocket
use request envelopes. HTTP-RPC sends the operation data directly. SSE
carries events only. Session setup and pairing differ by transport.

The server tells them apart by peeking at the first four bytes of a connection. A
frame that begins `GET `, `POST`, `HEAD`, `PUT `, `DELE`, `OPTI` or `PATC` is HTTP;
anything else is parsed as a JSON first frame and routed to V4/V5 or V6 by its shape.
The peek happens inside the un-handshaked window, and its clock starts before the
sniff, so a client that connects and says nothing is reaped exactly as it would have
been without it.

### 1. TCP socket (the native transport)

Connect to the port, send the [handshake](#handshake), then send request frames and
read response and event frames as [newline-delimited JSON](#framing). It and the
[WebSocket](#3-websocket---get-ws) are the transports that hold session state, so
both require `handshake` and support `ping`. Only raw TCP accepts `pair`.
Events arrive unsolicited on the same socket unless the handshake asked for
`no_broadcast`.

### 2. HTTP-RPC - `POST /api/v6/{op}`

The request body is the op's `data`, and the response body is the response `data`.
No envelope: there is no `id` to correlate because the answer is the response to
this request, and no `kind` because HTTP already says which is which.

```
POST /api/v6/library_tracks
Content-Type: application/json

{"album": "Panic", "limit": 2}

200 OK
{"total": 14, "offset": 0, "items": [ ... ]}
```

`Content-Type: application/json` is required on every call, including one with an
empty body, which means `{}`. Anything else is 415 with `malformed_frame`: the header
is what makes a browser ask before sending a request from another site.

When the client accepts gzip, large successful pages from `library_albums`,
`library_artists`, `library_genres`, `library_tracks` and `now_playing_list` may
carry `Content-Encoding: gzip`. HTTP clients should decode the content before
parsing JSON. Socket frames are unchanged.

A failure carries the same V6 error object, with a status chosen to match its code so
a browser, a proxy and `curl` all read it correctly:

| Error code | Status |
|---|---|
| `malformed_frame`, `missing_field`, `invalid_field`, `unsupported_version` | 400 |
| `pairing_required`, `invalid_code`, `invalid_token` | 401 |
| `not_allowed`, `forbidden` | 403 |
| `unknown_op`, `not_found` | 404 |
| `stale_list`, `stale_track`, `precondition_failed`, `queue_uncertain` | 409 |
| `rate_limited` | 429, with `Retry-After` |
| `unavailable` | 503 |
| `internal_error` | 500 |

The table covers operation failures. HTTP-RPC also returns `malformed_frame`
with 413 for an oversized body or 415 for an unsupported content type.
`handshake_required` and `too_many_connections` happen only on a socket.

**`handshake`, `ping` and `pair` are not offered here.** The first two are meaningless
without a connection to hold their state, and a browser pairs through `POST /api/pair`;
asking for any of them is `unknown_op`.

`GET /api/v6/capabilities` returns the capability object the handshake carries, without
the three ops above, plus this caller's [`permissions`](#what-a-client-is-told), so an
HTTP-only client can discover the surface without a socket. The WebSocket handshake shares the TCP catalog.
Its `pair` entry is a TCP-only operation. Use HTTP pairing before upgrading.

### 3. WebSocket - `GET /ws`

An upgrade on the same port. Once open it is the socket transport: send the handshake,
then exchange JSON frames, one per text message. A binary message is ignored. It is
held to the same [keepalive](#keepalive-normative) as TCP. It is the transport a browser
uses when it can hold a connection, and the only one besides TCP that carries events
without polling. Unlike a TCP socket, it is not counted against the per-client cap, and
a second one from the same `client_id` does not replace the first.

A browser's `WebSocket` constructor cannot set a header, so its pairing token is the
cookie it sends by itself.

The server accepts up to 16 MiB per inbound WebSocket frame and 64 MiB per
reassembled message, including the UTF-8 envelope. Exceeding either limit
terminates the connection before dispatch without a V6 error reply. HTTP-RPC
separately limits the JSON body to 2 MiB (413, `malformed_frame`). Send an
ordered replacement as one `now_playing_queue` request, including duplicate
sources and the selected `play` source. WebSocket fragmentation preserves
one message. Splitting it into multiple writes changes the operation.

### 4. Server-sent events - `GET /api/events`

The broadcast half of the protocol for a client that cannot hold a socket. Each
message carries one event frame, in the same envelope the socket uses:

```
: open

data: {"kind":"event","event":"play_state_changed","data":{"play_state":"playing"}}

data: {"kind":"event","event":"volume_changed","data":{"volume":46}}
```

It needs no handshake: the stream is one-way, opening it is the whole subscription
and closing it is the whole goodbye. The opening `: open` comment exists because the
response head is not flushed until the body produces something, and a player that
changes nothing for an hour would otherwise look like a stream that never opened.

Paired with HTTP-RPC for commands, SSE gives a complete client without a socket. The
token is the cookie here too: `EventSource` cannot set a header either.

## Pairing and authentication

Pairing is off by default (`web_auth_required`). With it off, every client that can reach
the port is admitted, and nothing below is demanded of it. A client pairs once and holds one
**token**, which is the same credential on every transport.

**Ask first.** `GET /api/pair/status` answers
`{"auth_required":bool,"paired":bool,"party_mode":bool,"protocol_version":6,"server_id":"…"}`.
`paired` means this request presented a valid cookie or Bearer token, even
when authentication is optional. Anonymous access alone leaves it false.
The server omits `server_id` if it cannot persist its installation ID.
Older servers may omit both identity fields.
When `auth_required` is false, skip mandatory pairing. Keep optional pairing
available to obtain a Party Mode role.
`party_mode` tells the pairing screen where the user gets a code: with Party Mode off,
the Web remote page of MusicBee Remote's settings mints a host code; with it on, the
Party Mode window does, because that is where the code's role is picked.

**Native clients over HTTP and WebSocket.** Probe candidate addresses without
credentials. For a known installation, require the expected `server_id` and
protocol version before sending a code. Ignore mismatches even if they reply
first. If identity is missing, require manual endpoint selection and confirmation.
An advertised ID helps avoid mistakes but anyone can claim it. Use plaintext
pairing only on a trusted LAN. Never migrate credentials to a new endpoint
based on that ID alone. Require fresh pairing there until an authenticated
transport with a verified host binding is available.

Redeem via HTTP. Send `Authorization: Bearer <token>` on HTTP requests,
cover reads and the WebSocket upgrade. Check the handshake identity again
and retain the separate [client token](#client_token---telling-two-installs-with-the-same-id-apart)
for reconnects. Although the shared catalog lists `pair`, WebSocket sessions
reject it with `not_allowed`. To gain a role with optional authentication,
redeem a role code and replace the old socket with a newly authenticated one.
Apply `permissions_changed` immediately. On revocation discard the pairing
token and recheck status before reconnecting.

**Redeem a code.** The user reads a six-digit code out of MusicBee's Configure panel;
it lasts two minutes, and grants the [Party Mode role](#party-mode) it was made for.
`POST /api/pair` with `{"code":"123456","label":"Firefox"}` answers
`{"token":"...","role":"host"}` and sets the token as a cookie. Its body follows the
[HTTP-RPC rule](#2-http-rpc---post-apiv6op), `Content-Type: application/json` included, and
pairing errors use the V6 error object. The cookie looks like this:

```
Set-Cookie: mbrc_token=<token>; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000
```

A wrong or expired code is 401. A spent code is refused: redeeming is one-shot. Pairing
works whether or not `web_auth_required` is on: with it off, a browser pairs to gain a
Party Mode role rather than to get in at all.

#### Wrong codes

A code that grants Host is worth guessing, so wrong codes are limited, and browser pairing
and the V6 [`pair`](#pair) op share the count:

- **Per address:** three wrong codes are free. After that the address must wait 5 seconds,
  doubling with each further wrong code up to 5 minutes, and while it waits even the right
  code is refused without being looked at. The right code clears the address's count.
- **Per code:** the tenth wrong code from any mix of addresses voids the live code, and the
  panel says so. That bounds a guess at ten in a million per code.

A wrong, expired or spent code is 401 / `invalid_code`. A refusal while waiting is 429 /
`rate_limited`, with the wait in `retry_after_ms` (and `Retry-After`, in seconds, on HTTP).

A V6 app on raw TCP redeems a code with the [`pair`](#pair) op instead, and keeps the token
it answers with.

**Present it.** A token is accepted three ways, and never in a URL:

1. the `mbrc_token` cookie, which a browser sends by itself;
2. `Authorization: Bearer <token>`, for native HTTP requests and the WebSocket upgrade;
3. `token` in the [handshake](#handshake), on raw V6 TCP only.

The cookie is why a browser works at all under pairing. An `<img>`, a `WebSocket` and
an `EventSource` cannot set a header, and covers, the socket and the stream are
exactly the three things a page needs. `HttpOnly` also puts the token beyond any
script on the page, which `localStorage` never did.

Tokens do not expire and are stored **hashed**, so the file cannot be replayed as a
credential. Pairings outlive the process: a phone is paired once, not once per launch.
A paired client can be listed, renamed and unpaired individually from the Configure panel.

**What is guarded.** Under `web_auth_required`, `/api/v6/*`, `/api/cover/*`, `/ws` and
`/api/events` all answer 401 to an unpaired caller. `/` and `/api/pair*` stay open, so
the pairing screen can load and pair. An unpaired caller always sees the same shape:

```json
{"error": {"code": "pairing_required", "message": "pair this client first"}}
```

When pairing is required, a **raw V6 TCP client** can complete the handshake before pairing. Its reply
says `"pairing_required":true,"paired":false`, and until it pairs every op but `ping` and `pair`
answers `pairing_required`, and no events reach it. A client unpaired while connected is sent
`pairing_required` and closed on its next frame; a `token` the server no longer knows is simply
`"paired":false`, so discard it and pair again.

**V4 and V5 clients** have no way to pair, so with pairing on they connect unpaired by default
(`allow_unpaired_legacy_clients`), which leaves them what they could always do. Turned off, the
server closes such a connection on its first frame, says nothing on the wire for this policy, and lists it under the Configure panel's blocked connections.

**Three guards apply whether pairing is on or not**, because a page on any site can
reach this address through its visitor's browser, and an attacker who cannot pair can
still point a name they control at it:

- an **`Origin` check** - a request carrying an `Origin` must name the host and port it
  was sent to, or it is 403. `null` never matches. A request with no `Origin`, which is
  any native client, passes.

- a **Host allowlist** - IP literals, `localhost`, a single label (a dotless name
  cannot be delegated in the root, so nobody off this network can aim one here) and
  the suffixes reserved for private use. A router's invented suffix under a real gTLD
  is not admitted: `.box` is delegated, so a `fritz.box` is a name someone else can
  come to hold. A rejected Host is 421.
- a **CSP** admitting only this origin.

**A network path must be on a server the library already uses.** A `src`, `srcs`, `play`
or `playlist_id` naming a server (`\\server\share\...`, in any spelling) that no track in the
library, the queue, a media source or a playlist is on is `invalid_field`, on every transport
and in every role, because opening such a path could send the user's Windows credentials to
that server. A library on a NAS is unaffected.

## Party Mode

Party Mode lets the person running MusicBee hand the remote to a room full of guests
without handing over the whole player. **With it off, nothing changes**: every client may
do everything, and is told so. It is switched in MusicBee's Configure panel (and persisted
as `party_mode_enabled` in `core_settings.json`); no client op can switch it or change a
role, not even a host's.

### Roles and capabilities

Every client has a role. A client nobody assigned has the default role, **Guest**.

| Role | Capabilities |
|------|--------------|
| `host` | all of them |
| `dj` | `playback`, `queue_add`, `queue_insert`, `queue_replace`, `queue_edit`, `volume`, `modes` |
| `guest` | `queue_add`, limited to **one track per request** |
| `listener` | none |

Reads are allowed in every role. A read returns metadata or artwork (status, browsing, lists,
covers, lyrics) and changes nothing. An op that served a file's audio would not count as one.

| Capability | Ops |
|------------|-----|
| `playback` | `player_play`, `player_pause`, `player_play_pause`, `player_stop`, `player_next`, `player_previous`, `now_playing_seek`, `now_playing_list_play`, `now_playing_list_play_match` |
| `queue_add` | `now_playing_queue`, `library_queue`, `library_folder_queue`, `media_queue`, `podcast_episode_play` with mode `last` |
| `queue_insert` | the same five with mode `next` |
| `queue_replace` | the same five with mode `now` or `add_all`; `library_play_all`, `playlist_play` |
| `queue_edit` | `now_playing_list_remove`, `now_playing_list_move`, `now_playing_list_clear` |
| `volume` | `player_set_volume`, `player_set_mute` |
| `modes` | `player_set_shuffle`, `player_set_repeat`, `player_set_stop_after_current`, `player_set_scrobbling` |
| `library_edit` | `now_playing_set_rating`, `now_playing_set_lfm`, `now_playing_set_tag` |
| `playlist_edit` | `playlist_create`, `playlist_delete`, `playlist_add_tracks`, `playlist_remove_tracks`, `playlist_move_tracks`, `playlist_set_tracks` |
| `output` | `player_set_output` |

All five placement operations require `mode`. A missing mode is `missing_field`.
An unknown mode is `invalid_field`. The server parses placement before checking
the role against the requested action. A guest may queue exactly one track to the end:
`now_playing_queue` with `mode:"last"` and one path, or `podcast_episode_play` with
`mode:"last"`. `library_queue`, `library_folder_queue` and `media_queue` resolve their scope on
the server, so guests cannot use them.

A refused op answers `forbidden` (HTTP 403 on HTTP-RPC) with a message naming the capability
it needed, or the one-track limit:

```json
{"id":7,"kind":"response","error":{"code":"forbidden","message":"`player_next` needs the `playback` permission, which this client does not have"}}
```

### Who is who

The identity used for a role depends on the transport.

| Client | Known by | Gains a role by |
|--------|----------|-----------------|
| V6 app on raw TCP | its pairing token, presented at the handshake | the `pair` op |
| WebSocket, HTTP-RPC or SSE client | its pairing token | `POST /api/pair` |
| Android 1.6 (V4) | its plain-text `client_id` | the Configure panel; weaker trust, since anyone who reads the id off the network can claim it |
| iOS, Android 1.5 and older (V4) | nothing | cannot: always the default role |

A WebSocket is judged by the pairing token it presented when it upgraded, never by the
`client_id` its page makes up, so a browser that has just paired opens a new socket. Neither
`client_id` nor `client_token` ever holds a role.

### What a client is told

The handshake reply and `GET /api/v6/capabilities` carry the caller's `permissions`:

```json
"permissions": {"party_mode": true, "role": "guest", "allowed": ["queue_add"], "max_tracks_per_add": 1}
```

With Party Mode off it is `{"party_mode": false, "role": "host", "allowed": [<every capability>]}`.
`max_tracks_per_add` is present only for a role that has the limit. A client should draw
only what `allowed` permits, and treat a capability it does not recognize as gating nothing.

`permissions_changed` carries the same object, sent to a connection that takes events when
its own permissions change: Party Mode switched, or its role changed. A change to another
client's role sends nothing, and neither does a `pair`, whose reply already carries it.

### `pair`

On raw V6 TCP, redeem the six-digit code with `pair`. The code lasts two minutes.
The Party Mode dialog defaults to Guest. Changing the picker does not change
an outstanding code. Generate a replacement to grant a different role.

```json
→ {"id":3,"kind":"request","op":"pair","data":{"code":"123456"}}
← {"id":3,"kind":"response","data":{"role":"dj","token":"...","permissions":{...}}}
```

Store `token` for the confirmed endpoint and installation. Include it in later raw TCP handshakes there. It takes effect on
this connection at once, including the events a socket was held back from. It is also good on
HTTP as `Authorization: Bearer`, so the app can fetch `/api/cover/{hash}`. The device appears in
the panel under its `client_name`.

`pair` is answered whatever the caller's role, since pairing is how a guest stops being
one. A wrong or expired code, or an address that must wait (see
[wrong codes](#wrong-codes)), is `invalid_code` or `rate_limited`. On any WebSocket it is `not_allowed`. Pair through `POST /api/pair` and upgrade again. It is not offered over HTTP-RPC.

## Discovery

Both discovery channels are shared with the legacy protocol and documented in full under
[protocol-v4.md](protocol-v4.md#discovery). What matters for a V6 client is how to tell, before
connecting, whether a server speaks V6:

| channel | how to ask | answer |
|---|---|---|
| mDNS / DNS-SD | browse `_mbrc._tcp.local.` | TXT `protocol` includes `6` |
| UDP multicast (`239.1.5.10:45345`) | send `{"address":"<your ip>","protocol":true}` | reply carries `"protocol":"4,5,6"` |

Both are advisory, and both answer without opening a TCP connection. A server that predates V6
answers the UDP probe with no `protocol` key at all and advertises `4,5` over mDNS, so its
absence means V6 support is unconfirmed. A missing hint must never trigger an automatic downgrade of a saved V6 profile.

**Do not probe with a raw V6 TCP handshake.** A pre-V6 server parses a V6 handshake frame as JSON,
finds no `context`, and drops it *silently* while holding the socket open - so a TCP probe
cannot distinguish "does not speak V6" from "slow", and it spends a connection against a
server whose per-IP cap you may be approaching. Ask discovery instead.

## Handshake

The first frame must be the handshake, `id:0`:

```json
{"id":0,"kind":"request","op":"handshake","data":{"protocol_version":6,"client_id":"<uuid>","client_type":"android","no_broadcast":false}}
```

| Field | Required | Notes |
|-------|----------|-------|
| `protocol_version` | yes | must be exactly `6` |
| `client_id` | yes | non-empty string, at most 128 UTF-8 bytes; a **per-install UUID**, stable across relaunches |
| `client_token` | after the first | the token this server issued for that `client_id` - see below |
| `token` | raw TCP after pairing | the [pairing token](#pair). WebSocket uses the HTTP upgrade identity, ignoring this handshake field |
| `client_type` | yes | what kind of client this is: `android`, `ios`, `desktop`, `web` or `cli` today. Any non-blank string of at most 64 characters, with no control characters, is accepted, so a new kind of client needs no server update. It labels the device in logs and the Configure panel and changes nothing on the wire |
| `client_version` | no | non-blank version string with no control characters, at most 64 characters. Logged, so a report can say which build sent what |
| `no_broadcast` | no | `true` = a command-only / auxiliary socket that receives no events (default `false`) |
| `client_name` | no | what the device is called, for the Configure panel's device list ("Pixel 8"); trimmed and cut at 64 chars; a later handshake's name replaces it |

Success replies with the protocol version (`server_version`, distinct from the build in `system_info`), which server this is, its capability surface, and
what this client may do under [Party Mode](#what-a-client-is-told):

```json
{"id":0,"kind":"response","data":{"server_version":6,"server_id":"3f2b8c1e-9d4a-4b6f-8e2d-1a7c5b9e0f34","server_name":"LIVING-ROOM-PC","capabilities":{"ops":["handshake","ping","pair",...],"events":["play_state_changed",...]},"permissions":{"party_mode":false,"role":"host","allowed":[...]}}}
```

| Field | Notes |
|-------|-------|
| `server_id` | an opaque string, compared only for equality: a UUID generated once per plugin installation. Stable across MusicBee restarts, plugin updates and address changes; it changes only if the plugin's storage folder is deleted. **Key anything you cache per server on this, not on the address**: one machine can move to a new IP, and two machines can take turns at one. Optional: absent when the plugin has no storage folder or cannot read or write the id file, in which case fall back to the address |
| `server_name` | what to show the user: the machine name, the same one discovery reports |
| `capabilities` | `{"ops":[..],"events":[..],"features":[..]}`: what this server answers and sends. See [Compatibility rules](#compatibility-rules) |
| `ping_interval_secs` | how often this server expects a [ping](#keepalive-normative), in seconds |
| `pairing_required` | whether this server holds ops back until a client has paired |
| `paired` | whether this connection holds a pairing. Show the pairing screen when `pairing_required` is true and this is false |

The same `server_id` is in the mDNS TXT record, so a picker can merge one server seen on two
addresses before connecting.

The client should use `capabilities.ops` / `capabilities.events` to degrade gracefully rather
than assume an op exists. A validation failure replies with a typed error (echoing the
handshake's `id`) and closes the connection. A second handshake on an established connection is a protocol error
(`not_allowed`); any non-handshake op *before* the handshake is `handshake_required` + close.

### `client_token` - telling two installs with the same id apart

`client_id` is an identifier, not a credential. It exists so the server can tell one
installation from another: supersede that install's stale main connection, count it against
the per-client cap, label it in the log. Nothing is gated on it and nothing should be.

It only has to be *unique*. The case where it stops being unique is a **restored device
backup**: the clone carries the same persisted UUID, both installs claim it, and the two evict
each other's main connection in a loop. `client_token` is the tiebreaker that settles which of
them is the original. The server issues one on first contact and remembers it.

```json
// first handshake for an unseen client_id - no client_token sent
← {"id":0,"kind":"response","data":{"server_version":6,"capabilities":{...},
                                    "client_token":"a3f1…"}}

// every handshake after that
→ {"id":0,"kind":"request","op":"handshake",
   "data":{"protocol_version":6,"client_id":"<uuid>","client_type":"android","client_token":"a3f1…"}}
← {"id":0,"kind":"response","data":{"server_version":6,"capabilities":{...}}}
```

**What the client must do**

1. **Persist `client_token` alongside `client_id`, and persist whatever `client_token` any
   response carries** - not only the first. The server's store is bounded: an entry is dropped
   after 30 days unseen, or evicted once more than 200 are held (least-recently-seen first). A
   returning client whose record has aged out is simply unknown again, and is issued a fresh
   token to keep.
2. **Send it on every handshake once you have one.** A response without `client_token` means
   the server already knew you, which is the normal case.
3. **On `invalid_token`, generate a new `client_id`, discard the token, and handshake again.**
   The id you hold is already claimed by another installation - which, if you are a restored
   backup, is exactly true. A new id is a new installation identity, which is what you are. Do
   not retry the same id: it will be refused every time.

**`client_token` is not a credential.** Anyone who can reach the port can make up a new
`client_id` and be issued a token for it, so it proves only that you are the installation that
first claimed this id. It admits nothing and holds no role: that is the [pairing token](#pair).

## Error codes

Errors are `{"code":"<code>","message":"<human text>","field":"<name>"}`. The `code` is a
stable string enum, to which codes may be added (see
[Compatibility rules](#compatibility-rules)); the `message` is informational and may change. The optional `field` identifies an offending input, including envelope fields such as `id`.
Handle errors by code even when a validation error omits `field`.

The retry column describes when another attempt can make sense. For writes,
apply the [recovery rules](#requests-replies-and-events) first. Even an
`internal_error` can occur during read-back after a successful write.

| Code | Meaning | Retry |
|------|---------|-------|
| `malformed_frame` | not a JSON object / not a valid envelope | never: fix the request |
| `unsupported_version` | handshake `protocol_version` is not 6 | never |
| `missing_field` | a required `data` field is absent | never: fix the request |
| `invalid_field` | a field has the wrong type or an unaccepted value | never: fix the request |
| `unknown_op` | no such op on this transport | never |
| `handshake_required` | an op sent before the handshake; the socket closes | after a handshake, on a new connection |
| `pairing_required` | the server requires pairing and this client has not paired, or was unpaired | after [pairing](#pair) |
| `invalid_code` | a pairing code that is wrong, expired or already spent | with a new code from the user |
| `rate_limited` | too many wrong pairing codes from this address; `retry_after_ms` says how long to wait | after `retry_after_ms` |
| `invalid_token` | the `client_id` is held by an installation with a different `client_token` | with a new `client_id` |
| `not_allowed` | not permitted in this connection's state: a repeat handshake, or `pair` on a WebSocket | never on this connection |
| `too_many_connections` | this client already holds as many connections as the server allows; sent instead of the handshake acceptance, then the socket closes | after closing another connection |
| `forbidden` | Party Mode is on and this client's role does not allow the op, and the message names the capability it needs; or the device is not allowed to [close MusicBee, sleep or shut down](#auto-shutdown) the PC | never, until the role changes |
| `not_found` | the requested resource does not exist (e.g. an unknown cover hash) | never; re-read what points at it |
| `queue_uncertain` | MusicBee may have changed the queue or playback before the operation failed | refresh the queue, now-playing state and player status. Never replay the operation automatically |
| `stale_list` | the queue changed during a page read or a supplied queue or playlist `version` expired | after re-reading it |
| `stale_track` | the track changed during a `now_playing_state` read or a write named a previous track. No write was applied | after re-reading what plays |
| `precondition_failed` | something has to change first: no last.fm account for scrobbling, a playlist that cannot be edited, a file MusicBee will not write, or MusicBee declined the request | not as it is; show the message |
| `unavailable` | out of reach for now: the library index is being built, or the plugin cannot reach MusicBee | later, with backoff |
| `internal_error` | an unexpected host/plugin failure: MusicBee threw, or its answer could not be read | reads only, at most once |

`retry_after_ms` is present only on `rate_limited`. A code a client does not know is a failure
of that request with no retry.

## Enumerations

All enums are lowercase strings:

- **play_state**: `playing` \| `paused` \| `stopped`
- **shuffle**: `off` \| `shuffle` \| `autodj`
- **repeat**: `none` \| `all` \| `one`
- **lfm_status**: `normal` \| `love` \| `ban`

## Empty values

A field with no value keeps its key and its type: text is `""`, a number, date or object is
`null`, and a list is `[]`. A key is left out only where its op says so, as `cover_hash` is.
Dates are ISO-8601 UTC strings.

## Canonical track

Track objects are uniform across every domain (`track_get`, `now_playing_state`,
`library_tracks`, `now_playing_list`, `playlist_tracks`). Base fields are always present; the
five typed fields are `null` when unknown; `cover_hash` is omitted when there is no cover
to give (see below).

`artist`, `composer` and `genre` are arrays of the individual values, `[]` when unset, the
same shape the [tag ops](#tags) give them, so a client never splits on `;`, `,` or `&`.
`artist_display` is the artist as MusicBee shows it. It keeps the user's own text, such as
`feat.` or `&` between names, which cannot be rebuilt from the array: show it where a track
is shown, and use `artist` to browse or link. `album_artist` stays a single string.

**Credits.** The names come from the credits MusicBee's Multiple Artist Splitter stores, each
with a role: `artist`, `guest` (a featured artist), `performer` (with the instrument or part as
`detail`) or `remixer`. `artist` lists the artists and guests, the people the display string
names. `artist_credits` lists each credit with its role, in MusicBee's order:
`{"name":..,"role":..}`, plus `"detail":..` on a performer that has one. A list page
(`library_tracks`, `now_playing_list`, `playlist_tracks`, `library_changes`) leaves the
performers out, since an album can credit dozens per track; `track_get` and
`now_playing_state` carry every credit. A track nobody split, a stream, or a queued file outside
the library has its display artist as its one credit, role `artist`.

On `track_get` and `now_playing_state` a credit also carries `"image_hash":..`, with its
`image_source` and `image_credit`, when the server has a picture of that artist (see
[Artist pictures](#artist-pictures)). It is never there on a list page.

**`src` is an opaque handle.** Compare it for equality and send it back; never parse a
drive, folder or file name out of it. It is the file's path or a stream's URL today, but a
server may hand out a token instead, and it changes when a file moves, which reads as a
delete and an add. A playlist's `playlist_id` follows the same rule.

A list may add index fields beside these - `order` and `position` on a playlist, plus
`play_position` on the queue - but never changes the track's own shape.

```json
{
  "src": "C:\\Music\\s.mp3",
  "artist": ["Gadiel", "Yandel"],          // the artists and guests
  "artist_display": "Gadiel feat. Yandel", // MusicBee's display string
  "artist_credits": [
    {"name": "Gadiel", "role": "artist"},
    {"name": "Yandel", "role": "guest"}
  ],
  "title": "Title", "album": "Album", "album_artist": "AlbumArtist",
  "track_no": 1, "disc_no": 1,
  "genre": ["Reggaeton", "Latin"],
  "composer": [],
  "year": 2007,            // int | null (4-digit year parsed from the raw tag)
  "original_year": 1998,   // int | null (the first release, parsed the same way)
  "duration_ms": 240000,   // int | null (parsed from "m:ss" / "h:mm:ss")*
  "rating": 4.5,           // float | null (0-5)
  "date_added": "2024-01-02T03:04:05Z",  // ISO-8601 UTC | null
  "cover_hash": "<sha1>"   // present only when a cover is known
}
```

`cover_hash` is opaque: compare it and fetch with it, never parse it. It names one rendition of
a picture, the size the server serves, and the same rendition always has the same hash. A track
on an album carries the album's cover. A track with no
album carries its own, read the first time a page includes it and kept until its file changes,
so two singles by one artist no longer share a picture. The server looks at the file again at
most once an hour, so art changed outside MusicBee can take that long to show. A server spends at most about half a
second of a request reading those: past that, a track keeps the cover already kept for it, and
one with none comes back without `cover_hash` and gets one the next time a page includes it. A stream with no album has none, except while it plays:
then `now_playing_state` carries the artwork MusicBee loaded for the song on air, which arrives
after the track change and is announced with `now_playing_cover_changed`.

Fetch the image with `cover_get` over TCP, WebSocket or HTTP-RPC, or - because it is content-addressed and so can be cached forever - straight from
`GET /api/cover/{hash}`, which is what lets a browser put one in an `<img src>`.

`GET /api/cover/now-playing` serves the playing track's own artwork at a larger size than the
list renditions, rendered from the file on each request; 404 when nothing plays. Add
`?v=<cover_hash>` with the hash `now_playing_state` carries: the response is then cached for
good, and a stream with no file to render from is answered from the stored picture.
The query parameter does not pin the playing track. Cancel obsolete requests and
discard late artwork after a track change. Use the hash endpoint for a specific
cached image. Both HTTP image routes serve JPEG and can return plain-text errors.
Do not require the JSON RPC error shape for image failures.

\* `duration_ms` is parsed from MusicBee's formatted tag, the only per-path source there is,
so it is second-granular. The **playing** track is the exception: `now_playing_state` serves
the player's own millisecond duration when known. Otherwise the nested track
can retain a tag duration. Use the top-level `duration_ms` for the seek bar.
Its `artist_display`, `title` and `album` are also the player's: for a stream, the library entry
names the station and the player names the song on air, which is then its one `artist`.

## Keepalive (normative)

**The client pings; the server listens.** V4 pushed a server ping every
`ping_interval_secs` to every subscriber; V6 inverts it, because the side that knows whether
it still cares is the side that should speak, and it halves the idle traffic.

- The handshake reply's **`ping_interval_secs`** is the interval, 15 seconds by default (the
  user can change it). A client that holds a connection it wants kept, an event subscription
  especially, MUST send a request at least that often. With nothing else to send, that is
  `ping`, a real op answered like any other, which echoes its `data`:

  ```json
  → {"id":12,"kind":"request","op":"ping","data":{}}
  ← {"id":12,"kind":"response","data":{}}
  ```

- A V6 connection, TCP or WebSocket, silent for **three intervals** is closed. A V6 request on that connection counts as activity. HTTP reads, inbound events
  from the server and WebSocket control pings do not keep the V6 session alive. One that has
  not completed the handshake is closed sooner.
- **A client decides the server is gone** when a ping goes unanswered for two intervals:
  it closes the socket and reconnects, rather than wait for the operating system to notice.
- The ping doubles as a NAT and Wi-Fi power-save keepalive. A phone that stops pinging loses
  its event socket, which is the intended outcome - reconnect and re-query.

Legacy V4/V5 keeps the opposite arrangement (server-pushed ping, subscribers never reaped),
because its shipped clients were built against it.

## Pagination

Browse/list ops take `{offset?, limit?}` and return:

```json
{"total": 1444, "offset": 0, "items": [ ... ]}
```

`total` is the full count; `items.length` conveys the served window. `offset` defaults to 0.

- **`limit`** defaults to 1000, and `limit: 0` means the same default. A page holds at most
  5000 rows, whatever `limit` asks for. A negative `offset` or `limit` is `invalid_field`.
- **A server may serve fewer rows than `limit`.** To read everything, ask again from
  `offset + items.length` until that reaches `total` or a page comes back empty. Never take
  a short page to mean the end.
- `now_playing_list` also returns a `version` - see [Now Playing List](#now-playing-list-the-queue).

## Frame size

Raw TCP accepts up to **16 MiB** per request frame. A longer frame closes
the connection. [WebSocket](#3-websocket---get-ws) has separate limits of
16 MiB per frame and 64 MiB per reassembled message. An
HTTP-RPC body is at most **2 MiB**, and a longer one is refused with 413 and
`malformed_frame`. Replies are kept small by paging rather than by a fixed cap. A client must
read what it is sent: a connection that stops reading may be closed.

## Requests, replies and events

- **Every request gets exactly one response**, unless the connection closes first.
- **A request whose response never came has an unknown outcome.** It may or may not have
  been carried out. Before repeating one that is not safe to repeat, read the state again.
- **Reads** may be repeated on the same verified server. Discard replies for
  superseded sessions, tracks or lists.
- **Writes** require reconciliation after a lost reply. Fetch current state
  before deciding whether to submit a fresh intent. Even an absolute setter
  may target a different song or override a newer change. Never blindly replay
  a seek, playback command, queue operation, playlist edit or timer request.
- **Versions** guard a destination list against stale positions. They are
  not request IDs. Identical playlist contents can restore the same version,
  and `library_folder_queue.version` guards only the source folder.
  A `stale_list` response requires a fresh selection against the new list.
  After `queue_uncertain`, follow [queue recovery](#now-playing-list-the-queue).
- **Order.** Responses may arrive in any order. An event a request causes may arrive before
  or after that request's response, and the connection that sent the request receives it
  too, like every other subscriber.
- **Read state after subscribing,** not before: after the handshake reply on a socket, after
  `: open` on the event stream. A change made between a read and the subscription is
  otherwise never seen.
- **A setter's reply** is either the player read back after the write, or the value asked for
  where MusicBee applies it later. Each is listed with its op.

## Op catalog

### System

| Op | Request `data` | Response |
|----|----------------|----------|
| `system_info` | `{}` | `{"plugin_version":"<real build version>","protocol_version":6}` (unlike V4's pinned `pluginversion`, this is the actual plugin build) |
| `pair` | `{"code":"123456"}` | `{role, token, permissions}` - see [`pair`](#pair), raw TCP only |
| `system_auto_shutdown` | `{}` | the [auto-shutdown](#auto-shutdown) status |
| `system_set_auto_shutdown` | `{"action":"stop"\|"close"\|"sleep"\|"shutdown","minutes":1..1440,"fade_out"?:bool,"complete_last_track"?:bool}` or `{"action":"cancel"}` | the status after the change |

### Auto-shutdown

A timer in the server that stops playback, closes MusicBee, sleeps the PC or shuts it down.
There is one timer, so setting it replaces the one before.

```json
{"active":true,"action":"sleep","remaining_ms":1740000,"final_countdown":false,"waiting_for_track":false,"fade_out":true,"complete_last_track":true,"power_allowed":true}
```

Two optional booleans, both `false` when left out, shape the end of the timer. `cancel` ignores
them, and the status echoes the ones the timer was set with.

- `complete_last_track`: when the minutes run out, the track playing then is let finish.
  `waiting_for_track` turns true and `remaining_ms` restarts at the time left in that track, so
  the timer can run past the minutes asked for by up to one track. The server turns on MusicBee's
  stop-after-current for the wait, unless it was already on, and turns it off again afterwards or
  on cancel. With nothing playing there is no wait.
- `fade_out`: over the last 30 seconds before playback is due to end, the volume steps down to
  silence; then playback stops and the volume is put back to where it was, so the next play is
  not silent. Playback is due to end when the minutes run out, or with `complete_last_track` when
  the track ends (a track with less than 30 seconds left fades over what is left). Cancelling or
  replacing the timer mid-fade puts the volume back too. The fade owns the volume while it runs.

`close`, `sleep` and `shutdown` need the device to be on the list the user ticks under Access in
the plugin's settings. The list is empty until they tick one, and it is apart from
[Party Mode](#party-mode): no role grants it, and Party Mode does not take it from a ticked
device. Only a [paired](#pairing-and-authentication) app or browser can be ticked. A device
not on the list gets `forbidden`. `power_allowed` says whether this device is on it, so a client
can hide what it cannot do.

Once `close`, `sleep` or `shutdown` is set, only a device on the list may cancel or replace it,
whatever its Party Mode role; anyone else gets `forbidden`. The warning on the PC can always
cancel it. `stop`, and cancelling a `stop` timer, need no more than stopping playback does:
anything while Party Mode is off, and the `playback` capability while it is on.

When the timer runs out on `close`, `sleep` or `shutdown` (after the last track and the fade, when
asked for), `final_countdown` turns true and
`remaining_ms` restarts at 60 seconds, the warning before it happens, which can still be
cancelled the same way. `stop` happens at once. Each change is announced with
[`auto_shutdown_changed`](#events). A device taken off the list also loses the timer it set. The
timer ends with MusicBee and is not kept across a restart.

### Player

| Op | Request `data` | Response |
|----|----------------|----------|
| `player_play` / `player_pause` / `player_play_pause` / `player_stop` | `{}` | `{}` |
| `player_next` / `player_previous` | `{}` | `{}` |
| `player_status` | `{}` | `{"play_state":"playing","volume":75,"muted":false,"shuffle":"off","repeat":"none","scrobbling":true,"stop_after_current":false}` |
| `player_set_volume` | `{"volume":0-100}` | `{"volume":<new>}` |
| `player_set_mute` | `{"muted":bool}` | `{"muted":<new>}` |
| `player_set_shuffle` | `{"shuffle":"off"\|"shuffle"\|"autodj"}` | `{"shuffle":<new>}` |
| `player_set_repeat` | `{"repeat":"none"\|"all"\|"one"}` | `{"repeat":<new>}` |
| `player_set_scrobbling` | `{"scrobbling":bool}` | `{"scrobbling":<new>}` (`precondition_failed` if enabling without a last.fm account) |
| `player_set_stop_after_current` | `{"stop_after_current":bool}` | `{"stop_after_current":<new>}` |
| `player_output` | `{}` | `{"active":"Speakers","devices":["Speakers","Headphones"]}` |
| `player_set_output` | `{"device":"<name>"}` | `{"active":<new>,"devices":[...]}` |

> `player_set_volume`, `player_set_mute`, `player_set_scrobbling`,
> `player_set_stop_after_current` and `player_set_output` reply with the player read back
> after the write. `player_set_shuffle` and `player_set_repeat` reply with the mode asked
> for: MusicBee applies auto-DJ later, so a read in the same breath describes the state
> before the write. A setter fails when MusicBee refuses, so a reply always means it was
> accepted.
>
> `shuffle_changed`, `repeat_changed` and `scrobbling_changed` are broadcast as well, so a
> client also learns about a change made in MusicBee's own window rather than only about its
> own writes.

> **Stop-after-current is one-shot.** MusicBee clears it the moment it fires, and
> announces nothing when it does, so `stop_after_current_changed` is emitted by the
> same one-second poll that watches shuffle, repeat and scrobbling rather than by the
> notification. A client sees `play_state_changed` to `stopped` and then, within a
> second, `stop_after_current_changed` to `false`. Do not assume the mode survives the
> track it was armed for.

> **Stop-after-current takes a value, never a toggle.** A toggle based on a stale
> reading can invert the intended result. The current value is a field on
> `player_status` and `stop_after_current_changed` announces every change, so a client that
> wants to flip it always knows what it is flipping from. MusicBee offers no setter of its
> own here, only a call that inverts the flag, so asking for the value already held does
> nothing rather than inverting it.

### Track

| Op | Request `data` | Response |
|----|----------------|----------|
| `track_get` | `{"src":"<path>"}` | the [canonical track](#canonical-track) |
| `cover_get` | `{"hash":"<sha1>","client_hash?":"<sha1>"}` | `{"hash":..,"image":"<base64>"}`, or `{"hash":..,"not_modified":true}` when `client_hash` matches, or `not_found`; a `hash` that is not 40 lowercase hex digits is `invalid_field` |

### Now Playing

| Op | Request `data` | Response |
|----|----------------|----------|
| `now_playing_state` | `{include_list_order?}` | `{"track":<canonical\|null>,"list_order":<int\|null>,"position_ms":..,"duration_ms":<int\|null>,"lfm_status":".."}` |
| `now_playing_details` | `{}` | extended tags - see below |
| `now_playing_position` | `{}` | `{"position_ms":..,"duration_ms":<int\|null>}` |
| `now_playing_lyrics` | `{}` | `{"type":"synced"\|"plain"\|"none","lines":[{"text":..,"at_ms?":..}]}` |
| `now_playing_seek` | `{"position_ms":N}` | `{"position_ms":..,"duration_ms":..}` (read back after the seek) |
| `now_playing_set_rating` | `{"src":..,"rating":0-5\|null}` | `{"rating":<new>}` |
| `now_playing_set_lfm` | `{"src":..,"lfm_status":"normal"\|"love"\|"ban"}` | `{"lfm_status":<new>}` |
| `now_playing_tags` | `{keys?}` | `{"src":..,"tags":{"<key>":<value>}}`, or `{"src":null,"tags":{}}` when nothing plays - see [Tags](#tags) |
| `now_playing_set_tag` | `{"src":..,"key":..,"value":<value>}` | `{"src":..,"key":..,"value":<read back>}` - see [Tags](#tags) |

**Playback freshness.** A source can repeat, and a stream can change songs
without changing source. Start a new local generation on every
`now_playing_changed`, including repeats, and on reconnect. Invalidate pending
state, details, lyrics, artwork and seek gestures. Fetch state again and
accept dependent replies only for the current generation. Invalidate the
corresponding reads on lyrics, tag and cover events. Prefer artwork addressed
by the current hash. Queue versions track list edits only.

There is no atomic occurrence check. Recheck state before seeking, cancel
on a change or ambiguous target, and never retry a seek automatically.
The server seeks whatever is current at execution. If occurrence precision
is essential, disable seeking until the protocol supports guarded seeks.
While visible, extrapolate position locally and resample `now_playing_position`
periodically and after seeks. Refresh state on resume, after edits and
periodically while showing ratings to pick up remote rating and Last.fm
edits. Desktop seeks and other clients’ edits need not produce an event.

Track ratings use `null` for unrated, `0` for a bomb and half-star steps from
`0.5` through `5` for stars. Only an explicit `null` clears the rating. Omitting
`rating` returns `missing_field`. Other values return `invalid_field` before
writing. The reply reports the rating read back from MusicBee. An invalid read-back or a missing
value after setting a numeric rating returns `internal_error` after the write. Refresh before retrying.
Malformed or unavailable ratings on track reads appear as `null`. Last.fm
status is independent. Album ratings retain positive fractional averages
through five and have no bomb state.

For rating and Last.fm edits send the non-empty `track.src` from the state the user
acted on. The plugin checks both the current queue entry and the playing source
immediately before writing. Clearing the queue can leave the last file visible
in MusicBee. A missing entry or mismatched source returns `stale_track` without writing. Refresh the state and wait
for a new user action. Never replay an edit against the replacement track.

Writes and read-backs address the same file even if playback advances during the
operation. Repeated queue entries for that file share its tags. A source cannot
distinguish songs on a stream or segments within a shared file. URL sources and
explicit `.cue` paths return `precondition_failed` with field `src`. Embedded sheets
reported as ordinary audio paths remain indistinguishable until #87. MusicBee
refusal or commit failure also returns `precondition_failed`, without a field.
A failed commit may leave an in-memory change. Refresh before deciding what to do.

`now_playing_details` carries what the canonical track does not, for a details pane:

```json
{
  "track_count": 10, "disc_count": 1,        // int | null
  "play_count": 3, "skip_count": 0,
  "channels": 2, "sample_rate": 44100, "bitrate": 320,
  "rating_album": 4.5,                       // float | null (0-5)
  "size": 7759462,                           // bytes | null (a stream)
  "date_modified": "2013-05-11T07:23:00Z",   // ISO-8601 UTC | null
  "last_played": null,                       // ISO-8601 UTC | null (never played)
  "publisher": "Label", "comment": "..", "grouping": "..",
  "encoder": "LAME", "kind": "mp3", "format": "MPEG"   // text, "" when unknown
}
```

The numbers and dates are typed and **`null`** when unknown, so a client never has to tell
"0" apart from "absent" or read a date written in the PC's locale. The text fields are the
host's own strings. The composers are on the [track](#canonical-track), as a list.

**Position and length.** `position_ms` is never negative. `duration_ms` is `null` whenever
there is no known length: nothing is playing (then `track` is `null` too), or a stream is.
`now_playing_state`, `now_playing_position` and `now_playing_seek` follow the same rule.

`now_playing_lyrics` returns structured lyrics; synced lines carry `at_ms`, plain lines do not,
and `type:"none"` yields an empty `lines`.

### Tags

Tags are read and written by a fixed lowercase **key**, never by the name the user gave a
field in MusicBee: names change, collide with built-in names and are localized.

| Op | Request `data` | Response |
|----|----------------|----------|
| `tag_fields` | `{}` | `{"fields":[{"key":..,"name":..,"multi_value":bool}]}`, every key below, in this order |
| `tag_values` | `{"key":..}` | `{"key":..,"values":[{"value":..,"count":N}]}`, sorted by `value` |
| `now_playing_tags` | `{keys?}` | the playing track's values, every key when `keys` is absent |
| `now_playing_set_tag` | `{"src":..,"key":..,"value":<value>}` | the value read back after the commit |

Keys: `title`, `artist`, `artist_display`, `album`, `album_artist`, `year`, `original_year`,
`genre`, `composer`, `grouping`, `publisher`, `comment`, `mood`, `occasion`, `bpm`, `custom1` ..
`custom16`, and two that `tag_fields` does not list and `now_playing_tags` returns only when
asked for by key: `artist_credits` and `lyrics`. Rating has ops of its own. An unknown key is `invalid_field`.

The artist is three keys over two MusicBee fields, read as on the [track](#canonical-track):

- **`artist`**: the artists and guests, an array of names. A write replaces them and keeps every
  other credit, and a name that was a guest stays a guest, so an editor that shows only names
  never promotes a featured artist or drops a performer. A new name is an artist.
- **`artist_credits`**: every credit, an array of `{"name":..,"role":..,"detail"?:..}`, `role`
  one of `artist`, `guest`, `performer`, `remixer`. A write replaces the whole list; an unknown
  role is `invalid_field`.
- **`artist_display`**: the string MusicBee shows, a single string. It is not rebuilt from the
  credits, so an edit to them leaves it as it was.

Both credit keys write MusicBee's credit list, the field its splitter writes, which sets each
role the way the splitter does. `composer` reads MusicBee's list of the individual composers,
not the string it displays.

- **`name`** is the label the user sees in MusicBee, such as `Energy` for `custom1`.
- **Values.** A multi-value field is always a JSON array (`[]` when unset) and a single-value
  field always a string (`""` when unset), so a client never splits on `;`. `artist`,
  `artist_credits`, `genre`, `composer`, `mood` and `occasion` are multi-value. MusicBee does
  not report whether a custom
  field is, so a custom field is `multi_value` once any file in the library holds a `;`
  separated value in it.
- **Genre edits** replace the whole list. To add Jazz while keeping Rock, send
  `{"src":"…","key":"genre","value":["Rock","Jazz"]}` to `now_playing_set_tag`.
  Send `[]` to clear the list. The plugin writes MusicBee's Genre field (59).
  V6 reads prefer Genres (143) when it contains values and fall back to Genre (59).
  The reply carries the list MusicBee returned after the commit.
- **`tag_values`** splits a multi-value field, so a file tagged `Bass; Cello` counts once for
  each, and `artist` or `artist_credits` counts the artists and guests by name. Values are
  trimmed, empty ones dropped, and values differing only in case are kept
  apart (`Rock` and `rock`), so an editor can show the stray spelling. `library_genres` merges
  case the way MusicBee's genre browse does. The first tag op after a library change reads every
  track's fields once, which can take a few seconds on a large library; later ones are served
  from memory until the tags change.
- **`now_playing_set_tag`** writes the playing track. `value` is an array for a multi-value
  field and a string for a single-value one; a custom field takes either, since a file may be
  the first to give it a second value. The wrong shape is `invalid_field`. `""` or `[]` clears
  the field. `src` is required: when it is no longer the playing track, the reply is
  `stale_track` and nothing is written, so a slow tap never tags the next song. A commit
  MusicBee refuses (a read-only file, a stream) is `precondition_failed` with its reason, and so is a
  write that left the field as it was although another value was sent: MusicBee answers such a
  write with success (a custom field it has no tag for, or a file with an edit of its own
  pending). A value MusicBee stores in its own form, a date read back as its year, has still
  been written and is not refused. MusicBee stores a multi-value field's values separately in the
  file, and writes a playing file once playback moves on; reads show the new value at once. A successful
  write refreshes MusicBee's own panels and sends `now_playing_tags_changed`.

### Now Playing List (the queue)

One canonical list (no per-client-type variants). Each item is the
[canonical track](#canonical-track) plus **three** 0-based indices:

- **`order`** - the absolute MusicBee list index. This IS the key the mutations consume, so
  `now_playing_list_play`/`remove`/`move` take exactly this value. (In the default view it is
  contiguous; in the up-next view it follows shuffle and is non-contiguous.)
- **`position`** - the sequential display rank within the returned window (`offset`, `offset+1`, …).
- **`play_position`** - the rank in the shuffle **play** order (`0` = current, `1` = next up, …), or
  **`-1` if the track has already been played**. Lets the default view show play order + played state.

`now_playing_list` has two views via `up_next`:

- **default** (`up_next` absent/false): the **full list in list order** - every track, played and
  unplayed, as MusicBee holds it. Here `order == position ==` the storage index, and `play_position`
  marks each track's place in the shuffle order (or `-1` = already played).
- **`up_next: true`**: MusicBee's shuffle-aware **play order from the current track**; already-played
  tracks are dropped. `order` is the true storage index; `position == play_position`.

In both views **`total` is the number of tracks the view holds**, not the size of the page:
the whole queue by default, and everything still to play under `up_next`. Page it the same
way in either.

| Op | Request `data` | Response |
|----|----------------|----------|
| `now_playing_list` | `{offset?, limit?, up_next?, totals?}` | `{total, offset, version, items}` - canonical tracks + `order` + `position` + `play_position` |
| `now_playing_list_play` | `{"order":N, "version":V}` | `{}` |
| `now_playing_list_remove` | `{"orders":[N,..], "version":V}` | `{}` - removes every listed slot |
| `now_playing_list_move` | `{"orders":[N,..],"to":M, "version":V}` | `{}` - moves every listed slot, see below |
| `now_playing_list_clear` | `{"version":V}` | `{}` - empties the queue |
| `now_playing_list_play_match` | `{"query":"<text>"}` | `{}` - plays the first queued track, of any kind, whose artist or title contains `query` |
| `now_playing_queue` | `{"srcs":[..],"mode":"next"\|"last"\|"now"\|"add_all","play?":"<src>"}` | `{}` |

`totals: true` adds **`total_duration_ms`**, how long what `total` counts runs: the whole
queue in the default view, everything still to play under `up_next`. Opt-in because it is the
answer a window cannot give - it reads the tags of the whole list, where a plain page reads
only the rows it serves. A track the host reports no duration for counts as nothing.

**`version` and the mutation guard.** MusicBee addresses the queue by index alone, so an
`order` only means what you read while the list it came from still holds. Every page carries
the queue's `version`, an opaque string compared only for equality, which changes when
MusicBee restarts; pass it back on a mutation and a queue that moved in between is refused
`stale_list` instead of hitting the wrong slot - re-read the page and confirm the intended target. **`version` is
required** on all four mutations; without it the request is `missing_field` and nothing
changes. `now_playing_list_clear` names no slot, but it is the mutation a client is least able
to undo, so a queue that moved since the page it was read from is worth refusing.

A page read can also return `stale_list` if the server observes a change while collecting
rows, play order or totals. Discard pages from the previous version and request the list
again. The server serializes remote queue edits across legacy and V6 clients. MusicBee
reports local edits asynchronously, so a change made directly in MusicBee can still race
a host call.

**Removing several tracks.** `now_playing_list_remove` takes the `order`s of every slot to
remove, so a multi-select is one request: send the `order` values exactly as the page listed
them, and the server removes the highest first so no removal shifts a slot still to go. The
batch is checked whole before anything is removed: an empty list, a negative or repeated
`order`, or one past the end of the queue is `invalid_field` and removes nothing. If MusicBee
refuses a removal part way through, the reply is `queue_uncertain`, some slots may already be
gone, and the `version` has moved, so re-read the list.

**Moving tracks.** `now_playing_list_move` takes the shape `playlist_move_tracks` does: it
lifts the `orders` out, keeping their own order, and puts them back so the first lands at
`to` in the result, so moving `[0]` to `3` in `a b c d e` gives `b c d a e`. `to` runs from
0 to the queue's length minus the number moved. The same checks as a removal apply, and so
does the partial failure: MusicBee moves one slot per call.

**Queue placement.** These rules apply to `now_playing_queue`, `library_queue`,
`library_folder_queue` and `media_queue`.

| Mode | Effect | Starting source |
|---|---|---|
| `last` | Append the selection | Omit `play` |
| `next` | Insert after the current entry | Omit `play` |
| `now` or `add_all` | Replace the queue and start playback | First selected source by default, or the selected `play` source |

An explicit `srcs` list must contain at least one source. Blank entries are invalid.
A scope that resolves to no playable tracks returns `{"count":0}` and leaves
playback alone unless it names a starting source. A named `play` must match a
source exactly after filtering and exclusions. Invalid combinations return
`invalid_field` before any edit. Duplicate sources retain their order and
multiplicity. A source identifies a file, so it cannot select a specific
occurrence or a virtual segment sharing that source.

`playlist_play` and `library_play_all` choose their own starting tracks. A podcast
episode already names a single item. These operations do not accept a separate
starting source.

**Recovery.** The server checks each host step and stops at the first failure.
MusicBee cannot roll back a queue replacement. A refusal before a change returns
`precondition_failed`. A failed batch, an interrupted replacement or uncertain
host playback returns `queue_uncertain` (HTTP 409). Discard the cached version,
read `now_playing_list`, `now_playing_state` and `player_status`, and wait for a
new user action. Do the same if the connection drops before a mutation reply.
A host attempt can invalidate the queue version even on refusal. An invalid
request or an empty scope does not advance it.

> `mode` is `snake_case` like every other V6 enum, so the last one is **`add_all`** - V4 spells
> it `add-all` on its own wire, and V6 rejects that spelling. An unrecognized mode is
> `invalid_field`, never silently treated as `next`.

> A single view that is *both* shuffle-play-order *and* keeps already-played tracks is impossible -
> MusicBee's `GetNextIndex` is forward-only, so a played track's play order can't be recovered. The
> `play_position: -1` marker is the answer instead.

### Library

These ops serve MusicBee's music library only. Files in the Inbox, audiobooks, videos and
podcasts are never listed, counted or queued here, and an edit to one of them does not raise
`library_changed`: see [Media](#media) and [Podcast](#podcast).

| Op | Request `data` | Response |
|----|----------------|----------|
| `library_genres` | `{offset?, limit?, query?, sort?, direction?}` | page of `{"genre":..,"count":..}`; a file tagged with several genres (`Rock; Jazz`) counts under each, and a `genre` filter on the other ops finds it through any of them |
| `library_artists` | `{offset?, limit?, query?, sort?, direction?, genre?, album_artists?}` | page of `{"artist":..,"count":..}` (+ `image_hash`, `image_source`, `image_credit` when the server has the [artist's picture](#artist-pictures)); each artist and guest a track credits is a row, the track counted under each |
| `library_artist_images` | `{"artists":["<name>",..]}` (at most 500) | `{"artists":[{"artist":..,"image_hash"?:..,"image_source"?:..,"image_credit"?:{..}}],"enabled":bool}` - see [Artist pictures](#artist-pictures) |
| `library_albums` | `{offset?, limit?, query?, sort?, direction?, artist?}` | page of `{"album":..,"artist":..,"count":..}` (+ `cover_hash` when cached, never for the no-album group, + `year` and `original_year`, each the earliest its tracks carry, when known) |
| `library_tracks` | `{offset?, limit?, query?, sort?, direction?, genre?, artist?, album?}` | page of [canonical tracks](#canonical-track) |
| `library_folder` | `{folder_id?, version?, offset?, limit?}` | [folder page](#library-folders) |
| `library_folder_queue` | `{folder_id, version, scope, mode, play?, shuffled?}` | `{"count":N}` |
| `library_radio` | `{offset?, limit?}` | page of `{"name":..,"url":..}` |
| `library_play_all` | `{shuffled?}` | `{}` |
| `library_queue` | `{mode, play?, shuffled?, genre?, artist?, album?, query?}` | `{"count":N}` |
| `library_changes` | `{since?, after?, limit?}` | `{resync, total, items, next, cursor}` - see [Library sync](#library-sync) |

**Scope.** Supported filters depend on the operation and album selection. An **empty string is an answer, not an absence**: `{"artist":""}` names the
tracks filed under no artist at all, which is the only way to reach the untagged
corner of a library. Omit the key entirely to mean "no filter".

**Credited artists.** Artists are named the way a track's [`artist`](#canonical-track) names
them: `library_artists` lists every artist and guest a track credits, so
`Tico feat. Wisin & Yandel, Gadiel` counts under `Tico`, `Wisin & Yandel` and `Gadiel` rather
than as a row of its own, and a track nobody split counts under its display string. An `artist`
scope matches any of those names, the album artist or the display string. `library_albums`
for an artist lists their own records, then the other artists' records they are credited on,
each with that record's own `artist`, so opening it shows the record's cover and tracks. With
`album_artists: true` the list is MusicBee's album artists, which are never split. Until the
server has read every track's tags after a start, it answers from MusicBee's lookup, which
files a track under its display string.

Without `album`, `library_tracks` can filter by `artist`, `genre` or both.
With `album`, the server selects by album title and ignores `genre`.
The owner is the album artist, falling back to the track artist when the album artist is empty.
If a record has the requested owner, the server selects that record
in full, including tracks by guests. Otherwise the title matches across
album artists. `library_queue` uses the same album selection rule. A client
requiring an exact selection should check the returned tracks and submit
their ordered sources. A nonmatching artist alone cannot prevent a title match.

Once all tags are indexed, unfiltered `library_albums` groups tracks by owner and
title, case-insensitively. Each row counts the tracks in that group. During indexing
MusicBee supplies the rows and may report aliases or a count of one for a multi-track
record. Refresh after indexing. An artist-filtered appearance can count only credited
tracks. The page's own `total` counts album rows.

**Order.** `sort` on the name lists (`library_genres`, `library_artists`) takes only
`name`. On `library_albums` it takes `name`, `artist`, `year`, `original_year`, `artist_year` or `date_added`. On
`library_tracks` it takes `title`, `artist`, `album`, `album_artist`, `track`, `year`,
`original_year`, `rating` or `date_added`. `direction` is `asc` (default) or `desc`. An
unknown sort is `invalid_field`. Send direction with sort. The two name lists ignore direction without sort.

`original_year` orders by when a record first came out: the original year, falling back to
the year when there is none, then the year, then the name. Most files carry a year and no
original year, so without the fallback most of a library would sort as undated. Rows with
neither year come last in both directions. The fallback is only an order: each item still
reports `year` and `original_year` as tagged.

Album sorting follows artist and query filtering and precedes pagination.
An explicit sort overrides search relevance. `artist_year` keeps album artists
alphabetical and changes only the year direction within each artist.
`date_added` uses the earliest known UTC import timestamp among the album’s
cached tracks across all discs. Adding later tracks leaves that date unchanged.
Missing dates sort last in either direction, within each artist for
`artist_year`. Date ties use ascending album title then artist, using display
text to break collation ties. Name ties use ascending artist and artist ties
use ascending title. Sort keys do not change the displayed tags.

**Search.** `query` is a case-insensitive substring match, applied to the whole level
rather than to the page that happens to be loaded. Name lists rank exact matches before substring matches, even with a name sort.
Album search uses relevance unless an explicit sort is supplied. Do not
assume a common relevance order across all operations.

**`library_queue`** queues what a scope selects without the client naming the tracks:
the server resolves the scope and answers how many it queued. Supply a queue
`mode` as described above. For replacement, `play` can name a starting source.
`shuffled` changes the selection order without changing the player’s shuffle mode.

**Banned tracks.** A track banned in MusicBee (love/ban set to ban) is still listed and
counted by every op above, but `library_queue` and `library_play_all` leave it out, as
MusicBee's own lists do. Tracks queued by path (`now_playing_queue`) are queued as given,
and a playlist scope ([`<tracks>`](#playlist)) keeps banned tracks: a playlist outlasts a ban.

### Library folders

Discover `library_folder` and `library_folder_queue` independently through the
handshake or `GET /api/v6/capabilities`. They work over TCP, WebSocket and
HTTP-RPC. A browser can start with `POST /api/v6/library_folder` and a JSON
body of `{}`. Browsing has the same access rules as `library_tracks`.

The synthetic root lists indexed drives and UNC shares. Each level contains
only immediate children in the music index. No filesystem enumeration or
share access is needed. A source without an absolute drive or UNC location
has no folder. Banned tracks remain visible. Use the opaque IDs returned by
the server and treat track sources as opaque too. IDs survive a warm restart
of the same library. Renames, removal or a library switch can invalidate them.

```json
{
  "breadcrumbs": [
    {"folder_id": null, "name": "Folders"},
    {"folder_id": "f_drive", "name": "D:"},
    {"folder_id": "f_music", "name": "Music"}
  ],
  "library_id": "l_4",
  "version": "v_27",
  "total": 3,
  "folder_count": 1,
  "offset": 0,
  "items": [{"kind": "folder", "folder_id": "f_jazz", "name": "Jazz"}]
}
```

This first page with `limit: 1` has two tracks left. Continue with
`{"folder_id":"f_music","version":"v_27","offset":1}`. Track rows wrap a
[canonical track](#canonical-track) in `{"kind":"track","track":…}` with
artwork when cached. Folders sort by name before tracks sorted by title,
case-insensitively with ID or source as the tie-breaker. `folder_count` counts
direct folders across the entire listing. Advance by the number returned,
including unknown kinds skipped by the client. Standard paging limits apply.

Scope navigation history to the server and opaque `library_id`. This ID
survives a warm restart and changes when MusicBee switches libraries.
A listing `version` can expire even if its folder ID is still valid.

Omit `folder_id` for root, including on breadcrumb navigation. Empty IDs or
invalid field types give `invalid_field`. On `not_found` return to an ancestor
or root. Retry `unavailable` after indexing. On `library_changed` or
`stale_list`, discard prior pages and reload without a version.

**Queueing** requires the current folder ID, its listing version, a scope and
a placement. The synthetic root cannot be queued. The plugin resolves the
entire selection regardless of which pages the client has seen.

- `{"folder_id":"f_music","version":"v_27","scope":"direct","mode":"last"}`
  appends only the folder's own tracks in display order.
- `{"folder_id":"f_music","version":"v_27","scope":"recursive","mode":"next"}`
  includes descendants, visiting direct tracks first and then each child
  subtree in display order.
- For Play all from here use `"mode":"add_all"` and set `play` to the chosen
  track source. The web app uses direct scope for this action.

The usual scope queue permissions apply. Banned tracks are skipped and a
`play` outside the playable selection is rejected. An empty selection returns
zero without touching playback. A stale mutation must never be replayed
automatically. Use normal single-track operations for individual rows.

Both `library_queue` and `library_folder_queue` stop if MusicBee cannot
determine which tracks are banned. The managed host reports a complete
exclusion list (possibly empty) or an unavailable result. On failure, retry
the read with backoff and let the user decide whether to queue again.

### Artist pictures

The server can fetch artist pictures and keep them in the same content-addressed store as
album art: an `image_hash` is fetched with `cover_get` or `GET /api/cover/{hash}` exactly like a
`cover_hash`. Pictures fit within 500x500, aspect kept.

Fetching is **off by default**; the user turns it on in the plugin's settings, since it has
MusicBee download artist thumbnails and sends the names MusicBee has none for to MusicBrainz and
Wikimedia. Stored pictures are served either way.

An artist is named as a [credit](#canonical-track) names them, matched case-insensitively. A
name nobody split shares its lead artist's picture: "A feat. B", "A ft. B", "A featuring B",
"A; B" and "A / B" show A's. A marker with no dot counts only in lowercase, so "The Feat
Collective" stays whole. Names joined with `&`, `,`, `x` or `vs` are left whole too, since they
are as often one artist ("Simon & Garfunkel") as two.
MusicBee's own thumbnail comes first, so a client shows the picture MusicBee shows. The user
can also turn on the backdrops MusicBee cached on disk as a second source; it is off by default,
since MusicBee's backdrop lookup can match a different artist sharing part of the name. Once no
local source has a picture, MusicBee is not asked again for an hour. The user can switch each
source off in the settings. For an
artist MusicBee has none of, the server looks on the web, and only takes a picture it is sure
of: a MusicBrainz search must find exactly one artist with that exact name, at full score, and
that artist's Wikidata entry must have an image. When the artist's own files carry a
MusicBrainz artist id (as Picard writes them), that id is used and the search is skipped. Anything less is recorded as no picture and the
web is not asked again for 30 days (a failed request, from one day, doubling). A web source that
answers busy is left alone for a while and the artist stays queued; MusicBee's thumbnails keep
arriving meanwhile.

`image_hash` on `library_artists`, `track_get` and `now_playing_state` is a lookup and never
starts a download. To get pictures for the artists on screen, send `library_artist_images`
with their names. It answers at once with the hashes already stored and queues the rest;
`enabled: false` means downloading is off, every picture source is switched off, or the
server's space for pictures is full, so nothing will arrive. Each queued picture that
lands is announced with [`library_artist_image_updated`](#events). Only this request starts a
download, so playing a track fetches nothing. A client should not send the
whole library: the queue is bounded, and an artist dropped from it is queued again the next
time it is asked for.

Every stored picture says where it came from in `image_source`: `musicbee` (MusicBee's
thumbnail), `musicbee_backdrop` (its cached backdrop) or `wikidata` (a Wikimedia Commons file
found through Wikidata). A Commons picture also carries `image_credit`, since its license
usually asks for credit:

```json
"image_credit": {"author": "Wojciech Pędzich", "license": "CC BY 4.0",
                 "license_url": "https://creativecommons.org/licenses/by/4.0",
                 "page_url": "https://commons.wikimedia.org/wiki/File:..."}
```

Each field is plain text or a URL and may be empty except `page_url`, the file's Commons page,
which names everything the license asks for. A client that shows the picture large should
show the credit with it, or link `page_url`. Both fields are absent on an older server; treat a
missing `image_source` as unknown.

### Library sync

`library_changes` is for a client that keeps its own copy of the library and wants
only what moved since it last looked. It is a cursor read, not a page:

```json
→ {"id":9,"kind":"request","op":"library_changes","data":{"since":"c1.9f2c41d07a8be335.41","limit":1000}}
← {"id":9,"kind":"response","data":{
     "resync":false,"total":212,
     "items":[{"change":"upsert","track":{<canonical track>}},
              {"change":"delete","src":"C:\\Music\\gone.mp3"}],
     "next":"<opaque page token>",
     "cursor":null}}
```

- **First sync:** omit `since`. Every track in the library comes back as an `upsert`;
  deletes are left out because there is nothing to delete yet.
- **Paging:** while `next` is non-null, send the same op with `after` set to `next`. `limit`
  follows the [paging rule](#pagination): 1000 by default or for `0`, at most 5000.
- **The cursor:** only the last page of a successful read carries a non-null `cursor`; every
  earlier page has `"cursor":null`. Store it and pass it as `since` next time. A read that
  stops part way leaves the stored cursor as it was, so the next read starts from there
  again.
- **Invalid continuation:** A malformed `after` string is `invalid_field`.
  Discard that continuation and restart from the last committed cursor.
- **Opaque:** `cursor` and `next` are strings to store and send back unchanged. Never build,
  parse or compare them for order; a server may change what is inside them.
- **Progress:** `total` is how many items the whole read holds, the same on every page
  (it travels in `next`, so a resumed read keeps it). On a first sync it is the number of
  tracks in the library. It is counted when the read starts, so treat it as an upper
  bound: a track removed during the read can leave the last page short.
- **Applying:** `upsert` inserts or replaces the track keyed by `src`; `delete` removes it.
  Apply each item idempotently. A track changed several times since the cursor appears once
  in a read, as its latest state, but it can appear again in a later read, and nothing
  promises an order between the items of a read.
- **`resync: true`** (with no items and `"cursor":null`) means the cursor cannot be answered:
  it is from another library (MusicBee switched libraries), it is not one this server can
  read, or the deletes it would need were forgotten. Drop the local copy and sync again
  without `since`. Up to 10,000 deletes are remembered. A server may start over this way at
  any time, for instance to send a field it did not send before to rows that did not change,
  so a client must handle it on any read.
- **`unavailable`** means the library index is still being built (first start, or a library
  switch). Retry when `library_changed` arrives.
- **Covers.** A row's `cover_hash` is the cover known when the page was served. Covers are
  filed outside the change log, so a row is not sent again when only its cover changes: on
  `cover_cache_changed`, re-read the covers a client shows from the browse ops.
- **`library_changed`** carries `head`, the cursor a read started now would end with. When it
  equals the stored cursor there is nothing to read. Compare the two only for equality.

**Where changes come from.** While the plugin runs, only from what MusicBee reports.
`RatingChanged` names the file, which is filed as an edit. `TagsChanged`, `FileAddedToLibrary`
and `FileDeleted` make the server re-list the library's paths, since each can move the browse
order, and file the edited, added or removed tracks. Notifications are collected for two
seconds from the first one and applied as one pass, so a burst of edits is a few passes. Every start re-lists the library
and asks MusicBee what was edited since the last pass, which covers the time the plugin was not
running. A change MusicBee does not report, such as a file edited outside it that it never
notices, is not synced. Play counts are not part of the track and are not tracked. Each pass broadcasts
`library_changed` with the new `head`, so a client already at that cursor can skip the read.

### Playlist

| Op | Request `data` | Response |
|----|----------------|----------|
| `playlist_list` | `{offset?, limit?}` | page of `{"playlist_id":..,"name":..,"editable":bool}` |
| `playlist_play` | `{"playlist_id":..}` | `{}` |
| `playlist_tracks` | `{"playlist_id":.., offset?, limit?, query?, query_field?, totals?}` | `{name, version, editable, total, offset, items}` |
| `playlist_create` | `{"name":"..", folder?, <tracks>?}` | `{playlist_id, name, version}` |
| `playlist_delete` | `{"playlist_id":.., version?}` | `{}` |
| `playlist_add_tracks` | `{"playlist_id":.., <tracks>, version?}` | `{version, added}` - appends |
| `playlist_remove_tracks` | `{"playlist_id":.., "orders":[N,..], version}` | `{version, removed}` |
| `playlist_move_tracks` | `{"playlist_id":.., "orders":[N,..], "to":M, version}` | `{version}` |
| `playlist_set_tracks` | `{"playlist_id":.., <tracks>, version?}` | `{version}` - replaces the contents |

`playlist_tracks` answers one playlist as a page of [canonical tracks](#canonical-track),
each carrying two indices:

- **`order`** - its place in the playlist, 0-based. This is the key a mutation takes,
  and it does not change when a search narrows the list.
- **`position`** - its rank among the rows returned. Equal to `order` on an unfiltered
  read, and different under a `query`, which is exactly when a client must not
  renumber anything.

`version` is an opaque token over the ordered paths - a string, because it is a
64-bit hash and no JavaScript number holds one exactly. It changes when the playlist
is reordered, not only when its contents change, and because it is computed from the
contents it also changes when the playlist is edited in MusicBee itself. Clients must
not interpret it.

`query` narrows the whole playlist, `query_field` points it at one column (`any`
default, `title`, `artist`, `album`), and `totals: true` adds **`total_duration_ms`**
summed over whatever `total` counts - so a narrowed list reports its own length.

Both are opt-in because they are the two answers a window cannot give: each reads the
playlist's own tags, where a plain page reads only the tags of the rows it serves.

A path the host cannot describe still comes back as a canonical track with its tags
empty, so a client parses one shape and the row keeps its place in the playlist.

**Missing or unreadable playlists.** If MusicBee reports an unknown format,
`playlist_tracks` returns an empty page with `editable: false`. Editing or deleting
that playlist returns `not_found`. A failed read of a known playlist is an error, but
`playlist_delete` without a `version` can still remove it.
Only a successful read can supply the empty list used to authorize an edit.

#### Editing a playlist

**`editable`** says whether a playlist holds a list of tracks that can be changed. An
auto playlist is a rule MusicBee evaluates, not a list, so every edit of one is
`precondition_failed`; `playlist_delete` still removes it. Hide edit actions where `editable`
is false rather than offering one that will be refused.

**`<tracks>`** names the tracks to add, set or create with, in exactly one of three ways:

- `"srcs":[..]` - the `src` of each track, in order.
- a library scope - `genre`, `artist`, `album` and `query`, exactly as
  [`library_queue`](#library) takes them. The server resolves it, so adding an artist
  never pulls its paths to the client and back. A blank `query` is no scope. Unlike
  `library_queue`, a scope keeps banned tracks.
- `"now_playing":true` - the whole queue, in queue order. `playlist_create` with it is
  "save the queue as a playlist".

Naming two of them is `invalid_field`; naming none is `missing_field`, except on
`playlist_create`, where it makes an empty playlist.

**Version checks.** Send the `version` of the page that supplied the positions for
`playlist_remove_tracks` and `playlist_move_tracks`. Both require it. Append, replace
and delete accept an optional version. Omitting it means applying the request to
the current playlist, even if it changed since the client last read it. In particular,
an unversioned replacement can discard another client's changes. MusicBee evaluates
auto and radio playlists itself, so deleting one ignores `version`.

The plugin serializes V6 edits to the same playlist from the first read through
completion. It checks the ordered contents again just before writing. A detected
change returns `stale_list` without a write. Refresh the playlist and let the user
decide whether the edit still applies. Never automatically replay positions.

MusicBee exposes separate read and write calls. An edit made directly in MusicBee
can still race the final check. The version describes ordered contents, so restoring
the same contents restores the same version. After a content edit the plugin reads
back the order, including duplicates, and returns its version. Paths that differ only
in letter case or separators count as the same track. An unexpected order returns
`precondition_failed`. A failed write or readback may leave partial changes.
Refresh before deciding what to do next.

**Positions are `order` values.** `playlist_remove_tracks` takes the `order`s of every
slot to remove, in any order, so a multi-select is one request; a repeated `order`, or
one past the end, is `invalid_field` and removes nothing. `playlist_move_tracks` lifts
the `orders` out, keeping their own order, and puts them back so the first lands at
`to` in the result: moving `[0]` to `3` in `a b c d e` gives `b c d a e`.
`to` runs from 0 to the playlist's length minus the number moved. Removing and
moving write the whole list in one host call, so a batch costs the same as a single edit.

**`playlist_create`** takes a `name` (not blank, and none of `< > : " / \ | ? *`, since it
becomes a file name) and an optional `folder` under the playlists root, and answers the
new playlist's `playlist_id`. If the new playlist cannot be read back, the reply carries
the requested name and the version of the requested tracks. `folder` is a relative path,
`\` or `/` between its parts: a leading separator, a drive, a `.` or `..` part, or a
part holding those characters is `invalid_field`.

### Podcast

Browse subscriptions and their episodes, and play one. Additive: nothing here
changes the player, library, playlist or now-playing surface, and playing an episode
is the ordinary queue command with a URL the core resolved.

| Op | Request `data` | Response |
|----|----------------|----------|
| `podcast_subscriptions` | `{offset?, limit?}` | `{total, offset, items}` of `subscription` |
| `podcast_subscription` | `{"id":"<id>"}` | one `subscription` |
| `podcast_episodes` | `{"id":"<id>", offset?, limit?}` | `{total, offset, items}` of `episode` |
| `podcast_episode` | `{"id":"<id>","index":N}` | one `episode` |
| `podcast_episode_play` | `{"id":"<id>","index":N,"mode":"now"\|"next"\|"last"}` | `{}` |

```json
// subscription
{ "id": "<id>", "title": "Podcast Title", "grouping": "Category", "genre": "Technology",
  "description": "...", "downloaded_count": 10, "episode_count": 79, "image_hash": "<hash>" }

// episode
{ "index": 0, "id": "<feed id>", "title": "Episode Title", "date": "2026-01-15T00:00:00Z",
  "description": "...", "duration_ms": 5025000, "is_downloaded": true, "has_been_played": false,
  "url": "https://feed/episode.mp3", "author": "The Hosts" }
```

**`id` is the feed's address** for a real subscription. MusicBee also reports its own
smart views (`All` = Unplayed Episodes, `Recent` = Recent Updates) as subscriptions, with a
plain word for an id and no artwork; they hold episodes from every show. A client that wants
to tell them apart can test whether the id is a URL.

**`url` says where an episode is now**, not what it is: the feed URL until MusicBee downloads
it, the local path afterwards. Use `(id, index)` to address an episode, never the url.

**`author` comes from the episode's own tags**, not the podcast API, which has no such field.
It is worth showing in the smart views, where every row is a different show; within one feed
it repeats the show itself. Empty when the host cannot resolve the url.

**An episode is addressed by `(id, index)`**, because that is the only key MusicBee takes.
The feed's own `id` is carried so a client can recognise an episode across a re-read, and
opens nothing. Unlike the now-playing queue there is **no version token**: MusicBee announces
nothing about podcasts, so nothing could keep one honest. Acting on an index a feed refresh
has shifted reaches a neighbouring episode, which is all the drift can cost.

`mode` is required, as on every queueing op: `now` plays the episode, `next` and `last` queue
it. **Download state does not gate playing.** MusicBee streams
a feed URL exactly as it does from its own window, so a client may play any episode it can see.

`image_hash` is the subscription's artwork in the same content-addressed store album art uses
(`podcast:` namespace), fetched with `cover_get` or `GET /api/cover/{hash}` like any other
cover. It is resolved for the page being served, so listing ten subscriptions never ingests a
hundred, and is absent when a feed has no art. Artwork is per subscription only: MusicBee's
artwork call takes an index, but every index past the feed image returns nothing, so an
episode has no image of its own.

An unknown `id` on `podcast_episodes` answers an empty page rather than `not_found`, because
MusicBee reports a subscription with no episodes the same way it reports one that is not
there. The single-item ops do say `not_found`.

**No events.** MusicBee has no podcast notifications to forward, so nothing is broadcast and a
client re-reads when it wants to be current. The one exception is the playback that
`podcast_episode_play` causes, which surfaces through the ordinary now-playing events.

### Media

MusicBee's other library categories: Audiobooks, Videos and the Inbox. Each is
named by a `source`:

```
media_source : "audiobooks" | "videos" | "inbox"
```

Every op but `media_sources` requires `source`; an unknown one is `invalid_field`. A file in
any of them is an ordinary library file, so items are the canonical
[`track`](#canonical-track) and the same album object `library_albums` returns. A book is an
`album` (its author the album's `artist`), and a chapter is a `track`.

| Op | Request `data` | Response |
|----|----------------|----------|
| `media_sources` | `{}` | `{"items":[{"source":"audiobooks","count":42}, ..]}` |
| `media_albums` | `{source, offset?, limit?, artist?, query?, sort?, direction?}` | page of album |
| `media_tracks` | `{source, album?, artist?, offset?, limit?, query?, sort?, direction?}` | page of `track` |
| `media_queue` | `{source, album?, artist?, query?, mode, play?, shuffled?}` | `{"count":N}` |

```json
{ "id": 7, "kind": "request", "op": "media_albums", "data": { "source": "audiobooks", "offset": 0, "limit": 100 } }
```

**`media_sources` lists only the sources with files in them**, so a client shows an
Audiobooks tab only when there are audiobooks. A source is also empty when the user has it
turned off in MusicBee (video is off by default). `count` is a hint for the UI, not a page
`total`.

**`media_albums`** groups a source's files by album artist and album, case-insensitively, as
the music library does. It takes the
`library_albums` sorts (`name`, `artist`, `year`, `original_year`, `artist_year`, `date_added`) and its `query`. Files
with no album are not albums; `media_tracks` lists them.

**`media_tracks`** narrows a source to an `album`, an `artist` and a `query` exactly as
[`library_tracks`](#library) narrows the music library: an artist matches the album
artist, the artist or any credited artist, and `query` searches title and artist. It takes the
`library_tracks` sorts, including `date_added`, so a client can list Inbox arrivals newest
first. Without a `sort` it reads in order: album artist, album, then disc and track, so a
book's chapters come in sequence.

**`media_queue`** queues what `media_tracks` would list for the same filters, in reading
order, with `mode` (required), `play` and `shuffled` as [`library_queue`](#library)
takes them. A banned track never reaches it: MusicBee's listing of a category leaves banned
files out.

`cover_hash` on albums and tracks is resolved for the page being served, from the album's
first file, in the same store album art uses (`media:` namespace), and fetched with
`cover_get` like any other cover. A track with no album has its own.

**Served live.** Nothing about these sources is written to the plugin's library cache, and
[`library_changes`](#library-sync) stays music only. The server keeps each source's last
listing in memory and announces a change with [`media_changed`](#events). MusicBee does not
say which category a changed file is in, and announces some changes not at all (a video
dragged onto Videos sends nothing), so the server re-lists after a library notification for
a file outside the music library or an Inbox add, after a client calls `media_sources`
(which answers from the listings as they stand), and every five minutes while a V6 client is
connected. It re-lists at most once every 30
seconds; a tag edit to a file it already lists is announced without waiting.

## Events

Events are best effort. Except for client-specific `permissions_changed`,
subscribers receive the same events. A socket opened with `no_broadcast`
does not subscribe. The table distinguishes four kinds:

- **value**: `data` is the new state. Apply it as it is; there is nothing to re-read.
- **marker**: `data` says only what changed, `{}` or a small hint. Re-read the op named.
- **summary**: enough to draw at once, with the full state one read away.
- **notice**: a lifecycle signal such as deliberate server shutdown.

| Event | Kind | `data` | Fires when |
|-------|------|--------|-----------|
| `play_state_changed` | value | `{"play_state":".."}` | playback starts/pauses/stops |
| `volume_changed` | value | `{"volume":N}` | volume changes |
| `mute_changed` | value | `{"muted":bool}` | mute toggles |
| `shuffle_changed` | value | `{"shuffle":".."}` | the shuffle mode changes, including from MusicBee's own window |
| `repeat_changed` | value | `{"repeat":".."}` | the repeat mode changes |
| `scrobbling_changed` | value | `{"scrobbling":bool}` | scrobbling is turned on or off |
| `stop_after_current_changed` | value | `{"stop_after_current":bool}` | stop-after-current is turned on or off, including from MusicBee's own window and when it clears itself after firing |
| `now_playing_changed` | summary | `{"artist":[..],"artist_display":..,"title":..,"album":..,"src":..}`, `artist` shaped as on the track | the track changes |
| `now_playing_lyrics_changed` | marker | `{}` | lyrics finished loading for the current track -> re-query `now_playing_lyrics` |
| `now_playing_cover_changed` | marker | `{}` | artwork finished loading for the current track, which for a stream comes after `now_playing_changed` -> re-query `now_playing_state` for `cover_hash` |
| `now_playing_tags_changed` | marker | `{"src":..}` | the playing track's tags were edited, from a client or in MusicBee -> re-query `now_playing_tags`. Sent about two seconds after the edit, once MusicBee has applied it: it reports an edit to the playing file before applying it |
| `now_playing_list_changed` | marker | `{}` | the queue changed -> re-query `now_playing_list`. Sent once per burst, about 150ms after the first change, so a multi-step edit such as play-now is one event; the list `version` still moves with every step |
| `cover_cache_changed` | marker | `{"building":bool}` | album-cover cache changed (`building` = a build is in progress vs finished) -> re-resolve `cover_hash` |
| `library_changed` | marker | `{"head":..}`, or `{}` before the index is built | the library changed (add/scan/switch) -> re-browse, or read [`library_changes`](#library-sync) if `head` differs from the stored cursor |
| `media_changed` | marker | `{"source":"audiobooks"\|"videos"\|"inbox"}` | that [media](#media) source's files or their tags changed -> re-read it. One event per source per check |
| `library_artist_image_updated` | value | `{"artist":..,"image_hash":..,"image_source"?:..,"image_credit"?:{..}}` | a picture queued by [`library_artist_images`](#artist-pictures) was stored. Sent once per name it was asked for under, so "A" and "A feat. B" each get one |
| `library_artist_images_cleared` | marker | `{}` | the user deleted every stored artist picture -> drop each `image_hash` held, since its file is gone, and send [`library_artist_images`](#artist-pictures) again for the artists on screen |
| `auto_shutdown_changed` | value | the [auto-shutdown](#auto-shutdown) status, without `power_allowed` | the timer was set, cancelled, began waiting for the last track, began its final countdown or fired |
| `server_shutdown` | notice | `{}` | the server is going away deliberately (MusicBee closing, networking stopped) |
| `permissions_changed` | value | the [`permissions`](#what-a-client-is-told) object | this client's Party Mode permissions changed; sent only to the client concerned |

**Clients MUST ignore events they do not recognize.** The catalog grows additively, so an
unknown `event` name is skipped, never treated as an error. Without this rule no event can
ever be added without breaking a shipped client.

`server_shutdown` is what separates a deliberate stop from a network drop: on receiving it a
client should stop reconnecting until it discovers the server again, rather than retrying into
a MusicBee that is closing. It is best-effort like every other event - a crash or a pulled
cable produces no goodbye, so a dropped connection with no preceding `server_shutdown` still
means "retry".

**Shuffle, repeat, scrobbling and stop-after-current are polled, not announced.** MusicBee
raises no notification for them, so the server diffs them once a second and broadcasts what
moved. That is what makes a change someone makes in MusicBee's own window visible to a client
at all.

There is no `lfm_changed` event, so the love/ban state refreshes on the next
`now_playing_state`, or from a setter's reply.

## Differences from V4 / V5

| | V4 / V5 | V6 |
|--|---------|-----|
| Framing | CRLF | newline |
| Message | `{context, data}` | envelope `{id, kind, op/event, data/error}` |
| Enums | magic ints / strings, mixed | lowercase string enums |
| Numbers | often stringified (`"81"`) | typed (`81`, `4.5`, `null`) |
| Correlation | positional / implicit | explicit `id`, out-of-order allowed |
| Dual sockets | common pattern (broadcast + command) | optional (`no_broadcast`); one socket suffices |
| Discovery of surface | hardcoded per version | handshake `capabilities` |
| Now-playing list | Android sequential vs iOS ordered variants, with command-specific index conventions | one canonical list + `up_next` view; typed `order` (mutation key) / `position` / `play_position` |

## Notes for tooling

- CLI: `mbrc send --protocol 6 --op <op> --json '<data>'` drives one op; it stays a broadcast
  subscriber during `--wait-ms` so events print. `mbrc conform` validates the surface;
  `mbrc fuzz --protocol 6` stress-tests robustness (read-only): it harvests real ids first, so
  most requests reach handler bodies, and checks every reply against its request id.
- The committed wire snapshots under `packages/mbrc-core/tests/golden/v6/` record the exact
  frames for the scripted cases. Some operations have only error cases in
  this fixture. Use the operation reference and integration tests for other outcomes.
