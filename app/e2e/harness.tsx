// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
// The app with a fake backend in a plain browser, for e2e/layout.spec.ts:
// one USB port that opens, an MCP server that is off, everything else idle.
import { createRoot } from "react-dom/client";
import { App } from "../src/App";
import { pinnedSession } from "../src/api";
import { FramesWindow } from "../src/FramesWindow";
import type {
  Backend,
  BaudStatus,
  SequenceStatus,
  DecodedFrame,
  McpStatus,
  PortInfo,
  PortName,
  SessionInfo,
  SignalsInfo,
  TrayChange,
} from "../src/api";
import { detectLang } from "../src/i18n";
import "../src/styles.css";

// The frames window starts with a session to decode.
let open = window.location.hash === "#frames";

// `?busy`: a session window (`#session=1`) on a long port name, read at
// real-time priority, after a few hundred kilobytes each way.
const busy = new URLSearchParams(location.search).has("busy");
// `?lines`: an open session whose log has a few text lines.
const textLines = new URLSearchParams(location.search).has("lines");
if (busy || textLines) open = true;
let logRead = false;

const session = (): SessionInfo => ({
  id: 1,
  alias: busy ? "esp32-s3-devkitc" : null,
  port: busy ? "/dev/tty.usbserial-A50285BI" : "COM3",
  state: open ? "open" : "closed",
  error: null,
  autoReconnect: true,
  aiAccess: true,
  ...(busy ? { readPriority: "realtime" as const } : {}),
});

// `?names`: the port has a long name, and three names are not bound.
const named = new URLSearchParams(location.search).has("names");

const port: PortInfo = {
  path: "COM3",
  kind: "usb",
  vid: 0x1a86,
  pid: 0x7523,
  manufacturer: "wch.cn",
  product: "USB-SERIAL CH340",
  serialNumber: null,
  ...(named ? { name: "主机-ESP32-S3-DevKitC-左边那块", nameBinding: "location" as const } : {}),
};

const portNames: PortName[] = named
  ? [
      {
        name: "主机-ESP32-S3-DevKitC-左边那块",
        binding: "location",
        lastPort: "COM3",
        status: "bound",
        ports: ["COM3"],
      },
      { name: "gateway", binding: "serial", lastPort: "COM12", status: "missing", ports: [] },
      {
        name: "modbus-slave-left-rack",
        binding: "serial",
        lastPort: "/dev/tty.usbserial-A50285BI",
        status: "ambiguous",
        ports: ["/dev/tty.usbserial-A50285BI", "/dev/tty.usbserial-A50285BJ"],
      },
      { name: "电源板", binding: "location", lastPort: "COM9", status: "other_device", ports: ["COM9"] },
    ]
  : [];

const sequence: SequenceStatus = {
  running: false,
  name: "COM3",
  runs: 1000,
  done: 1000,
  passed: 990,
  failed: 10,
  step: null,
  failures: Array.from({ length: 10 }, (_, i) => ({
    run: i * 97 + 3,
    line: 12,
    source: "expect ^\\+READY firmware-version:(\\S+) build-[0-9a-f]{12}$",
    reason: { kind: "timeout" as const },
  })),
  fastestMs: 1203,
  slowestMs: 98765,
  passedMs: 990 * 1500,
  elapsedMs: 1_600_000,
  stopped: false,
  error: null,
  deviceGone: false,
};

const baudCase = new URLSearchParams(location.search).get("baud");
if (baudCase !== null) open = true;
let baudPolls = 0;
const sample = "[00:00:12.345,678] <inf> sensor: temperature=24.31 humidity=51.8 pressure=1013";
const baudStatus: BaudStatus = {
  running: false,
  finished: true,
  current: 115200,
  trying: null,
  heard: baudCase === "silent" ? 0 : 1_234_567,
  guesses:
    baudCase === "sure"
      ? [{ baudRate: 1_500_000, sure: true, score: 100, sample }]
      : baudCase === "unsure"
        ? [1_500_000, 921_600, 115_200].map((baudRate) => ({
            baudRate,
            sure: false,
            score: 80,
            sample: sample.replaceAll(" ", "_"),
          }))
        : [],
  error: null,
};

