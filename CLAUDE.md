# SerialBot — working rules

SerialBot (`serialbot` for binaries, crates and packages) is a lightweight, cross-platform serial
debugging assistant whose AI agent ("Bo") and MCP server can drive serial
ports. Plan of record: the "AI 串口助手 · 开工前计划" doc.

## Quality bar (non-negotiable)

`cargo xtask check` runs every check below, in CI's order, and prints a
summary; CI runs the same checks. Run `cargo xtask hooks` once per clone:
the pre-commit hook runs `cargo xtask check --fast` (everything but the slow
checks marked *slow*), the commit-msg hook checks the message.

| Rule | Enforced by |
|---|---|
| Every change ships with tests written in the same change (docs/ci/chore/style/build/revert commits excepted). Bug fixes start with a failing test. | `check:tests-with-change` |
| Code is formatted. | `check:fmt` |
| No warnings: clippy with `-D warnings`. This also enforces no `unwrap()`/`expect()` outside tests, no `print!` outside the CLI's output module, doc comments on public items (`missing_docs`) and no `unsafe` (forbidden; only `serialbot-sys` may use it, call by call). | `check:clippy` |
| Those lints stay switched on, and every crate inherits them (`serialbot-sys` copies them with `unsafe` denied instead of forbidden). | `check:lint-config`, `check:crate-lints` |
| All tests pass. | `check:test` |
| Docs build without warnings (broken links fail). *slow* | `check:docs` |
| Rust line coverage stays at or above 85% (`cargo llvm-cov`). *slow* | `check:coverage` |
| Frontend: typecheck, line coverage at or above 85%, build, and nothing sticking out of the window in a real browser (Playwright, `npm run e2e`). *slow* | `check:frontend` |
| Licenses and security advisories are clean (`cargo deny`). *slow* | `check:deny` |
| Commit subjects (and PR titles, which become the squashed subject) are Conventional Commits of at most 72 characters. | `check:conventional-commits` |
| No session links or session trailers in commits. | `check:no-session-links` |
| The layout below names every crate. | `check:layout-doc` |
| This table and `cargo xtask check` list the same checks. | `check:rules-doc` |
| Every source file (`.rs`, `.ts`, `.tsx`, `.js`, `.mjs`, `.css`, `.py`) starts with the `SPDX-License-Identifier: GPL-3.0-only` and `Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot` comment lines (see NOTICE and TRADEMARKS.md). | `check:copyright-headers` |
| The release scripts (`.github/scripts`: CLI packages, the Store MSIX, download sizes) pass their tests. | `check:release-scripts` |

Not automated, still required:

- Public doc comments state behaviour and edge cases (the lint only checks
  that they exist).
- One focused change per pull request; CI green and the change reviewed
  before it is merged into `main`. A red `main` is fixed first.
- Changes to shared crates are also tried in the packaged app (`cd app &&
  npm run tauri build -- --bundles deb`) before merging.

## Text people read (README, site, app and CLI messages)

Not automated, still required, in English and Chinese alike:

- Each sentence and list item reads as a sentence, with a subject and a
  verb. Say which part does it when only one does: "`serialbot-cli`'s keys
  work like minicom's" / "命令行版 `serialbot-cli` 的快捷键与 minicom 兼容",
  never a noun pile such as "minicom keys in the terminal" / "命令行里的
  minicom 快捷键".
- Write the Chinese as Chinese, not word for word from the English: no long
  的-chains or stacked nouns, the same term for the same thing throughout
  (串口, 会话, token, AI).
- Read every changed sentence aloud in both languages before committing.
  Both languages say the same thing; `site/test_build.py` checks that the
  two READMEs have the same sections, list items, code blocks and images,
  and that the site's strings match key for key (the Pages workflow runs
  them for every change to `site/` or a README).

## Commits and pull requests

- Conventional Commits (`feat(core): ...`, `fix: ...`, `test: ...`, `ci: ...`).
- Keep messages short: a subject line, plus a body only when the *why* is
  not obvious from the diff. No repeated summaries, no session links.

## Architecture rules

- `crates/serialbot-core` holds all device logic and must not depend on any UI.
  The app, the MCP server and the CLI only talk to devices through it.
- Serial ports are owned by the session manager; windows and MCP are views.
- Hardware access sits behind the `Transport` trait so logic is testable
  with mock transports; real-port tests use virtual ports (socat/com0com).
- MCP tools are a small curated set; everything else goes through
  `command.list` / `command.call`.
- Keep the core primitive: chip-specific flows (flashing, resets) belong in
  user Skills, not in the tool.

## Layout

