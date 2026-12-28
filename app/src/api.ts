// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
// Typed access to the Rust backend (app/src-tauri/src/commands.rs).
// Components receive a `Backend` so tests can substitute a fake.

import { RELEASES_API, type AppInfo } from "./update";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { LineEnding } from "./bytes";

/** Label of the separate command-list window (see capabilities/default.json). */
export const COMMAND_WINDOW = "commands";
export const FRAMES_WINDOW = "frames";

/** Label of a session's own window (capabilities allow "session-*"). */
export function sessionWindowLabel(id: number): string {
  return `session-${id}`;
}

/**
 * The session a page shows on its own, from its URL hash ("#session=3"),
 * or null for the main window.
 */
export function pinnedSession(hash: string): number | null {
  const match = /^#session=(\d+)$/.exec(hash);
  return match ? Number(match[1]) : null;
}
import { open, save } from "@tauri-apps/plugin-dialog";
import type { SignalStep } from "./signals";

export type Parity = "none" | "odd" | "even";
export type FlowControl = "none" | "software" | "hardware";
export type SessionStateName = "open" | "disconnected" | "closed" | "failed";

/** Windows reads the tray settings before it creates the main window. */
export interface TrayPreferences {
  startHidden: boolean;
  closeToTray: boolean;
  /** Absent for Store installs or when another copy owns the login entry. */
  launchAtLogin?: boolean;
}

export type TrayChange = { startHidden: boolean } | { closeToTray: boolean } | { launchAtLogin: boolean };

/** One of this computer's IPv4 addresses (`local_addresses`). */
export interface LocalAddress {
  /** The network adapter's name, e.g. "eth0" or "Wi-Fi". */
  interface: string;
  ip: string;
  /** The adapter the default route uses: most devices reach this one. */
  defaultRoute: boolean;
  /** Docker, a VM, a VPN…: other devices usually cannot reach it. */
  virtualAdapter: boolean;
}
export interface PortInfo {
  path: string;
  kind: "usb" | "bluetooth" | "pci" | "unknown";
  vid: number | null;
  pid: number | null;
  manufacturer: string | null;
  product: string | null;
  serialNumber: string | null;
  /** The name the user gave the device, if any. */
  name?: string | null;
  /** How the name finds the device: by USB serial number in any socket, or by the socket. */
  nameBinding?: NameBinding | null;
}

export type NameBinding = "serial" | "location";

/** A name the user gave a device, with where it stands now. */
export interface PortName {
  name: string;
  binding: NameBinding;
  /** The port the device was last seen as. */
  lastPort: string;
  /**
   * `bound`: the device is `ports[0]`; `missing`: not plugged in;
   * `ambiguous`: all of `ports` report its serial number, so none gets the
   * name; `other_device`: another device is in its socket (`ports[0]`).
   */
  status: "bound" | "missing" | "ambiguous" | "other_device";
  ports: string[];
}

export interface OpenRequest {
  port: string;
  baudRate: number;
  dataBits: number;
  parity: Parity;
  stopBits: number;
  flowControl: FlowControl;
  /** A closed or lost session on the same port to continue (same tab and log). */
  session?: number;
}

export interface SessionInfo {
  id: number;
  /** Name given by an MCP client, if any. */
  alias: string | null;
  port: string;
  state: SessionStateName;
  error: string | null;
  /** Whether the port is reopened by itself after the device comes back. */
  autoReconnect: boolean;
  /** Whether AI agents (MCP) may use the session. */
  aiAccess: boolean;
  /**
   * How the port is read: serial ports get a raised thread priority
   * ("realtime" or "high") where the system allows it.
   */
  readPriority?: "normal" | "high" | "realtime";
}

export interface LogEntry {
  seq: number;
  /** Microseconds since the Unix epoch. */
  timestampUs: number;
  kind: "rx" | "tx" | "marker";
  data: number[];
  label: string | null;
  /** Whether an AI agent sent the data or set the marker. */
  ai?: boolean;
}

