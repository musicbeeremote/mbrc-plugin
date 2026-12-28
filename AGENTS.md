# MusicBee Remote contributor guide

## Comments and documentation

Never add comments or explanatory prose to source code, including tests.
This includes line and block comments, Rust doc comments, C# XML docs,
docstrings, TODOs, and lint suppression comments.

- Use types to express constraints and make invalid states unrepresentable.
- Give functions and constants names that explain intent. Extract a function
  when a sequence of steps needs a name.
- Capture behavior, edge cases, and regressions in named tests.
- Put design decisions, rationale, and usage instructions in Markdown under
  `docs/` or in the relevant README. Keep change history in Git.

**The only exception is required Rust safety documentation.** Prefer safe Rust
or reuse a safe wrapper. When unsafe Rust is unavoidable, keep the explanation
limited to the safety contract.

- Immediately before an `unsafe` block or `unsafe impl`, use `// SAFETY:` to
  explain why the operation or implementation is sound at that site.
- For public unsafe functions, including FFI exports, use `/// # Safety` to
  state the conditions callers must uphold.

Keep these contracts accurate and preserve the Clippy checks. Apply the rule
across all languages. `mbrc-lint` enforces it for Rust and C# in the staged
diff and in pull requests. Changing a line with an existing comment brings
that line under the rule. Suppression directives cannot bypass it.

Use `cargo run -q -p mbrc-lint --locked -- --staged` before committing.
Pass file paths to check every line in those files. The separate `--all`
scan retains the existing checks on legacy comments across the tree.

## Project overview

MusicBee Remote lets Android, iOS, and web clients control MusicBee.
Keep business logic in the Rust core. The C# plugin hosts the MusicBee entry
point, settings UI, and API callbacks. Keep the managed plugin, native core,
and elevated helper together in the MusicBee plugins directory.

## Development Commands

### Paired MusicBee testing

For requested Windows VM verification, plugin switching or player tests,
use the local `mbrc-runner` skill for the configured runner version. Read
`~/.local/share/mbrc-runner/v<version>/skills/mbrc-runner/SKILL.md`
as Markdown, substituting the numeric version reported by the trusted
runner. If the skill or paired environment is unavailable, report the gap
and continue applicable local checks. Leave provisioning to the operator.
Verification covers committed code only and does not authorize deployment
or interruption of a running player.

### Building on Windows

Use MSBuild 18.11 or later from Visual Studio 2026 or Build Tools, the
.NET SDK pinned in `global.json`, the pinned Rust toolchain with
`i686-pc-windows-msvc`, and pnpm for the embedded web app. Both the plugin
and core target x86. Keep C# compatible with .NET Framework 4.8 and C# 7.3.

Run `.\build.ps1` for Release. It builds the web bundle, Rust core and helper,
and C# plugin. Release uses the Rust `plugin` profile with panic unwinding
and stages artifacts in `build\bin\plugin\Release\net48\`.

- `.\build.ps1 -Configuration Debug` installs into `app\MusicBee\Plugins\`.
- `.\build.ps1 -Target Web` builds the embedded web app.
- `.\build.ps1 -Target Rust` builds Web, the core and the helper.
- `.\build.ps1 -Target Plugin` is the default. MSBuild invokes Rust and stages all three files.
- `.\build.ps1 -Target Test` builds Plugin and runs web, x86 Rust and managed tests.
- `-Clean` removes the entire `build\` directory first. `-Log` enables MSBuild file logging.

### Verification

Run the checks relevant to the change from the repository root.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -q -p mbrc-lint --locked -- --all
```

On Windows, verify the plugin target and managed solution.

```powershell
cargo test -p mbrc-core --locked --target i686-pc-windows-msvc
dotnet format MBRC.sln --verify-no-changes
dotnet test tests\csharp\MusicBeeRemote.Core.Tests.csproj
.\tools\render-ui.ps1
```

The render script writes settings and setup wizard previews to
`build\ui-renders` without starting MusicBee. For web changes, run
`pnpm lint`, `pnpm test`, and `pnpm build` in `packages/web-app/`.

## Repository Layout

- `packages/mbrc-core/` - the Rust core (cdylib `mbrc_core.dll`): server, wire codec, command
  dispatch, discovery, caches, cover handling, FFI boundary, logging.
