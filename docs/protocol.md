# MusicBee Remote Protocol

MusicBee Remote's plugin speaks two wire protocols on the **same TCP port** (default 3000).
The server routes each connection by the shape of its first frame, so a V4/V5 client and a
V6 client can be connected simultaneously.

| Protocol | Status | Framing | Message shape | Reference |
|----------|--------|---------|---------------|-----------|
| **V4 / V5** | Frozen legacy - preserved byte-for-byte, not extended | CRLF (`\r\n`) | `{"context":"<cmd>","data":<...>}` | [protocol-v4.md](protocol-v4.md) |
| **V6** | Clean-slate, active development (MBRCIP-0003 / [#118](https://github.com/musicbeeremote/mbrc-plugin/issues/118)) | newline (`\n`) | envelope `{"id":N,"kind":"request","op":"<op>","data":<...>}` | [protocol-v6.md](protocol-v6.md) |

See the [Android 2.0 API audit](android-v2-api-audit.md) for parity decisions,
test evidence and remaining release checks. The [web coverage review](web-v6-coverage.md) maps operations to controls and lists remaining gaps.

## Which one am I looking at?

- The **Android V4 and iOS** clients use the legacy protocol (iOS negotiates **V5**, a
  thin V4 alias that adds only `nowplayingcurrentposition`). Legacy access depends on
  [pairing settings](protocol-v6.md#pairing-and-authentication) and Party Mode.
- **V6** is the protocol for new clients: a strict JSON envelope, newline framing, string
  enums, typed numeric fields, correlation ids, and capability negotiation. See the [V6 transport guide](protocol-v6.md#transports).

## Coexistence

Both protocols are served from one accept loop, and so is HTTP. Routing is by the shape
of what arrives first:

- an HTTP request line (`GET `, `POST`, ...) -> **HTTP**, which serves the embedded web
  client, the V6 op catalog as RPC, a WebSocket upgrade and an event stream. See
  [Transports](protocol-v6.md#transports);
- a first frame with a `context` key -> **legacy** (V4/V5) session;
- a first frame with a `kind` key (an `op:"handshake"` envelope) -> **V6** session;
- anything else -> the connection is closed.

So V6 reaches a client four ways - TCP, HTTP-RPC, WebSocket and server-sent events - with
a shared operation catalog. SSE carries events only. Use raw TCP for the `pair` operation or
`POST /api/pair` before upgrading to WebSocket. V4/V5 is the TCP socket only, and is not extended.

Pre-V4 protocols (V2 / V2.1 / V3) are rejected at handshake and are not documented.

Because routing happens on the first frame, the port itself looks identical either way. To
find out which protocols a server speaks *before* connecting, ask discovery: the mDNS TXT
record lists them always, and the UDP responder lists them for a probe that sets
`"protocol": true`. See [Discovery](protocol-v4.md#discovery) for both, and
[protocol-v6.md](protocol-v6.md#discovery) for the V6 client's view.