export interface LogChunk {
  entries: LogEntry[];
  next: number;
  missed: number;
  state: SessionStateName;
  error: string | null;
}

/** Modem line levels; `null` = unknown (output never set / input unreadable). */
export interface SignalsInfo {
  id: number;
  dtr: boolean | null;
  rts: boolean | null;
  /** False while RTS/CTS hardware flow control drives RTS. */
  rtsManual: boolean;
  cts: boolean | null;
  dsr: boolean | null;
  ri: boolean | null;
  cd: boolean | null;
}

/**
 * "raw": received bytes as they arrived; "log": timestamped lines as the
 * text view shows them; "terminal": the same as a terminal shows them (TTY
 * mode); "hex": timestamped chunks with every byte in hex.
 */
export type ExportFormat = "raw" | "log" | "terminal" | "hex";

/** State of a session's live capture to a file. */
export interface CaptureStatus {
  active: boolean;
  path: string | null;
  bytes: number;
  error: string | null;
}

/** A baud rate that made sense of what the device sent. */
export interface BaudGuess {
  baudRate: number;
  /** Whether it is all but certain. */
  sure: boolean;
  /** Share of the data that made sense, 0 to 100. */
  score: number;
  /** The start of what was received at this rate. */
  sample: string;
}

/** A session's baud rate search: where it is, or how it ended. */
export interface BaudStatus {
  running: boolean;
  /** It ended with a result (not cancelled, not failed). */
  finished: boolean;
  /** The port's own rate, which it has again after the search. */
  current: number;
  /** The rate being listened at. */
  trying: number | null;
  /** Bytes received so far, at all rates. */
  heard: number;
  /** Best first; empty until the search ends. */
  guesses: BaudGuess[];
  error: string | null;
}

/** Progress of a session's timed send. */
export interface RepeatStatus {
  running: boolean;
  sent: number;
  error: string | null;
}

/** Progress of a session's file send. */
export interface FileSendStatus {
  running: boolean;
  /** File name of the current or last send. */
  name: string | null;
  sent: number;
  total: number;
  error: string | null;
  /** "XMODEM", "XMODEM-1K", "YMODEM" or "YMODEM-128"; null for a plain send. */
  protocol?: string | null;
  /** Blocks sent again (XMODEM / YMODEM). */
  retries?: number;
}

/** A protocol the backend decodes: built in, or a file of the user's. */
export interface Protocol {
  /** `modbus-rtu`, `slcan`, or `user:<file name>`. */
  id: string;
  name: string;
  /** The protocol file, for the user's own. */
  file?: string | null;
  /** What is wrong with the file, naming the line. */
  error?: string | null;
}

/** One named part of a decoded frame. */
export interface FrameField {
  name: string;
  /** Its first byte, from the start of the frame. */
  offset: number;
  len: number;
  value: number | string | boolean | number[];
  /** The value as people read it. */
  text: string;
}

/** One decoded message (or bytes that are not one). */
export interface DecodedFrame {
  /** Its number, from 0. */
  seq: number;
  timestampUs: number;
  direction: "rx" | "tx";
  /** Its bytes as spaced hex. */
  bytes: string;
  name: string;
  summary: string;
  fields: FrameField[];
  status: "ok" | "badChecksum" | "incomplete" | "unknown";
}

/** A protocol description to edit, and the file name to save it under. */
export interface ProtocolSource {
  /** File name without `.toml`. */
  name: string;
  text: string;
}

/** A description to start a protocol from. */
/** Font families by name (`system_fonts`). */
export interface FontList {
  /** Families with a monospaced face; they keep HEX columns lined up. */
  monospace: string[];
  other: string[];
}

export interface ProtocolTemplate {
  id: string;
  /** What it is, in the asked language. */
  name: string;
  /** The TOML description. */
  text: string;
  /** Field values that build a sample frame: [name, value]. */
  sample: [string, string][];
}