- `packages/mbrc-wire/`, `packages/mbrc-discovery/`, `packages/mbrc-capture/` - shared Rust crates
  (wire codec/handshake, UDP discovery, capture/fixture tooling).
- `packages/plugin/` - the C# plugin (`mb_remote.dll`): `Plugin.cs` entry point, `Ffi/` FFI shim
  + generated bindings, `Providers/` MusicBee API callbacks, `Settings/`, `Host/`.
- `packages/mbrc-helper/` - elevated firewall and staged update helper.
- `packages/mbrc-buildinfo/` and `packages/mbrc-release/` - build metadata and release tooling.
- `packages/web-app/` - Vue client. The Rust core embeds its `dist/` bundle.
- `tools/mbrc-lint/` - repository comment checks.
- `tools/mbrc-cli/` - the `mbrc` CLI (`send`, `monitor`, `capture`, `replay`, `trim`, ...); the
  read-only `monitor` subcommand is the validation harness.
- `tools/api-debugger/` - standalone Tauri + Vue API testing app (its own CI, not in `MBRC.sln`;
  use pnpm, not npm).
- `tests/golden/` - committed golden wire traces (`legacy-v4-{android,ios}.jsonl`).
- `MBRC.sln` - the C# projects (plugin, MusicBeeRemote.Core.Tests). The Rust
  crates are a separate Cargo workspace (root `Cargo.toml`).

## Architecture Overview

### Communication flow

The TCP server listens on port 3000 by default. It selects the protocol from
the first frame, dispatches requests in Rust, and accesses MusicBee through
C# callbacks. Preserve client-specific handshakes, replies, and broadcasts.

### The FFI boundary
- The Rust core is the source of truth for the C#↔Rust contract. Bindings are generated by
  **csbindgen**. Change the Rust exports and rebuild the core to regenerate
  `packages/plugin/Ffi/Generated/`. Never edit generated bindings by hand.
- FFI DTOs are serialized with **MessagePack** using the contractless resolver (property names
  as keys - match Rust serde field names). Rust->C# msgpack must use `to_vec_named`.
- Keep C# FFI DTOs public. MessagePack builds formatters at runtime and fails
  on the first query for a non-public type. Costura.Fody embeds managed
  dependencies in `mb_remote.dll`. Ship `mbrc_core.dll` and `mbrc-helper.exe` separately.

### Rust core responsibilities
- **Server** (`server/`): accept loop, per-connection tasks, session state machine, command
  dispatch, broadcaster, connection registry (per-IP/per-client caps, keepalive).
- **Wire** (`wire/`): V4 codec - byte-identical framing/field order, iOS vs Android variants,
  lenient parsing for iOS quirks.
- **Discovery** (`discovery.rs`): UDP multicast responder on `239.1.5.10:45345`.
- **Caches** (redb, `mbrc.redb`): library metadata cache + O(page) track paging index + album
  cover cache; a library fingerprint drives warm-persistence across restarts (skip rebuild when
  unchanged).
- **Settings**: `core_settings.json` is the single source of truth (Rust-owned); the MusicBee
  Configure panel edits it via FFI get/set.
- **Logging**: `mbrc-core.log` (UTC RFC3339 timestamps, runtime size-rotation with gzip,
  10 MiB cap x 3 generations). Wire frames log at DEBUG (list bodies capped to a sample +
  schema summary) / TRACE (full body); INFO is the default and logs no frames.

### Protocol
- **Two protocols on one port**, routed by first-frame shape. See `docs/protocol.md` (index),
  which links `docs/protocol-v4.md` (V4/V5 legacy reference) and `docs/protocol-v6.md` (V6 reference).
- **V4 / V5** (legacy, frozen): CRLF-delimited `{"context":"<command>","data":<...>}`;
  response/broadcast `{"context":"<event>","data":<...>}`. Pre-V4 clients are rejected at handshake.
  Quirks are preserved byte-for-byte for shipped Android (1.1.0-1.6.1) and iOS clients; not extended.
- **V6** (clean-slate, active): newline-delimited JSON envelope `{"id":N,"kind":"request","op":"<op>","data":<...>}`;
  string enums, typed fields, `id` correlation, handshake capability negotiation. New protocol work goes here.

Validate legacy changes against `tests/golden/` and the read-only `mbrc monitor`
harness. Preserve frame bytes, including field order and client quirks.
