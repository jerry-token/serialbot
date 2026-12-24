// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import type { BaudStatus, FlowControl, LocalAddress, Parity, PortInfo, PortName } from "../api";
import { portLabel, portTitle } from "../api";
import { CONNECTION_KINDS, type ConnectionKind } from "../endpoint";
import { useState } from "react";
import { addressWithPort, hostOptions } from "../hosts";
import type { Strings } from "../i18n";
import { BaudPanel } from "./BaudPanel";
import { ChevronIcon, GaugeIcon, RefreshIcon, TagIcon } from "./icons";
import { PortNamePanel } from "./PortNamePanel";
import { Popover } from "./Popover";

export const COMMON_BAUD_RATES = [
  1200, 2400, 4800, 9600, 19200, 38400, 57600, 74880, 115200, 230400, 460800, 921600, 1500000,
  2000000, 3000000,
];

export interface PortSettings {
  /** Serial port or one of the network endpoint kinds. */
  kind: ConnectionKind;
  port: string;
  baudRate: string;
  dataBits: number;
  parity: Parity;
  stopBits: number;
  flowControl: FlowControl;
  /** Network fields (see `endpointPath`). */
  host: string;
  netPort: string;
  localPort: string;
}

/** Short frame format, e.g. "8N1" or "7E2 · RTS/CTS". */
export function frameSummary(s: PortSettings): string {
  const parity = { none: "N", odd: "O", even: "E" }[s.parity];
  const flow = { none: "", software: " · XON/XOFF", hardware: " · RTS/CTS" }[s.flowControl];
  return `${s.dataBits}${parity}${s.stopBits}${flow}`;
}

interface Props {
  t: Strings;
  ports: PortInfo[];
  settings: PortSettings;
  onChange: (settings: PortSettings) => void;
  onRefresh: () => void;
  /**
   * The selected port already has a session: the button closes it, and the
   * settings (which only apply when opening) are locked.
   */
  connected: boolean;
  busy: boolean;
  onOpen: () => void;
  onClose: () => void;
  /** This computer's addresses, best first. */
  localAddresses: LocalAddress[];
  /** Hosts used before, newest first. */
  recentHosts: string[];
  /** Lists this computer's addresses again. */
  onRefreshAddresses: () => void;
  /** Copies text to the clipboard. */
  onCopy: (text: string) => Promise<void>;
  /** Every name the user gave a device. */
  portNames: PortName[];
  /** Names a port (null removes its name); rejects with the reason. */
  onNamePort: (port: string, name: string | null) => Promise<void>;
  /** Forgets a name whose device is not here. */
  onRemoveName: (name: string) => Promise<void>;
  /** Loads the saved names again (when the name panel opens). */
  onLoadNames: () => void;
  /** Finding the baud rate of the port shown here. */
  baud: BaudSearch;
}

/** The baud rate button and its panel; see {@link BaudPanel}. */
export interface BaudSearch {
  status: BaudStatus | null;
  error: string | null;
  /** Why the button has a dot: garbled data, or a search that ended. */
  news: "garbled" | "ready" | null;
  remind: boolean;
  onStart: () => void;
  onCancel: () => void;
  onUse: (baudRate: number) => void;
  onRemind: (on: boolean) => void;
  onSeen: () => void;
}

/**
 * Where other devices can reach this computer: its addresses with the
 * port, each with its adapter's name and a copy button.
 */
