<div align="center">

<img src="app/src-tauri/icons/128x128.png" width="96" alt="SerialBot logo">

# SerialBot

**The verification loop for embedded hardware: a lightweight serial assistant whose built-in MCP server lets AI agents flash, read and verify real boards themselves** 🔌🤖

[![CI](https://github.com/jerry-token/serialbot/actions/workflows/ci.yml/badge.svg)](https://github.com/jerry-token/serialbot/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/jerry-token/serialbot?include_prereleases&label=release&color=orange)](https://github.com/jerry-token/serialbot/releases)
[![Downloads](https://img.shields.io/github/downloads/jerry-token/serialbot/total?label=downloads&color=brightgreen)](https://github.com/jerry-token/serialbot/releases)
![Platforms](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%28x64%2C%20arm64%29-blue)
[![License](https://img.shields.io/badge/license-GPL--3.0-green)](LICENSE)

English · [简体中文](README.zh-CN.md) · 🌐 [serialbot.aiany.cc](https://serialbot.aiany.cc)

<img src="docs/images/demo.gif" width="800" alt="An AI agent opens a port and sends three commands; the board boots, and the commands appear in the log tagged AI">

<sub>☝️ An AI agent opens a dev board's port over MCP and sends commands. You approve, and every step shows up in the window, tagged AI.</sub>

</div>

> [!NOTE]
> 🧪 **Beta.** The features planned for the first release are in, and real hardware checks are under way. Please try it and [report problems](https://github.com/jerry-token/serialbot/issues).

## 💡 Why SerialBot

**SerialBot is the verification loop for embedded hardware.**

Coding agents earn trust by checking their own work. The teams getting the most out of them treat verification as the core of the job: [Lauren Tan (@poteto)](https://x.com/poteto), who builds Grok Bot, describes letting agents run the app, take traces and test it the way a user would, and keep going until it really works. Closing that loop is what makes their output trustworthy.

Firmware has had no such loop. Whether embedded code works is decided on the board, and the board speaks through its serial port. So a person sits in the middle: flash, watch the log, copy the interesting lines into the chat, explain what happened. The agent can write the code, but it cannot see what the code does.

SerialBot is the missing piece. The agent works on the device directly:

- 🔥 **Flashes the board**: it hands the port to your flashing tool, then takes it back. The log continues.
- 👀 **Reads the log itself**: it waits for the line it expects, or gives up after a timeout.
- 🐛 **Verifies its own work**: it adds debug prints, rebuilds, flashes and reads again, until the log shows the firmware does what it should.

You stay in charge. Every change to a port needs your approval, and every line the agent sent is marked in the window.

**SerialBot only moves the data; your skills bring the knowledge.** SerialBot passes raw bytes between the device and the model, with timestamps, markers and waits, and nothing more. What to run, in which order, and what a log line means depends on the chip, the board and the project: datasheets, boot sequences, error codes, house rules. That knowledge belongs in your repository, as skills (for example Claude Code skills or a `CLAUDE.md`), where you can version it and share it with your team.

## 🏅 What sets it apart

- 🪙 **Fewer tokens.** The waiting and searching happen in SerialBot, not in the model's context: `io.wait_for` returns the matching line, `log.query` only the lines that match, `io.send_and_expect` the reply. Waiting for `boot ok` after a 400-line boot log costs the agent **52 bytes instead of 28 KB** ([measured below](#-fewer-tokens-measured)).
- 👀 **You see what the agent does.** Agents work on the same sessions you see in the window. Every line they send is tagged AI, and any change to a port waits for your OK.
- 🔗 **One engine, three ways in.** The app, the command-line `serialbot-cli` and the MCP server share one core, so a test script, command group or protocol file made in one works in the other two.
- 🧰 **A complete serial tool, even without AI**: live plots, test sequences and XMODEM / YMODEM transfers; decoding for Modbus, SLCAN and your own protocols; a terminal mode for logging in to Linux shells; and a command-line version, `serialbot-cli`, whose keys work like minicom's.
- 🪶 **Small and native**: built with Rust and the system's own web view, with a 4.5 MB Windows installer and no runtime to install. It runs on Windows, macOS, Linux and the Raspberry Pi.
- 🔒 **Local and off by default**: no account; the MCP server stays off until you turn it on, listens on this computer only and needs a token. The app only asks GitHub once a day whether a newer version is out, and a dot on Settings tells you; you download it yourself.

## ✨ Features

**Light and everywhere**
- 🪶 A Windows installer of about 4.5 MB, or a portable exe of about 19 MB that runs without installing.
- 💻 Windows, macOS (Apple Silicon and Intel) and Linux (x64 and arm64, Raspberry Pi included).

**Connect**
- 🗂️ Many ports at once: one tab per port, each with its own log and counters; double-click a tab (or ⧉) to watch that port in a window of its own. Close stops the port but keeps the tab and log; Open continues there, and × on the tab closes it.
- 🌐 TCP client, TCP server (several clients at once; sending goes to all of them, and the log shows who sent what) and UDP besides serial ports; pick the type at the left of the connection bar. "This computer's addresses" lists the addresses other devices can reach, and the host field suggests them and hosts used before.
- 🔁 Unplug and replug the adapter and the session carries on; the port list follows hot-plug.
- 🏷️ **Port names**: give a port a name such as `host` with 🏷 next to the port list. The name follows the device when its port number changes: SerialBot knows a device by its USB serial number, or, for adapters without a unique one (most CH340 boards), by the USB socket it is plugged in, hubs included. Tabs and windows show the name, a session that loses its device reopens it under its new port number, and AI agents and `serialbot-cli` open the port by name. SerialBot never gives a name to a port it does not match: when two devices report the same serial number, or another device sits in the socket, the name waits until you name the port again.
- 🔍 **Baud rate detection**: when the log shows garbled text, the gauge button next to the baud box listens at the common rates and shows what the device sends at each likely one. It starts only on your click, sends nothing to the device, and leaves the rate alone until you pick one. SerialBot recognises text and Modbus RTU; a device that sends nothing by itself needs a reset or another nudge during the search.
- 🎛️ DTR / RTS switches, CTS / DSR / RI / CD lamps, **BRK** for a BREAK, and **⏱** for a timed DTR/RTS sequence such as `DTR=0 RTS=1, 100, RTS=0` (a reset pulse). Every change is marked in the log.

**Receive**
- 🌈 Text or HEX with millisecond timestamps, **ANSI colors** (Zephyr, ESP-IDF and other colored logs), and encodings such as UTF-8, GBK, GB18030, Big5 and Shift_JIS.
- ✂️ Auto frame split by gap; **Δt** shows the time since the line before, so in HEX view you see the gaps between frames.
- 🔎 `Ctrl/Cmd+F` search, "only matching lines" filter, and **keyword highlight** (`ERROR`, `WARN`, … in ⚙️).
- 📈 **Plot**: numbers in received lines (`temp=23.6 hum=41`, or `1.2, 3.4, 5.6`) become live curves, each on its own scale. VOFA+ FireWater lines and JustFloat binary frames work too.
- 🖥️ **Terminal mode (TTY)**: a full terminal emulator on any session (cursor, colors, `top`, `vi`); keys go straight to the device, so you can log in to a Linux board's shell.
- 🔢 Line numbers (**#**) and ★ **bookmarks**: mark the lines that matter and jump back to them.
- ⏸️ Pause, and smooth scrolling through tens of thousands of lines.
- 💾 Save the log once, or keep writing it to a file as data arrives: as text lines (in TTY mode, as the terminal shows them), as hex with timestamps for binary protocols, or as the raw bytes. Text is saved in the encoding the window shows it in, such as GBK.

**Send**
- ✍️ Multi-line text or HEX with a choice of line ending. `Enter` sends, `Shift+Enter` adds a line, `↑` recalls history. Data goes out as raw bytes, exactly as typed: only the line ending you pick is added.
- 🧮 Checksums appended to HEX data: CRC-8, CRC-16 (Modbus, CCITT), CRC-32, XOR, SUM8, LRC.
- ⏲️ Timed send, 📋 saved command lists (click to send, or run a group in order; ⧉ opens them in their own window with its own target port), and 📄 file send: in chunks, or with XMODEM (128 / 1K) and YMODEM to an MCU bootloader (`/send-file --ymodem fw.bin` in the terminal, `serialbot-cli send <port> --file fw.bin --protocol ymodem`).
- 🧩 **Frames window** (the ▤ button above the log): what a port sent and received, decoded as **Modbus RTU** or **SLCAN** (CAN adapters), one message per row: function, slave, registers by address, CAN ID and data, with the CRC checked. A row opens its fields and the bytes each one takes; any number field can be plotted as a curve. Choosing a protocol later still decodes what came before. **Your own protocols** are a small TOML file (header, length, checksum, fields with names, units and scaling), written in the built-in editor with a live preview of pasted bytes: see [docs/protocols.md](docs/protocols.md).
- 🛠️ **Build frames** (*Build frame…* in the frames window): pick your protocol or a template (Modbus requests and four others), fill in the fields, and SerialBot works out the length, counts and checksum, shows how the frame decodes and sends it. `serialbot-cli send <port> --frame <protocol> --field name=value` does the same in the terminal.
- 🧪 **Test sequences** (🔁 above the log): a script of `send`, `expect` (a regex the reply must match in time), `wait`, `dtr` / `rts` and `mark` steps, run N times or until stopped, for soak tests and production checks. It counts passed and failed runs, shows run times and the failed steps, and copies a plain-text report; a command group can be turned into a script with one click. The same scripts run in the terminal: `serialbot-cli run <port> test.txt --runs 100`.

**AI agents, under your control**
- 🤖 A built-in MCP server lets Claude Code, Claude Desktop and other agents list and open ports, send data, wait for replies and drive DTR / RTS, on the same sessions you see in the window. Agents can read traffic already decoded (`io.read` with `decode`: Modbus RTU, SLCAN or your own protocol files), so they see fields and checksums instead of counting bytes. They can also build a frame from field values (`io.write` with `frame`) instead of working out a CRC.
- ✅ Before an agent sends data, toggles a line or opens, closes or reconfigures a port, SerialBot asks you: **allow once**, **allow for the session**, or **deny** (unanswered requests are refused after 60 s).
- 🟣 Everything an agent did is tagged **AI** in the log; **AI access** in the status bar keeps a session away from agents.
- 🔒 The server is off until you turn it on, listens on `127.0.0.1` by default and always needs a token. It can also serve the local network (`0.0.0.0`) when you choose to.

**Comfortable**
- 🌗 Light, dark or system theme; log font size; lines kept per session; keep the window on top.
- 🌏 English and Chinese, following the system or chosen in Settings.
- ❓ A Help page in the app: what SerialBot is for, first steps, every control, connecting an AI agent, and keys.

## 📸 Screenshots

| Dark | Light |
|:---:|:---:|
| <img src="docs/images/terminal-dark.png" alt="Terminal in the dark theme: an agent's commands tagged AI next to a command sent from the command list, line numbers, Δt, highlighted keywords and the Demo board command group"> | <img src="docs/images/terminal-light.png" alt="The same terminal in the light theme"> |

| 🧩 Frames window | ✏️ Your own protocol |
|:---:|:---:|
| <img src="docs/images/frames-dark.png" alt="Frames window: Modbus RTU requests and replies one per row, a reply with a bad CRC marked, the fields of the selected reply and its two registers plotted as curves"> | <img src="docs/images/protocol-editor-dark.png" alt="Protocol editor: a TOML description on the left, and on the right two pasted frames decoded live, one with a right and one with a wrong checksum"> |
| **🧪 Test sequence** | **📈 Plot** |
| <img src="docs/images/sequence-dark.png" alt="Test sequence panel: a send / expect script running 200 times, run 23 of 200, 22 passed, none failed, with run times"> | <img src="docs/images/plot-dark.png" alt="Temperature and humidity from the log drawn as live curves, each on its own scale, with the values under the cursor"> |

**🛠️ Build frames**: fill in the fields of your protocol or a template, and SerialBot works out the length and CRC; the device's replies show up below as they arrive.

<img src="docs/images/frame-builder-dark.png" alt="Frame builder: a Modbus read request built from slave, function, register and count, its bytes and fields, and below it the requests and replies, one per row">

**🪟 Several ports side by side**: double-click a tab to move that port into a window of its own.

<img src="docs/images/windows.png" alt="The main window showing a GPS port, and esp32 in a window of its own with its log, toolbar and send box">

| 🖥️ Terminal mode | 📋 Command list in its own window |
|:---:|:---:|
| <img src="docs/images/tty-dark.png" alt="Terminal mode: vim editing a Zephyr main.c on a board's shell, with the send box folded away"> | <img src="docs/images/command-window.png" alt="The main window next to the command window, which sends the Demo board commands to esp32"> |

<details>
<summary>✅ Approving what an AI agent wants to do</summary>

<img src="docs/images/approval.png" width="800" alt="Dialog: an AI agent wants to send version to /tmp/ttyESP and wait for the firmware version; Allow, Allow for this session, Deny">

</details>

<details>
<summary>🤖 AI page: MCP server settings</summary>

<img src="docs/images/ai-dark.png" width="800" alt="AI page with the MCP server enabled, the confirmation setting, Reachable from set to this computer only, the Claude Code command, and Claude Desktop picked under Connect a client with its default file and the settings to copy">

</details>

<details>
<summary>❓ Help page</summary>

<img src="docs/images/help-dark.png" width="800" alt="Help page: what SerialBot is for, getting started, and what each control does">

</details>

<details>
<summary>⚙️ Settings</summary>

<img src="docs/images/settings-dark.png" width="800" alt="Settings page, About tab: the version, the up-to-date note, Check for updates, Recent changes and Website, and a note asking for a star on GitHub">

</details>

## 📦 Download

Get the file for your system from [Releases](https://github.com/jerry-token/serialbot/releases):

| System | File | Notes |
|---|---|---|
| 🪟 Windows 10/11 | `SerialBot_*_x64-setup.exe` | Installer (~4.5 MB, compressed), no admin rights needed |
| 🪟 Windows 10/11 | `serialbot_windows_x64.exe` | Portable (~19 MB, uncompressed), just run it |
| 🍎 macOS 11+ | `SerialBot_*_universal.dmg` | Apple Silicon and Intel (~11 MB) |
| 🐧 Ubuntu / Debian | `SerialBot_*_amd64.deb` | ~6 MB; `sudo apt install ./SerialBot_*.deb` |
| 🐧 Ubuntu / Debian arm64 | `SerialBot_*_arm64.deb` | Raspberry Pi 4/5 (64-bit OS) and other ARM boards; `sudo apt install ./SerialBot_*_arm64.deb` |
| 🐧 Other Linux arm64 | `SerialBot_*_aarch64.AppImage` | `chmod +x`, then run |
| 🐧 Other Linux | `SerialBot_*_amd64.AppImage` | ~80 MB (bundles its libraries); `chmod +x`, then run |

<details>
<summary>⚠️ Warning on first launch?</summary>

- **macOS says the app "is damaged" or "can't be opened"**: the builds are not notarized yet. Run once:
  ```sh
  xattr -dr com.apple.quarantine /Applications/SerialBot.app
  ```
- **Windows SmartScreen warns about an unknown publisher**: click "More info" → "Run anyway".
- **Linux can't open a port (permission denied)**: run this, then log out and back in:
  ```sh
  sudo usermod -aG dialout $USER
  ```

</details>

## 🚀 Quick start

1. 🔌 Plug in a USB-serial adapter, pick the port at the top and set the baud rate. Data bits, parity, stop bits and flow control are under `8N1 ▾`. Then press **Open**.
2. 📥 The receive view shows timestamps by default. The chips at the top right switch Δt, HEX view, sent data, auto-scroll and pause. **Copy for AI** copies the newest 200 lines shown (or the search results) with times and a question, ready to paste into any AI chat. 🔍 searches; ⚙️ sets the encoding, frame gap, ANSI colors and highlighted keywords.
3. 📤 Type a command in the box at the bottom and press `Enter`. Tick HEX to send bytes such as `01 03 00 00`.
4. 🎛️ To reset a board, use **DTR / RTS** in the status bar, or **⏱** for a timed sequence.

On Windows, **Settings → General** lets you start in the system tray or hide the main window when you close it. The desktop installer and portable version also let you start SerialBot at sign-in. These options are off by default. While the window is hidden, ports and MCP keep running. The tray icon shows whether MCP is listening and how many serial ports are open. Click it to restore the window, or right-click and choose **Quit SerialBot** to disconnect.

> [!TIP]
> Keep flow control at "None" unless your board wires CTS. With RTS/CTS on and CTS inactive, nothing gets sent.

> [!TIP]
> SerialBot reads serial ports at a raised priority, so the system's small buffers do not overflow at high baud rates such as 2 Mbit/s, and the status bar says so. On Windows it also asks the driver for a receive buffer of about five seconds. On Linux, real-time priority needs permission: add the line `@dialout - rtprio 40` to `/etc/security/limits.conf`, then log in again.

## 🤖 Let AI agents use your ports (MCP)

1. Open **AI** on the left and tick **Enable MCP server**. It listens on `127.0.0.1` only and requires a token. To let agents on other computers in your network use it, set **Reachable from** to *The local network too*; the AI page then shows the address and command for those computers. Use that only on networks you trust: HTTP is not encrypted, and the token is the only protection.
2. Press **Copy** and run the command in a terminal, for example:
   ```sh
   claude mcp add --transport http serialbot http://127.0.0.1:9633/mcp \
     --header "Authorization: Bearer <your token>"
   ```
3. Ask Claude Code: *"List the serial ports, open the ESP32 one and send `version`."* 🎉
4. ✅ SerialBot asks before the agent opens the port or sends anything. Pick **Allow for this session** to stop being asked for that port, or untick "Ask before AI agents send data or change a port" on the AI page.

**Claude Desktop, Cursor, VS Code, Codex, Gemini CLI, opencode**: on the AI page, pick the client under *Connect a client*. The page shows the file it reads by default (yours may be elsewhere) and the settings to copy into it; if the file already lists servers, add only the `serialbot` entry, then restart the client. SerialBot never writes another program's files. From a terminal: `serialbot-cli mcp config cursor` (or `claude-desktop`, `vscode`, `codex`, `gemini`, `opencode`) prints the same settings; the default file and tips go to standard error.

By hand, for Claude Desktop (and other clients that only start stdio servers): copy the second snippet on the AI page into `claude_desktop_config.json`. It runs `serialbot mcp`, a small bridge to the running app, so SerialBot must be open with the MCP server on:

```json
{ "mcpServers": { "serialbot": { "command": "/Applications/SerialBot.app/Contents/MacOS/serialbot", "args": ["mcp"] } } }
```

On Windows the command is the path of `serialbot.exe` (installed or portable); on Linux the path of the AppImage or `/usr/bin/serialbot`.

| Tool | What it does |
|---|---|
| `port.list` / `session.list` | List ports with the names you gave them / list open sessions |
| `session.open` | Open a port by its system name or its saved name (optionally with an alias such as `esp32`) |
| `io.write` / `io.read` | Send data / read the timestamped log from a cursor |
| `io.wait_for` | Wait until received data matches a regex |
| `io.send_and_expect` | Send a command and wait for the expected reply |
| `io.signals` | Set DTR / RTS, read CTS / DSR / RI / CD |
| `session.close` | Close a session's port; the session and log stay so you can look back, and `session.open` on that port continues it |
| `session.release` / `session.reopen` | Hand the port to another tool (a flasher) and take it back; the log continues |
| `session.configure` | Change the baud rate without closing the port |
| `log.mark` / `log.query` | Set a named marker; summarize or search what happened after it |
| `command.list` / `command.call` | Further commands: rename a session, save a port's name, auto-reconnect, send BREAK |

### 🪙 Fewer tokens, measured

An agent that reads the whole log to find one line pays for every byte of it. SerialBot's tools do the waiting and the searching themselves and return only the result. Sizes of the tools' JSON replies, on a simulated board with a 401-line (27 KB) boot log (about 4 bytes per token):

| The agent wants to… | Reading everything (`io.read`) | With the right tool |
|---|---|---|
| know when the board printed `boot ok` | 28,143 bytes (~7,000 tokens), 3 calls | `io.wait_for`: **52 bytes**, 1 call |
| find the 3 error lines in that log | 28,143 bytes | `log.query` with a pattern: **787 bytes** |
| send `version` and get the firmware version | `io.write`, then read until it arrives | `io.send_and_expect`: **53 bytes**, 1 call |

Every read also returns a cursor, so the next one picks up where the last stopped instead of starting over. Decoded frames (`io.read` with `decode`) are the exception: field names and values take more room than hex (20 Modbus polls: 4 KB as hex, 23 KB decoded). They cost more tokens and save the model from counting bytes and computing CRCs, where it is most likely to go wrong.

## ⌨️ In the terminal: serialbot-cli

`serialbot-cli` is SerialBot without a window, for SSH sessions, scripts and CI. It is a separate download from [Releases](https://github.com/jerry-token/serialbot/releases) (the app's installers do not include it):

| System | File |
|---|---|
| 🪟 Windows 10/11 x64 | `serialbot-cli-*-windows-x64.zip`: unzip and put `serialbot-cli.exe` on your PATH |
| 🍎 macOS 11+ | `serialbot-cli-*-macos-universal.tar.gz`: `tar xzf …`, then once `xattr -d com.apple.quarantine serialbot-cli` |
| 🐧 Debian / Ubuntu x64 · arm64 | `serialbot-cli-*-linux-amd64.deb` · `…-linux-arm64.deb`: `sudo apt install ./serialbot-cli-*.deb` (with shell completions) |
| 🐧 Other Linux x64 · arm64 | `serialbot-cli-*-linux-x64.tar.gz` · `…-linux-arm64.tar.gz` |

Or from source: `cargo install --git https://github.com/jerry-token/serialbot serialbot-cli`.

```sh
serialbot-cli ports                                   # list ports (--json too)
serialbot-cli send /dev/ttyUSB0 AT --expect OK       # send, wait for the reply; exit code 1 on timeout
serialbot-cli monitor /dev/ttyUSB0 --until 'boot ok'  # receive only (text, --hex or --json lines)
serialbot-cli monitor /dev/ttyUSB0 --decode modbus-rtu # one line per message (slcan, or your .toml)
serialbot-cli send /dev/ttyUSB0 --frame template:modbus-requests --field slave=1 --field function=3 --field register=0 --field 'count or value=2'  # build a frame, CRC worked out
serialbot-cli signal /dev/ttyUSB0 dtr=0 100ms dtr=1   # DTR/RTS steps, BREAK
serialbot-cli baud /dev/ttyUSB0                       # find the baud rate by listening; prints it if it is certain
serialbot-cli monitor app:COM3                        # a port the app has open, through the app
serialbot-cli run /dev/ttyUSB0 boot.txt               # a script: send, expect, wait, dtr, rts, mark …
serialbot-cli run /dev/ttyUSB0 boot.txt --runs 100  # 100 runs, then the tally (--keep-going)
serialbot-cli open /dev/ttyUSB0 -b 921600             # interactive terminal with minicom's keys (Ctrl+A Z lists them)
serialbot-cli tui /dev/ttyUSB0 /dev/ttyUSB1           # full screen: several ports, waveform, AI panel
serialbot-cli mcp serve                               # MCP server without the app; asks in the terminal
```

| `tui`: two ports, one with its waveform | `tui --mcp`: an agent's work in the AI panel |
|:---:|:---:|
| <img src="docs/images/cli-tui.png" alt="serialbot-cli tui: the session list, an esp32 board's log above a waveform of temperature and humidity, and a GPS port's NMEA sentences in a second pane"> | <img src="docs/images/cli-tui-ai.png" alt="serialbot-cli tui --mcp: the AI panel lists two allowed send_and_expect calls and asks about a write of reboot; the commands appear in the log tagged AI"> |
| **`monitor --decode modbus-rtu`** | **`run --runs 5`** |
| <img src="docs/images/cli-monitor-decode.png" alt="serialbot-cli monitor with --decode modbus-rtu: one line per Modbus message with function, slave, registers and the raw bytes, a bad CRC marked with a cross"> | <img src="docs/images/cli-run.png" alt="serialbot-cli run with --runs 5: each step of each run with its time, then runs 5, passed 5, failed 0 and the run times"> |

<details>
<summary>⌨️ <code>open</code>: the interactive terminal</summary>

<img src="docs/images/cli-open.png" width="800" alt="serialbot-cli open with --time: a board's boot log and replies with timestamps, the commands typed in the input box shown with arrows, and the status line">

</details>

- **`open`** replaces minicom/picocom: the same `Ctrl+A` letters (`X` quit, `L` log, `S` send a file, `1`/`2` DTR/RTS …), an input box with history and Ctrl+R, `/` commands with Tab completion (`/frame` builds a frame from field values), raw mode for shells and vim, and reconnecting when the device comes back. When its input or output is piped, it acts as a plain pipe.
- **`tui`** shows up to four sessions side by side or stacked (`Ctrl+A |`, `Ctrl+A -`, `Ctrl+A ←/→`, mouse), with a session list and scrollback. `Ctrl+A V` draws a waveform of the numbers in the data (`name=value`, number columns, `--plot 'temp=([0-9.]+)'`, or `--plot justfloat` for VOFA+ frames), up to six curves told apart by color *and* point shape. `--mcp` adds the AI panel, where an agent's changes are allowed with `y`/`s` or refused with `n`. `/groups <file>` shows the app's exported command groups.
- **`app:` ports** reach a port the app has open: `serialbot-cli monitor app:COM3` (or `app:<alias>`) goes through the app's MCP server, so the app keeps the port and its log while scripts send and read. The app needs its MCP server on, and it asks before each change, as it does for an AI agent.
- **Port names** given in the app work in every command, as in `serialbot-cli open host`, and `ports` shows them in a NAME column.
- **`mcp serve`** keeps its token in `cli.json` next to the app's settings; `mcp stdio` is the bridge for Claude Desktop, to `mcp serve` or, if it is not running, the app.
- Exit codes for scripts: 0 ok, 1 timeout, 2 bad arguments, 3 port busy or missing, 4 device gone.
- Messages follow the system language (English or Chinese). `serialbot-cli completions bash|zsh|fish|powershell` prints completions.

## 🗺️ Roadmap

- [x] Serial, TCP and UDP; many sessions; text / HEX, ANSI colors, encodings, frame split
- [x] Send: history, timed send, command lists, files, checksums
- [x] Signals: DTR / RTS, line states, BREAK, timed sequences
- [x] Log: search, filter, Δt, keyword highlight, save and capture
- [x] Built-in MCP server (HTTP and stdio), approvals, per-session AI access
- [x] Installers for Windows, macOS and Linux (x64 / arm64), published automatically
- [x] TCP server with several clients
- [x] Command list in its own window
- [x] Terminal mode (VT100, interactive shells)
- [x] Waveform plots of received numbers
- [x] Test sequences: send / expect scripts run N times, with a report
- [x] Frame decoding: Modbus RTU, SLCAN and your own protocols in TOML
- [x] Frame building from field values, in the app, the terminal and for AI
- [x] Port names that follow the device
- [x] Baud rate detection, in the app, the terminal and for AI
- [ ] Built-in AI assistant "Bo"
- [ ] JS scripts
- [ ] BLE

## 🛠️ Build from source

You need Rust (the version in `rust-toolchain.toml` installs itself) and Node 22+. Linux also needs some system libraries:

```sh
sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev libayatana-appindicator3-dev libudev-dev
```

```sh
cd app && npm ci && npm run tauri dev     # run the desktop app
cargo test --workspace                    # Rust tests
cd app && npm test                        # frontend tests
cargo run -p serialbot-cli -- mcp serve   # MCP server only, without a window
```

Every change ships with tests and must pass the format, clippy, test and coverage checks; see [CLAUDE.md](CLAUDE.md).

## 🤝 Feedback

Found a bug or have an idea? Open an [issue](https://github.com/jerry-token/serialbot/issues) with:

- 📷 a screenshot
- 💻 your OS
- 🔌 your USB-serial chip (CH340 / CP2102 / FT232 / CH9344 …)

Answers to common problems, such as a blue screen when a CH340 board loses power, are in the [FAQ](docs/faq.md).

For anything else, write to [support@aiany.cc](mailto:support@aiany.cc).

## 📄 License

The core is [GPL-3.0-only](LICENSE). Plugin SDKs and device-side libraries will be MIT-licensed.

Copyright © 2026 Jerry ([support@aiany.cc](mailto:support@aiany.cc), [strongwong003@gmail.com](mailto:strongwong003@gmail.com)).
The official repository is [jerry-token/serialbot](https://github.com/jerry-token/serialbot) and the official site is [serialbot.aiany.cc](https://serialbot.aiany.cc); releases come only from there.

Copies and changed versions must keep the copyright notices and say what they changed ([NOTICE](NOTICE)). The name and logo are not covered by the GPL: a fork is welcome under its own name, with a note that it is based on SerialBot ([TRADEMARKS.md](TRADEMARKS.md)).