- `crates/serialbot-core` — log buffer, transports, sessions (Rust)
  - `src/session.rs` — one open connection: reader thread, log, `wait_for`
  - `src/manager.rs` — owns all sessions; refuses to open a port twice
  - `src/addresses.rs` — this computer's IPv4 addresses, best first, and where a TCP server or
    UDP socket can be reached (logged when it opens)
  - `src/baud.rs` — finds a device's baud rate by listening; only reports, the user picks
  - `src/names.rs` — port names the user keeps (`ports.json`): a device is found by its USB
    serial number, or by its USB socket when that is not unique; unmatched names stay unbound,
    and lost sessions follow named devices to new port numbers
  - `src/transport/mock.rs` — in-memory device for tests of everything above transports
  - `tests/serial_socat.rs` — real serial code over socat virtual ports (Linux only)
- `crates/serialbot-sys` — the operating-system calls other crates do not offer, and the only
  crate with `unsafe` (each call allows it and says why it is sound): Windows `SetupComm` for
  bigger serial driver queues
- `crates/serialbot-decode` — frame decoders (no ports, no UI; reads protocol files): bytes with direction and
  time in, frames with named fields out; shared by the CLI, the app and MCP (`io.read` with `decode`)
  - `src/lib.rs` — `Frame` / `Field` / `Status`, the `Decoder` trait, `PROTOCOLS`, `decoder(id)`
  - `src/modbus.rs` — Modbus RTU: frames found by function code and CRC, responses paired with
    their requests
  - `src/slcan.rs` — SLCAN (Lawicel ASCII CAN adapters): CAN frames, commands, replies
  - `src/custom.rs` — the user's own protocols, described in TOML (`docs/protocols.md`):
    parsing with line numbers, the protocols folder, decoding
    - `src/custom/encode.rs` — building frames from field values: the form, length and checksum
      worked out; `src/custom/templates.rs` — ready-made descriptions with sample values
  - `tests/build.rs` — every frame built is decoded again (property tests round-trip values)
  - `src/checksum.rs` — the send box's checksums (CRC-8/16/32, XOR, SUM8, LRC)
  - `tests/order.rs` — properties every decoder keeps (property tests): frames in time order
    across both directions (`InOrder`), every byte out once
- `crates/serialbot-jobs` — background jobs per session, shared by the app and the CLI:
  `filesend.rs` / `repeat.rs` / `export.rs` (file send, timed send, save/capture); the app
  stops them when a session closes
  - `src/script.rs` — scripts (send / expect / wait / dtr / rts / mark…) and the app's command
    exports: parsing and running, shared by `run` and the app
  - `src/sequence.rs` — test sequences: a script run N times or until stopped, with the tally
  - `src/xmodem.rs` — XMODEM (128 / 1K) and YMODEM sending to bootloaders
  - `tests/modem_lrzsz.rs` — XMODEM / YMODEM against lrzsz's `rx` / `rb` over socat (Linux only)
- `crates/serialbot-cli` — `serialbot-cli`, the terminal front end
  - `src/lib.rs` — `run(args, Context)`: commands get output, language and devices passed in
  - `src/commands/` — one file per subcommand (`ports`, `send`, `monitor`, `signal`, `baud`,
    `open`, `run`, `mcp`: `mcp serve` asks in the terminal, `mcp stdio` bridges to it or the app)
  - `src/config.rs` — `cli.json` (MCP token and port) next to the app's settings; the app's
    `mcp.json`, also in the Store version's folder
  - `src/via_app.rs` — `app:` ports: a port the app holds, used through its MCP server
  - `src/names.rs` — the app's port names: commands open a port by its saved name
  - `src/script.rs` — `run` / `/run` scripts on the shared engine in `serialbot-jobs`
  - `src/term/` — the interactive terminal: `keys.rs` (minicom keys, pure), `editor.rs`
    (input box), `feed.rs` (entries to lines), `screen.rs` (redraws only the bottom rows),
    `console.rs` (one session: lines, commands, jobs, reconnecting; shared with `tui`),
    `app.rs` (`open`: a console above the input box; tested with the `vt100` emulator)
  - `src/tui/` — the full-screen terminal: `app.rs` (sessions, up to four resizable panes,
    focus, one input box, the app's command groups; tested with mock devices and ratatui's
    `TestBackend`), `view.rs` (drawing),
    `sgr.rs` (color sequences to styles, wrapping), `plot.rs` (waveform: numbers from lines,
    six curves told apart by color and point shape), `ai.rs` (`--mcp`: the AI panel and its
    y/s/n answers; the server comes from `commands/mcp.rs`)
  - `src/i18n.rs` — every message and help text in English and Chinese
  - `tests/e2e.rs` — the real binary against socat virtual ports (Linux only)
  - `tests/interactive.rs` — `open` in a real pseudo terminal (`expectrl`) against socat
  - `tests/mcp.rs` — the real binary: `mcp serve` reached through `mcp stdio` (Linux only)