function LocalAddressList(props: {
  t: Strings;
  addresses: LocalAddress[];
  port: string;
  udp: boolean;
  onRefresh: () => void;
  onCopy: (text: string) => Promise<void>;
}) {
  const { t, addresses, port, udp } = props;
  const [copied, setCopied] = useState<string | null>(null);
  const copy = (text: string) =>
    props.onCopy(text).then(
      () => setCopied(text),
      () => setCopied(null),
    );
  return (
    <div className="local-addresses">
      <div className="local-addresses-head">
        <span>{udp ? t.reachUdp : t.reachTcp}</span>
        <button
          type="button"
          className="icon-button"
          aria-label={t.refresh}
          title={t.refresh}
          onClick={props.onRefresh}
        >
          <RefreshIcon size={14} />
        </button>
      </div>
      {addresses.length === 0 ? (
        <p className="muted">{t.noAddresses}</p>
      ) : (
        <ul>
          {addresses.map((a) => {
            const text = addressWithPort(a.ip, port);
            return (
              <li key={a.ip} className={a.virtualAdapter ? "muted" : undefined}>
                <code>{text}</code>
                <span className="muted">
                  {a.interface}
                  {a.defaultRoute && ` · ${t.defaultRoute}`}
                  {a.virtualAdapter && ` · ${t.virtualAdapter}`}
                </span>
                <button
                  type="button"
                  aria-label={`${t.copy} ${text}`}
                  onClick={() => void copy(text)}
                >
                  {copied === text ? t.copied : t.copy}
                </button>
              </li>
            );
          })}
        </ul>
      )}
      {udp && port.trim() === "" && <p className="muted">{t.udpPortLater}</p>}
    </div>
  );
}

/**
 * One compact row: connection type, then port, baud and frame format (in a
 * popover) for serial ports, or host and port fields for network
 * endpoints; then open/close.
 */