/** One input of the form for building a frame. */
export interface FormField {
  name: string;
  kind: "integer" | "decimal" | "bytes" | "text";
  /** Named values to pick from: [raw value, name]. */
  values: [number, string][];
  unit: string | null;
  /** Filled in when left empty: the length, or the size of a later field. */
  fill: { kind: "length" } | { kind: "countOf"; of: string } | null;
  /** Only used when these earlier fields hold one of these values. */
  when: [string, number[]][];
  /** Several numbers. */
  array: boolean;
}

/** A frame built from field values. */
export interface BuiltFrame {
  bytes: number[];
  /** The same as spaced hex. */
  hex: string;
  /** How the description decodes it again. */
  frame: Omit<DecodedFrame, "seq"> | null;
}

/** Frames from one read. */
export interface FramesChunk {
  frames: DecodedFrame[];
  /** The number to ask for next. */
  next: number;
  /** Frames after the asked number that are no longer kept. */
  missed: number;
}

/** A failed run of a test sequence. */
export interface SequenceFailure {
  /** The run, from 1. */
  run: number;
  /** The step's line in the script. */
  line: number;
  /** The step as written. */
  source: string;
  reason: { kind: "timeout" } | { kind: "error"; message: string };
}

/** Where a session's test sequence is, and its tally so far. */
export interface SequenceStatus {
  running: boolean;
  name: string;
  /** Runs asked for; null: until stopped. */
  runs: number | null;
  done: number;
  passed: number;
  failed: number;
  /** The step running now, as written. */
  step: string | null;
  /** The first 50 failures. */
  failures: SequenceFailure[];
  fastestMs: number | null;
  slowestMs: number | null;
  /** All passed runs together (for the average). */
  passedMs: number;
  elapsedMs: number;
  /** Stopped before its last run. */
  stopped: boolean;
  /** Why it ended early: the device went away, or the port refused a step. */
  error: string | null;
  /** Whether that error was the device going away. */
  deviceGone: boolean;
}

/** How a file is sent: plain chunks, or to a bootloader. */
export type FileProtocol =
  "raw" | "xmodem" | "xmodem-1k" | "ymodem" | "ymodem-128";

export interface McpSettings {
  enabled: boolean;
  /** Preferred port; the next free one of the following nine is used if taken. */
  port: number;
  token: string;
  /** Whether the user confirms each change an agent makes. */
  confirm: boolean;
  /** "local": this computer only (127.0.0.1); "lan": also the local network (0.0.0.0). */
  listen: "local" | "lan";
}

/** An agent action waiting for the user's answer. */
export interface ApprovalRequest {
  id: number;
  /** Tool name, e.g. "io.write" or "command.call io.break". */
  tool: string;
  /** Target session; null when the agent opens a new port. */
  session: number | null;
  port: string;
  /** What is sent or changed, in one line; may be empty. */
  detail: string;
}

/** "session" also allows every later change on the same session. */
export type Decision = "once" | "session" | "deny";

export interface McpStatus {
  settings: McpSettings;
  running: boolean;
  url: string | null;
  /** URL for other computers while running on the local network, if known. */
  lanUrl: string | null;
  error: string | null;
  /** Program stdio-only MCP clients start with the argument `mcp`. */
  stdioCommand: string | null;
}

/** MCP clients SerialBot shows settings for. */
export type McpClientId =
  "claude-desktop" | "cursor" | "vscode" | "codex" | "gemini" | "opencode";

/** The settings that connect an MCP client, for the user to copy. */
export interface ClientConfig {
  /** The client's product name. */
  client: string;
  /** The file the client reads by default (it may use another). */
  path: string | null;
  /** Where the servers sit in that file, such as `mcpServers`. */
  section: string;
  /** A whole file holding only the `serialbot` entry; null with `error`. */
  snippet: string | null;
  /** Why there is no snippet. */
  error: string | null;
}

export type Unlisten = () => void;