- `crates/serialbot-mcp` — MCP server (rmcp, Streamable HTTP at `/mcp`)
  - `src/tools.rs` — the curated tools; all device work goes through `SessionManager`
  - `src/lib.rs` — `router`/`serve`: bearer token, Host allowlist, Origin rejected
  - `src/server.rs` — `RunningServer`: bind local or LAN, port fallback, stop
  - `src/remote.rs` — `Remote`: a client of the app's tools, and connections to its sessions
    (`serialbot-cli`'s `app:` ports)
  - `src/approval.rs` — `Approvals`: the queue of agent actions waiting for the user
  - `src/clients.rs` — the settings to copy into Claude Desktop / Cursor / VS Code / Codex /
    Gemini CLI / opencode, with their default paths (app and CLI; nothing is written)
  - `tests/http.rs` — real MCP client over HTTP against mock devices
- `app/` — desktop app (Tauri 2 + React/TypeScript, Vite, Vitest)
  - `src-tauri/src/commands.rs` — everything the UI can ask for, tested with mock devices;
    `lib.rs` only forwards IPC calls to it
  - `src-tauri/src/mcp.rs` — embedded MCP server on the same `SessionManager`
    (settings in `mcp.json` via `settings.rs`, status events to every window)
  - `src-tauri/src/baud.rs` — baud rate searches in the background, one per session
  - `src-tauri/src/frames.rs` — decoders per session, protocol and language for the frames
    window, fed from the log; the newest 50 000 frames, read by number (user protocols come from
    `protocols/` in the config folder, read again when the file changes)
  - `src-tauri/src/watch.rs` — change detection; the window gets `sessions-changed` /
    `log-changed` events and reads new entries itself (no IPC polling)
  - `src/terminal.ts` — log entries to display lines (text/hex, line breaks, UTF-8)
  - `src/garble.ts` — notices garbled data, for the dot on the baud rate button
  - `src/commands.ts` — saved command groups (local storage) and the in-order runner
  - `src/FramesWindow.tsx` — the frames window (`#frames`): session and protocol, one row per
    message, its fields and bytes, number fields plotted; `components/ProtocolEditor.tsx` edits a
    protocol file with a live preview of pasted bytes
  - `src/sequence.ts` — test sequences: saved script and options, a group as a script, the
    report (the runs themselves are `serialbot-jobs::sequence` in the backend)
  - `src/App.tsx` + `src/components/` — UI; tests use a fake `Backend`
  - `e2e/` — layout tests in Chromium (Playwright): the app on a fake backend
    (`harness.tsx`), smallest to large windows, English and Chinese, every panel open;
    `npx playwright install chromium` once
  - Frontend gate: `npm run typecheck`, `npm run coverage` (≥ 85% lines), `npm run build`,
    `npm run e2e`
- `xtask` — `cargo xtask check|policy|commit-msg|hooks|trim`: the quality gates above;
  `trim` (also run at the end of `check`) keeps `target/` under `SERIALBOT_TARGET_CAP_GB`
  (default 20; `off` turns it off), keeping the newest build of each program and test
- `.github/workflows/ci.yml` — fmt, clippy, tests, MSRV, docs, coverage gate,
  license/advisory checks. Tests and coverage run with `cargo nextest` (`.config/nextest.toml`):
  a test that hangs is ended after 4 minutes and fails by name. PRs run on Linux x64; the Windows/macOS/Linux x64
  and arm64 matrix runs on `main`, weekly and on demand (Actions minutes for
  macOS/Windows are expensive), and so does the Linux arm64 packaging check.
  A red `main` run is fixed before anything else is merged.

## Releases

- `.github/workflows/release.yml` builds Windows (NSIS installer + portable
  exe), macOS (universal .dmg/.app, ad-hoc signed, not notarized) and Linux
  (.deb, .AppImage, x64 and arm64) and publishes them on the GitHub release page.
  Its `cli` job builds `serialbot-cli` separately (the app's installers do not
  include it): `serialbot-cli-<version>-<platform>.tar.gz` / `.zip` with
  completions, plus `serialbot-cli-<version>-linux-<arch>.deb`, packaged by
  `.github/scripts/package_cli.py`. Its `store` job (`store.yml`) makes the
  Microsoft Store MSIX (`.github/scripts/package_msix.py`: the Store identity
  from Partner Center, the `serialbot.exe` alias), installs a test-signed
  copy on the runner, and keeps the unsigned MSIX in the run's artifacts for
  uploading in Partner Center (the Store signs it).
- Release by pushing a tag from `main` (`git tag v0.1.0-alpha.2 && git push
  origin v0.1.0-alpha.2`) or with Actions → Release → "Run workflow" on
  `main`, entering the tag. Tags with `-alpha`/`-beta`/`-rc` are pre-releases.
  The notes come from `.github/release-notes.md`.
- Check locally on Linux first: `cd app && npm run tauri build -- --bundles deb`.

## Testing on real hardware (done locally, not in CI)

- macOS: PTYs reject the `IOSSIOSPEED` baud ioctl, so serial I/O on macOS
  must be checked with a real USB adapter (CH340 / CP2102 / FT232).
- Windows: virtual-port tests need com0com; until then use a real adapter.
- Checklist per release: open/close, 115200 and 921600 round trip, busy
  detection, unplug while reading, DTR/RTS reset of an ESP32.