export function ConnectionBar(props: Props) {
  const { t, ports, settings, onChange, connected, busy, baud } = props;
  const set = <K extends keyof PortSettings>(key: K, value: PortSettings[K]) =>
    onChange({ ...settings, [key]: value });
  const selected = ports.find((p) => p.path === settings.port) ?? null;

  return (
    <div className="toolbar">
      <select
        aria-label={t.connectionKind}
        title={t.connectionKind}
        className="kind-select"
        value={settings.kind}
        disabled={connected}
        onChange={(e) => set("kind", e.target.value as ConnectionKind)}
      >
        {CONNECTION_KINDS.map((k) => (
          <option key={k} value={k}>
            {t.kindNames[k]}
          </option>
        ))}
      </select>
      {settings.kind === "serial" ? (
        <>
          <select
            aria-label={t.port}
            title={selected ? portTitle(selected) : t.port}
            className="port-select"
            value={settings.port}
            onChange={(e) => set("port", e.target.value)}
          >
            {ports.length === 0 && settings.port === "" && <option value="">{t.noPorts}</option>}
            {/* An open port the system does not list (e.g. a virtual one) is still shown. */}
            {settings.port !== "" && !ports.some((p) => p.path === settings.port) && (
              <option value={settings.port}>{settings.port}</option>
            )}
            {ports.map((p) => (
              <option key={p.path} value={p.path}>
                {portLabel(p)}
              </option>
            ))}
          </select>
          <button
            type="button"
            className="icon-button"
            aria-label={t.refresh}
            title={t.refresh}
            onClick={props.onRefresh}
          >
            <RefreshIcon size={16} />
          </button>
          <Popover
            label={t.namePort}
            className="icon-button name-button"
            button={<TagIcon size={16} />}
            onOpen={props.onLoadNames}
          >
            <PortNamePanel
              t={t}
              port={selected}
              names={props.portNames}
              onName={props.onNamePort}
              onRemove={props.onRemoveName}
            />
          </Popover>
          <input
            aria-label={t.baudRate}
            title={t.baudRate}
            className="baud"
            list="baud-rates"
            inputMode="numeric"
            value={settings.baudRate}
            disabled={connected}
            onChange={(e) => set("baudRate", e.target.value)}
          />
          <datalist id="baud-rates">
            {COMMON_BAUD_RATES.map((rate) => (
              <option key={rate} value={rate} />
            ))}
          </datalist>
          <Popover
            label={t.detectBaud}
            title={
              baud.news === "garbled"
                ? t.baudGarbled
                : baud.news === "ready"
                  ? t.baudReady
                  : baud.status?.running
                    ? t.baudTrying(baud.status.trying ?? baud.status.current)
                    : t.detectBaud
            }
            className={`icon-button baud-button${baud.status?.running ? " searching" : ""}`}
            disabled={settings.port === ""}
            button={
              <>
                <GaugeIcon size={16} />
                {baud.news !== null && <span className="badge-dot" />}
              </>
            }
          >
            {(close) => (
              <BaudPanel
                t={t}
                connected={connected}
                status={baud.status}
                error={baud.error}
                onStart={baud.onStart}
                onCancel={baud.onCancel}
                onUse={(rate) => {
                  close();
                  baud.onUse(rate);
                }}
                remind={baud.remind}
                onRemind={baud.onRemind}
                onSeen={baud.onSeen}
              />
            )}
          </Popover>
          <Popover
            label={t.frameSettings}
            className="frame-button"
            button={
              <>
                {frameSummary(settings)}
                <ChevronIcon size={14} />
              </>
            }
          >
            <label>
              {t.dataBits}
              <select
                aria-label={t.dataBits}
                value={settings.dataBits}
                disabled={connected}
                onChange={(e) => set("dataBits", Number(e.target.value))}
              >
                {[8, 7, 6, 5].map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </select>
            </label>
            <label>
              {t.parity}
              <select
                aria-label={t.parity}
                value={settings.parity}
                disabled={connected}
                onChange={(e) => set("parity", e.target.value as Parity)}
              >
                <option value="none">{t.parityNone}</option>
                <option value="odd">{t.parityOdd}</option>
                <option value="even">{t.parityEven}</option>
              </select>
            </label>
            <label>
              {t.stopBits}
              <select
                aria-label={t.stopBits}
                value={settings.stopBits}
                disabled={connected}
                onChange={(e) => set("stopBits", Number(e.target.value))}
              >
                <option value={1}>1</option>
                <option value={2}>2</option>
              </select>
            </label>
            <label>
              {t.flowControl}
              <select
                aria-label={t.flowControl}
                value={settings.flowControl}
                disabled={connected}
                onChange={(e) => set("flowControl", e.target.value as FlowControl)}
              >
                <option value="none">{t.flowNone}</option>
                <option value="software">{t.flowSoftware}</option>
                <option value="hardware">{t.flowHardware}</option>
              </select>
            </label>
          </Popover>
        </>
      ) : (
        <>
          {settings.kind !== "tcp-server" && (
            <>
              <input
                aria-label={t.host}
                title={t.host}
                className="host"
                placeholder="192.168.1.10"
                list="net-hosts"
                value={settings.host}
                disabled={connected}
                onChange={(e) => set("host", e.target.value)}
              />
              <datalist id="net-hosts">
                {hostOptions(props.recentHosts, props.localAddresses).map((o) => (
                  <option
                    key={o.value}
                    value={o.value}
                    label={
                      o.source === "recent"
                        ? t.recentHost
                        : o.source === "local"
                          ? `${t.thisComputer} · ${o.interface}`
                          : t.thisComputer
                    }
                  />
                ))}
              </datalist>
            </>
          )}
          <input
            aria-label={settings.kind === "tcp-server" ? t.listenPort : t.netPort}
            title={settings.kind === "tcp-server" ? t.listenPort : t.netPort}
            className="net-port"
            inputMode="numeric"
            placeholder={settings.kind === "tcp-server" ? t.listenPort : t.netPort}
            value={settings.netPort}
            disabled={connected}
            onChange={(e) => set("netPort", e.target.value)}
          />
          {settings.kind === "udp" && (
            <input
              aria-label={t.localPort}
              title={t.localPort}
              className="net-port"
              inputMode="numeric"
              placeholder={`${t.localPort} (${t.optional})`}
              value={settings.localPort}
              disabled={connected}
              onChange={(e) => set("localPort", e.target.value)}
            />
          )}
          {settings.kind !== "tcp" && (
            <Popover
              label={t.localAddresses}
              className="addresses-button"
              button={
                <>
                  {t.localAddresses}
                  <ChevronIcon size={14} />
                </>
              }
            >
              <LocalAddressList
                t={t}
                addresses={props.localAddresses}
                port={settings.kind === "udp" ? settings.localPort : settings.netPort}
                udp={settings.kind === "udp"}
                onRefresh={props.onRefreshAddresses}
                onCopy={props.onCopy}
              />
            </Popover>
          )}
        </>
      )}
      {connected ? (
        <button type="button" className="danger" onClick={props.onClose} disabled={busy}>
          {t.close}
        </button>
      ) : (
        <button
          type="button"
          className="primary"
          onClick={props.onOpen}
          disabled={busy || (settings.kind === "serial" && settings.port === "")}
        >
          {t.open}
        </button>
      )}
    </div>
  );
}