const STATUSES = ["ok", "badChecksum", "incomplete", "unknown"] as const;
const frames: DecodedFrame[] = Array.from({ length: 40 }, (_, i) => ({
  seq: i,
  timestampUs: 1_764_000_000_000_000 + i * 1000,
  direction: i % 2 === 0 ? "tx" : "rx",
  bytes: Array.from({ length: 40 }, (_, k) => ((i + k) % 256).toString(16).padStart(2, "0")).join(" "),
  name: "Read/Write Multiple Registers (17)",
  summary: "slave 247 · 0=65535 1=65535 2=65535 3=65535 4=65535 5=65535 6=65535 7=65535 …",
  fields: [
    { name: "slave", offset: 0, len: 1, value: 247, text: "247" },
    { name: "register 65535", offset: 3, len: 2, value: 65535, text: "65535 (0xFFFF)" },
    { name: "CRC", offset: 38, len: 2, value: 1, text: "0x0001, should be 0xFFFF" },
  ],
  status: STATUSES[i % 4] ?? "ok",
}));

const mcp: McpStatus = {
  settings: {
    enabled: false,
    port: 9123,
    token: "0123456789abcdef0123456789abcdef",
    confirm: true,
    listen: "local",
  },
  running: false,
  url: null,
  lanUrl: null,
  error: null,
  stdioCommand: "C:\\Program Files\\SerialBot\\serialbot.exe",
};

const signals: SignalsInfo = {
  id: 1,
  dtr: true,
  rts: true,
  rtsManual: true,
  cts: null,
  dsr: null,
  ri: null,
  cd: null,
};