export interface Backend {
  listPorts(): Promise<PortInfo[]>;
  /** Every name the user gave a device, with where it stands now. */
  portNames(): Promise<PortName[]>;
  /** Names the port (null removes its name); fails if another device has the name. */
  setPortName(port: string, name: string | null): Promise<void>;
  /** Forgets a name, also while its device is unplugged. */
  removePortName(name: string): Promise<void>;
  /** This computer's IPv4 addresses, best first. */
  localAddresses(): Promise<LocalAddress[]>;
  listSessions(): Promise<SessionInfo[]>;
  openSession(request: OpenRequest): Promise<SessionInfo>;
  /** Closes the session and forgets it with its log (the tab's ×). */
  closeSession(id: number): Promise<void>;
  /** Closes the port but keeps the session, its tab and log; Open continues it. */
  releaseSession(id: number): Promise<void>;
  /** Reopens the port of a disconnected or failed session; its log continues. */
  reconnectSession(id: number): Promise<void>;
  setAutoReconnect(id: number, on: boolean): Promise<void>;
  /** Lets AI agents use the session, or withholds it from them. */
  setAiAccess(id: number, allowed: boolean): Promise<void>;
  /** Called with the new port list when a device is plugged in or removed. */
  onPortsChanged(handler: (ports: PortInfo[]) => void): Promise<Unlisten>;
  /** Sends bytes; resolves to the number of the logged TX entry (not a byte count). */
  writeData(id: number, data: Uint8Array): Promise<number>;
  readLog(id: number, cursor: number, maxBytes: number): Promise<LogChunk>;
  /** Called with the full list whenever sessions are opened, closed or change state. */
  onSessionsChanged(
    handler: (sessions: SessionInfo[]) => void,
  ): Promise<Unlisten>;
  /** Called with the ids of sessions that have new log entries or a new state. */
  onLogChanged(handler: (ids: number[]) => void): Promise<Unlisten>;
  /** Asks where to save; null when the user cancels. */
  chooseSaveFile(
    defaultName: string,
    format: ExportFormat,
  ): Promise<string | null>;
  /** Asks for a file to open; null when the user cancels. */
  chooseOpenFile(): Promise<string | null>;
  /** Writes the file at `path` in chunks of `chunk` bytes, pausing `delayMs` after each. */
  /** Starts sending a file: in chunks (`raw`), or with XMODEM / YMODEM to a bootloader. */
  sendFile(
    id: number,
    path: string,
    chunk: number,
    delayMs: number,
    protocol: FileProtocol,
  ): Promise<FileSendStatus>;
  stopFileSend(id: number): Promise<FileSendStatus>;
  /** Starts a test sequence: `script` run `runs` times (null: until stopped). */
  startSequence(
    id: number,
    name: string,
    script: string,
    ending: LineEnding,
    encoding: string,
    runs: number | null,
    stopOnFail: boolean,
    gapMs: number,
  ): Promise<SequenceStatus>;
  stopSequence(id: number): Promise<SequenceStatus>;
  /** The protocols frames can be decoded as. */
  protocols(): Promise<Protocol[]>;
  /** Up to `max` frames of the session decoded as `protocol`, from number `after`. */
  readFrames(
    id: number,
    protocol: string,
    lang: "en" | "zh",
    after: number,
    max: number,
  ): Promise<FramesChunk>;
  /** The description of `id` to edit (a built-in one gives the example). */
  protocolSource(id: string): Promise<ProtocolSource>;
  /** The frames a description makes of `hex`, or its mistake. Saves nothing. */
  previewProtocol(text: string, hex: string, lang: "en" | "zh"): Promise<Omit<DecodedFrame, "seq">[]>;
  /** Saves a description as `<name>.toml` in the protocols folder; its id. */
  saveProtocol(name: string, text: string): Promise<string>;
  /** Descriptions to start a protocol from, named in `lang`. */
  protocolTemplates(lang: "en" | "zh"): Promise<ProtocolTemplate[]>;
  /** The font families installed on this computer, monospaced ones apart. */
  systemFonts(): Promise<FontList>;
  /** The inputs for building frames of a description, or its mistake. */
  frameForm(text: string): Promise<FormField[]>;
  /** A frame built from field values, or the first value that does not fit. */
  buildFrame(text: string, values: Record<string, string>, lang: "en" | "zh"): Promise<BuiltFrame>;
  /** Opens the folder of protocol files (made, with an example, if new); its path. */
  openProtocolsDir(): Promise<string>;
  /** Opens (or focuses) the frames window. */
  openFramesWindow(title: string): Promise<void>;
  sequenceStatus(id: number): Promise<SequenceStatus>;
  fileSendStatus(id: number): Promise<FileSendStatus>;
  /** Writes what the session's log holds now to `path`; text is decoded as `encoding`. */
  exportLog(
    id: number,
    path: string,
    format: ExportFormat,
    encoding: string,
  ): Promise<{ bytes: number }>;
  /** Saves the log to `path` and keeps appending new entries; text is decoded as `encoding`. */
  startCapture(
    id: number,
    path: string,
    format: ExportFormat,
    encoding: string,
  ): Promise<CaptureStatus>;
  stopCapture(id: number): Promise<CaptureStatus>;
  captureStatus(id: number): Promise<CaptureStatus>;
  /** Sends `data` every `intervalMs`, `count` times or (null) until stopped. */
  /** Starts listening for the baud rate; sends nothing and changes nothing for good. */
  startBaudSearch(id: number): Promise<BaudStatus>;
  /** Cancels the search; resolves when the port has its rate back. */
  stopBaudSearch(id: number): Promise<BaudStatus>;
  baudSearchStatus(id: number): Promise<BaudStatus>;
  /** Changes the baud rate of the open port. */
  setBaudRate(id: number, baudRate: number): Promise<void>;
  startRepeat(
    id: number,
    data: Uint8Array,
    intervalMs: number,
    count: number | null,
  ): Promise<RepeatStatus>;
  stopRepeat(id: number): Promise<RepeatStatus>;
  repeatStatus(id: number): Promise<RepeatStatus>;
  /** Encodes text in a non-UTF-8 encoding (WHATWG label) for sending. */
  encodeText(text: string, encoding: string): Promise<number[]>;
  signals(id: number): Promise<SignalsInfo>;
  /** Drives DTR and/or RTS; an omitted line is left unchanged. */
  setSignals(
    id: number,
    levels: { dtr?: boolean; rts?: boolean },
  ): Promise<SignalsInfo>;
  /** Opens the command list in its own window, or brings it to the front. */
  openCommandWindow(title: string): Promise<void>;
  /**
   * Shows a session in its own window, or brings that window to the front.
   * `onClosed` runs once when a newly opened window closes (not for a window
   * that was already open).
   */
  openSessionWindow(
    id: number,
    title: string,
    onClosed: () => void,
  ): Promise<void>;
  /** Closes the window this page runs in. */
  closeWindow(): Promise<void>;
  /** This copy: its version, and whether it is a release or from the Store. */
  appInfo(): Promise<AppInfo>;
  /** Use the main window's language. Only an explicit change writes settings. */
  trayPreferences?(language: "en" | "zh", change: TrayChange | null): Promise<TrayPreferences>;
  /** GitHub's list of the latest releases (its JSON, unchecked). */
  fetchReleases(): Promise<unknown>;
  /** Opens a SerialBot web link or mail address outside the app (only the help page's links). */
  openLink(url: string): Promise<void>;
  /** Keeps the window above other windows, or stops doing so. */
  setAlwaysOnTop(on: boolean): Promise<void>;
  /** Runs a DTR/RTS sequence with pauses timed by the backend. */
  runSignals(id: number, steps: SignalStep[]): Promise<SignalsInfo>;
  /** Holds a BREAK for `ms` milliseconds (1 to 5000). */
  sendBreak(id: number, ms: number): Promise<void>;
  /** Called when the line levels of an open session change. */
  onSignalsChanged(handler: (signals: SignalsInfo) => void): Promise<Unlisten>;
  mcpStatus(): Promise<McpStatus>;
  /** Called with the new status whenever the MCP server starts, stops or changes (from any window). */
  onMcpChanged(handler: (status: McpStatus) => void): Promise<Unlisten>;
  mcpApply(settings: McpSettings): Promise<McpStatus>;
  mcpRegenerateToken(): Promise<McpStatus>;
  /** Writes SerialBot into an MCP client's settings file (keeps everything else, backs it up). */
  /** The settings for `client`; nothing is written. */
  mcpClientConfig(client: McpClientId): Promise<ClientConfig>;
  pendingApprovals(): Promise<ApprovalRequest[]>;
  answerApproval(id: number, decision: Decision): Promise<void>;
  /** Called with the whole queue whenever a request arrives or leaves. */
  onApprovalsChanged(
    handler: (queue: ApprovalRequest[]) => void,
  ): Promise<Unlisten>;
}