const fake: Record<string, unknown> = {
  listPorts: async () => [port],
  portNames: async () => portNames,
  localAddresses: async () => [
    { interface: "eth0", ip: "192.168.1.23", defaultRoute: true, virtualAdapter: false },
    { interface: "docker0", ip: "172.17.0.1", defaultRoute: false, virtualAdapter: true },
  ],
  listSessions: async () => (open ? [session()] : []),
  openSession: async () => {
    open = true;
    return session();
  },
  readLog: async () => {
    const big = (kind: "rx" | "tx", seq: number, n: number) => ({
      seq,
      timestampUs: 1_764_000_000_000_000 + seq,
      kind,
      data: Array.from({ length: n }, () => 0x41),
      label: null,
    });
    const text = (seq: number, line: string) => ({
      seq,
      timestampUs: 1_764_000_000_000_000 + seq * 1000,
      kind: "rx" as const,
      data: [...new TextEncoder().encode(`${line}\r\n`)],
      label: null,
    });
    const entries = logRead
      ? []
      : baudCase === "garbled"
        ? [
            {
              ...text(0, ""),
              data: Array.from({ length: 2000 }, (_, i) => [0x00, 0xf8, 0x80, 0x9e][i % 4]),
            },
          ]
      : busy
        ? [big("rx", 0, 987_654), big("tx", 1, 123_456)]
        : textLines
          ? ["boot ok", "temp=24.31 hum=51.8", "uart:~$ version", "fw 1.4.2"].map((l, i) =>
              text(i, l),
            )
          : [];
    logRead = true;
    return {
      entries,
      next: entries.length,
      missed: 0,
      state: "open",
      error: null,
    };
  },
  mcpStatus: async () => mcp,
  trayPreferences: async (_language: string, change: TrayChange | null) => ({
    startHidden: false,
    closeToTray: false,
    launchAtLogin: false,
    ...change,
  }),
  // A release with a newer one out (unless `?latest`): Settings shows its dot.
  appInfo: async () => ({
    version: "0.3.0-beta.16",
    release: true,
    store: false,
    os: "windows",
    arch: "x86_64",
  }),
  // `?latest`: GitHub has nothing newer.
  fetchReleases: async () =>
    new URLSearchParams(location.search).has("latest") ? [] : [
    {
      tag_name: "v0.3.0-beta.17",
      html_url: "https://github.com/jerry-token/serialbot/releases/tag/v0.3.0-beta.17",
      prerelease: true,
      published_at: "2026-12-20T08:00:00Z",
      assets: [
        {
          name: "SerialBot_0.3.0_x64-setup.exe",
          browser_download_url:
            "https://github.com/jerry-token/serialbot/releases/download/v0.3.0-beta.17/SerialBot_0.3.0_x64-setup.exe",
        },
      ],
    },
    ],
  encodeText: async (text: string) => [...new TextEncoder().encode(text)],
  signals: async () => signals,
  setSignals: async () => signals,
  runSignals: async () => signals,
  fileSendStatus: async () => ({
    running: false,
    name: null,
    sent: 0,
    total: 0,
    error: null,
  }),
  captureStatus: async () => ({ running: false }),
  repeatStatus: async () => ({ running: false, sent: 0 }),
  // `?baud=sure|unsure|noise|silent|garbled`: how a search ends, or a log of noise.
  startBaudSearch: async () => {
    baudPolls = 0;
    return { ...baudStatus, running: true, finished: false, trying: 1_500_000, guesses: [] };
  },
  stopBaudSearch: async () => ({ ...baudStatus, finished: false, guesses: [] }),
  baudSearchStatus: async () => {
    baudPolls += 1;
    return baudPolls < 3
      ? { ...baudStatus, running: true, finished: false, trying: 1_500_000, guesses: [] }
      : baudStatus;
  },
  setBaudRate: async () => {},
  pendingApprovals: async () => [],
  // The editor: a long description and a preview of every frame.
  protocolSource: async () => ({
    name: "a-rather-long-protocol-file-name-for-the-board",
    text: `name = "Board"\n${"# a long comment line that goes on and on to test wrapping\n".repeat(30)}`,
  }),
  previewProtocol: async () => frames.slice(0, 6),
  saveProtocol: async (name: string) => `user:${name}`,
  // Font names as long as some real ones.
  systemFonts: async () => ({
    monospace: ["Cascadia Mono", "Noto Sans Mono CJK SC Regular Extra Long Family Name", "Consolas"],
    other: ["Arial", "Microsoft YaHei UI"],
  }),
  // The frame builder: a long template name and many fields.
  protocolTemplates: async () => [
    {
      id: "example",
      name: "A template with a rather long name to test the select box",
      text: 'name = "Example"\n',
      sample: [["cmd", "Temperature"]],
    },
  ],
  frameForm: async () =>
    ["len", "cmd", "a-field-with-a-long-name-that-has-to-wrap", "temp", "count", "data"].map((name, i) => ({
      name,
      kind: i === 3 ? "decimal" : i === 5 ? "bytes" : "integer",
      values: i === 1 ? [[0x81, "Temperature"]] : [],
      unit: i === 3 ? "°C" : null,
      fill: i === 0 ? { kind: "length" } : i === 4 ? { kind: "countOf", of: "data" } : null,
      when: [],
      array: false,
    })),
  buildFrame: async () => ({
    bytes: Array.from({ length: 64 }, (_, i) => i),
    hex: Array.from({ length: 64 }, (_, i) => i.toString(16).padStart(2, "0").toUpperCase()).join(" "),
    frame: frames[0],
  }),
  // Frames with long names and summaries, every status, for the frames window.
  protocols: async () => [
    { id: "modbus-rtu", name: "Modbus RTU" },
    { id: "slcan", name: "SLCAN" },
  ],
  readFrames: async (_id: number, _p: string, _l: string, after: number) => ({
    frames: after > 0 ? [] : frames,
    next: frames.length,
    missed: 0,
  }),
  // A finished sequence with long failures, so its panel is seen full.
  startSequence: async () => sequence,
  sequenceStatus: async () => sequence,
  stopSequence: async () => sequence,
  // A long path and snippet, so the layout test sees them in a small window.
  mcpClientConfig: async () => ({
    client: "Claude Desktop",
    path: "C:\\Users\\someone-with-a-long-name\\AppData\\Roaming\\Claude\\claude_desktop_config.json",
    section: "mcpServers",
    snippet: JSON.stringify(
      { mcpServers: { serialbot: { command: "C:\\Program Files\\SerialBot\\serialbot.exe", args: ["mcp"] } } },
      null,
      2,
    ),
    error: null,
  }),
};

// Anything not listed: event subscriptions do nothing, other calls resolve to null.
const backend = new Proxy(fake, {
  get: (target, key: string) =>
    target[key] ??
    (key.startsWith("on") ? async () => () => {} : async () => null),
}) as unknown as Backend;

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    window.location.hash === "#frames" ? (
      <FramesWindow backend={backend} lang={detectLang(navigator.languages)} />
    ) : (
      <App
        backend={backend}
        lang={detectLang(navigator.languages)}
        updateDelayMs={0}
        pinned={pinnedSession(window.location.hash)}
      />
    ),
  );
}