/** The backend inside the Tauri app. Errors reject with the message string. */
export const tauriBackend: Backend = {
  listPorts: () => invoke("list_ports"),
  portNames: () => invoke("port_names"),
  setPortName: (port, name) => invoke("set_port_name", { port, name }),
  removePortName: (name) => invoke("remove_port_name", { name }),
  localAddresses: () => invoke("local_addresses"),
  listSessions: () => invoke("list_sessions"),
  openSession: (request) => invoke("open_session", { request }),
  closeSession: (id) => invoke("close_session", { id }),
  releaseSession: (id) => invoke("release_session", { id }),
  reconnectSession: (id) => invoke("reconnect", { id }),
  setAutoReconnect: (id, on) => invoke("set_auto_reconnect", { id, on }),
  setAiAccess: (id, allowed) => invoke("set_ai_access", { id, allowed }),
  onPortsChanged: (handler) =>
    listen<PortInfo[]>("ports-changed", (event) => handler(event.payload)),
  writeData: (id, data) => invoke("write_data", { id, data: Array.from(data) }),
  readLog: (id, cursor, maxBytes) =>
    invoke("read_log", { id, cursor, maxBytes }),
  onSessionsChanged: (handler) =>
    listen<SessionInfo[]>("sessions-changed", (event) =>
      handler(event.payload),
    ),
  onLogChanged: (handler) =>
    listen<number[]>("log-changed", (event) => handler(event.payload)),
  chooseSaveFile: (defaultName, format) =>
    save({
      defaultPath: defaultName,
      filters:
        format === "raw"
          ? [{ name: "Raw data", extensions: ["bin", "txt"] }]
          : [{ name: "Log", extensions: ["log", "txt"] }],
    }),
  chooseOpenFile: async () => {
    const path = await open({ multiple: false, directory: false });
    return typeof path === "string" ? path : null;
  },
  sendFile: (id, path, chunk, delayMs, protocol) =>
    invoke("send_file", { id, path, chunk, delayMs, protocol }),
  stopFileSend: (id) => invoke("stop_file_send", { id }),
  startSequence: (
    id,
    name,
    script,
    ending,
    encoding,
    runs,
    stopOnFail,
    gapMs,
  ) =>
    invoke("start_sequence", {
      id,
      name,
      script,
      ending,
      encoding,
      runs,
      stopOnFail,
      gapMs,
    }),
  stopSequence: (id) => invoke("stop_sequence", { id }),
  protocols: () => invoke("protocols"),
  openProtocolsDir: () => invoke("open_protocols_dir"),
  protocolSource: (id) => invoke("protocol_source", { id }),
  previewProtocol: (text, hex, lang) => invoke("preview_protocol", { text, hex, lang }),
  systemFonts: () => invoke("system_fonts"),
  saveProtocol: (name, text) => invoke("save_protocol", { name, text }),
  protocolTemplates: (lang) => invoke("protocol_templates", { lang }),
  frameForm: (text) => invoke("frame_form", { text }),
  buildFrame: (text, values, lang) => invoke("build_frame", { text, values, lang }),
  readFrames: (id, protocol, lang, after, max) =>
    invoke("read_frames", { id, protocol, lang, after, max }),
  openFramesWindow: async (title) => {
    const open = await WebviewWindow.getByLabel(FRAMES_WINDOW);
    if (open) return open.setFocus();
    const window = new WebviewWindow(FRAMES_WINDOW, {
      url: "index.html#frames",
      title,
      width: 860,
      height: 600,
      minWidth: 420,
      minHeight: 320,
    });
    await new Promise<void>((resolve, reject) => {
      void window.once("tauri://created", () => resolve());
      void window.once("tauri://error", (e) => reject(String(e.payload)));
    });
  },
  sequenceStatus: (id) => invoke("sequence_status", { id }),
  fileSendStatus: (id) => invoke("file_send_status", { id }),
  exportLog: (id, path, format, encoding) =>
    invoke("export_log", { id, path, format, encoding, utcOffsetMin: utcOffsetMin() }),
  startCapture: (id, path, format, encoding) =>
    invoke("start_capture", { id, path, format, encoding, utcOffsetMin: utcOffsetMin() }),
  stopCapture: (id) => invoke("stop_capture", { id }),
  captureStatus: (id) => invoke("capture_status", { id }),
  startBaudSearch: (id) => invoke("start_baud_search", { id }),
  stopBaudSearch: (id) => invoke("stop_baud_search", { id }),
  baudSearchStatus: (id) => invoke("baud_search_status", { id }),
  setBaudRate: (id, baudRate) => invoke("set_baud_rate", { id, baudRate }),
  startRepeat: (id, data, intervalMs, count) =>
    invoke("start_repeat", { id, data: Array.from(data), intervalMs, count }),
  stopRepeat: (id) => invoke("stop_repeat", { id }),
  repeatStatus: (id) => invoke("repeat_status", { id }),
  encodeText: (text, encoding) => invoke("encode_text", { text, encoding }),
  signals: (id) => invoke("signals", { id }),
  setSignals: (id, levels) =>
    invoke("set_signals", {
      id,
      dtr: levels.dtr ?? null,
      rts: levels.rts ?? null,
    }),
  onSignalsChanged: (handler) =>
    listen<SignalsInfo>("signals-changed", (event) => handler(event.payload)),
  onMcpChanged: (handler) =>
    listen<McpStatus>("mcp-changed", (event) => handler(event.payload)),
  setAlwaysOnTop: (on) => getCurrentWindow().setAlwaysOnTop(on),
  appInfo: () => invoke("app_info"),
  trayPreferences: (language, change) => invoke("tray_preferences", { language, change }),
  fetchReleases: async () => {
    const res = await fetch(RELEASES_API, {
      headers: { Accept: "application/vnd.github+json" },
      signal: AbortSignal.timeout(15_000),
    });
    if (!res.ok) throw new Error(`GitHub: HTTP ${res.status}`);
    return res.json();
  },
  openLink: (url) => invoke("open_link", { url }),
  openCommandWindow: async (title) => {
    const open = await WebviewWindow.getByLabel(COMMAND_WINDOW);
    if (open) return open.setFocus();
    const window = new WebviewWindow(COMMAND_WINDOW, {
      url: "index.html#commands",
      title,
      width: 380,
      height: 600,
      minWidth: 300,
      minHeight: 300,
    });
    // Creation errors arrive as an event, not as a rejection.
    await new Promise<void>((resolve, reject) => {
      void window.once("tauri://created", () => resolve());
      void window.once("tauri://error", (e) => reject(String(e.payload)));
    });
  },
  openSessionWindow: async (id, title, onClosed) => {
    const label = sessionWindowLabel(id);
    const open = await WebviewWindow.getByLabel(label);
    if (open) return open.setFocus();
    const window = new WebviewWindow(label, {
      url: `index.html#session=${id}`,
      title,
      width: 900,
      height: 640,
      minWidth: 480,
      minHeight: 320,
    });
    await new Promise<void>((resolve, reject) => {
      void window.once("tauri://created", () => resolve());
      void window.once("tauri://error", (e) => reject(String(e.payload)));
    });
    void window.once("tauri://destroyed", () => onClosed());
  },
  closeWindow: () => getCurrentWindow().close(),
  runSignals: (id, steps) => invoke("run_signals", { id, steps }),
  sendBreak: (id, ms) => invoke("send_break", { id, ms }),
  mcpStatus: () => invoke("mcp_status"),
  mcpApply: (settings) => invoke("mcp_apply", { settings }),
  mcpRegenerateToken: () => invoke("mcp_regenerate_token"),
  mcpClientConfig: (client) => invoke("mcp_client_config", { client }),
  pendingApprovals: () => invoke("pending_approvals"),
  answerApproval: (id, decision) => invoke("answer_approval", { id, decision }),
  onApprovalsChanged: (handler) =>
    listen<ApprovalRequest[]>("approvals-changed", (event) =>
      handler(event.payload),
    ),
};

/** The local time zone in minutes east of UTC (as the backend expects). */
export function utcOffsetMin(date = new Date()): number {
  return -date.getTimezoneOffset();
}

/** A file name for saving a session's log, e.g. "ttyUSB0_20261118-101338.log". */
export function saveFileName(
  port: string,
  format: ExportFormat,
  now = new Date(),
): string {
  const base =
    port
      .split(/[\\/]/)
      .pop()
      ?.replace(/[^\w.-]/g, "_") || "serial";
  const p = (n: number) => String(n).padStart(2, "0");
  const stamp =
    `${now.getFullYear()}${p(now.getMonth() + 1)}${p(now.getDate())}-` +
    `${p(now.getHours())}${p(now.getMinutes())}${p(now.getSeconds())}`;
  const ext = format === "raw" ? "bin" : format === "hex" ? "txt" : "log";
  return `${base}_${stamp}.${ext}`;
}

/** Human-readable size, e.g. "12.3 KB". */
export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** The command that adds this server to Claude Code. */
export function claudeCommand(url: string, token: string): string {
  return `claude mcp add --transport http serialbot ${url} --header "Authorization: Bearer ${token}"`;
}

/**
 * Claude Desktop entry (claude_desktop_config.json) that starts
 * `serialbot mcp`, the stdio bridge to the running app.
 */
export function claudeDesktopConfig(command: string): string {
  return JSON.stringify(
    { mcpServers: { serialbot: { command, args: ["mcp"] } } },
    null,
    2,
  );
}

/** Text for a rejected backend call (Tauri rejects with plain strings). */
export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}

/** Port label for the picker, e.g. "COM3 — CP2102 (10c4:ea60)". */
export function portLabel(port: PortInfo): string {
  const device = deviceLabel(port);
  return port.name ? `${port.name} · ${device}` : device;
}

/** The port's system name, then its saved name in brackets: `COM5 (host)`. */
export function portTitle(port: Pick<PortInfo, "path" | "name">): string {
  return port.name ? `${port.path} (${port.name})` : port.path;
}

function deviceLabel(port: PortInfo): string {
  const name = port.product ?? port.manufacturer;
  const ids =
    port.vid !== null && port.pid !== null
      ? `${hex4(port.vid)}:${hex4(port.pid)}`
      : null;
  if (name && ids) return `${port.path} — ${name} (${ids})`;
  if (name) return `${port.path} — ${name}`;
  if (ids) return `${port.path} (${ids})`;
  return port.path;
}

function hex4(n: number): string {
  return n.toString(16).padStart(4, "0");
}
