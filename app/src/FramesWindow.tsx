// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { useCallback, useEffect, useRef, useState } from "react";
import {
  type Backend,
  type DecodedFrame,
  errorMessage,
  type Protocol,
  type ProtocolSource,
  type SessionInfo,
} from "./api";
import { type ChartFactory, chartThemeFromCss, loadUplotChart } from "./chart";
import { browserStorage } from "./commands";
import { PlotView } from "./components/PlotView";
import { type BuilderSource, builderSourceFor, FrameBuilder } from "./components/FrameBuilder";
import { ProtocolEditor } from "./components/ProtocolEditor";
import { MAX_SERIES, PlotData } from "./plot";
import { type Lang, strings } from "./i18n";
import { applyAppearance, loadPrefs, resolveLanguage } from "./prefs";
import { formatTime } from "./timefmt";
import { FRAMES_SESSION_KEY, readFramesSession } from "./framesSession";

interface Props {
  backend: Backend;
  lang: Lang;
  storage?: Storage | null;
  /** Draws the chart of plotted fields (uPlot unless a test gives another). */
  createChart?: ChartFactory;
  /** Copies text to the clipboard. */
  copy?: (text: string) => Promise<void>;
}

const clipboardCopy = (text: string) => navigator.clipboard.writeText(text);

/** Frames this window keeps; older ones scroll away. */
export const KEEP_FRAMES = 5000;
/** Rows drawn at once (the newest of the matching frames). */
export const SHOWN_ROWS = 1000;
/** Frames asked for per read. */
const READ_FRAMES = 1000;
/** After data arrives, read once more this much later, for messages the
 * decoder only ends after a quiet gap. */
const SETTLE_MS = 300;
/** Key in local storage for the chosen protocol. */
export const PROTOCOL_KEY = "serialbot.frames.protocol";

export { FRAMES_SESSION_KEY } from "./framesSession";

function readProtocol(storage: Storage | null): string | null {
  try {
    return storage?.getItem(PROTOCOL_KEY) ?? null;
  } catch {
    return null;
  }
}

function writeProtocol(storage: Storage | null, id: string): void {
  try {
    storage?.setItem(PROTOCOL_KEY, id);
  } catch {
    // Not kept for next time: nothing else changes.
  }
}

/** The numbers of `frame`'s fields named in `plotted`, as one point. */
function sampleOf(frame: DecodedFrame, plotted: readonly string[]): Map<string, number> {
  const sample = new Map<string, number>();
  for (const field of frame.fields) {
    if (typeof field.value === "number" && plotted.includes(field.name)) {
      sample.set(field.name, field.value);
    }
  }
  return sample;
}

const MARKS: Record<DecodedFrame["status"], string> = {
  ok: "✓",
  badChecksum: "✗",
  incomplete: "…",
  unknown: "?",
};

/**
 * Decoded frames in their own window: pick a session (open or closed: its
 * log stays) and a protocol; every message the port sent or received is a
 * row, newest at the bottom. A row opens its fields with the bytes each one
 * takes. Decoding happens in the backend, which reads the whole log, so
 * choosing a protocol later still shows what came before.
 */
export function FramesWindow({
  backend,
  lang,
  storage = browserStorage(),
  createChart = loadUplotChart,
  copy = clipboardCopy,
}: Props) {
  const [prefs, setPrefs] = useState(() => loadPrefs(storage));
  const uiLang = resolveLanguage(prefs.language, lang);
  const t = strings(uiLang);
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  const [target, setTarget] = useState<number | null>(() => readFramesSession(storage));
  const [protocols, setProtocols] = useState<Protocol[]>([]);
  const [protocol, setProtocol] = useState<string | null>(() => readProtocol(storage));
  const [frames, setFrames] = useState<DecodedFrame[]>([]);
  const [missed, setMissed] = useState(0);
  const [selected, setSelected] = useState<number | null>(null);
  const [filter, setFilter] = useState("");
  const [error, setError] = useState<string | null>(null);
  // Bumped when the window comes back into focus: a protocol file may have
  // been edited meanwhile.
  const [reload, setReload] = useState(0);
  const [editing, setEditing] = useState<ProtocolSource | null>(null);
  const [building, setBuilding] = useState<BuilderSource | null>(null);
  // Fields drawn as curves, by name; every frame with a number there adds
  // a point.
  const [plotted, setPlotted] = useState<string[]>([]);
  const plot = useRef(new PlotData(KEEP_FRAMES));
  const plottedUpTo = useRef<{ key: string; seq: number }>({ key: "", seq: -1 });
  const next = useRef(0);
  const reading = useRef(false);
  const again = useRef(false);
  const list = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);

  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key === "serialbot.preferences") setPrefs(loadPrefs(storage));
      if (e.key === FRAMES_SESSION_KEY) {
        const id = readFramesSession(storage);
        if (id !== null) setTarget(id);
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, [storage]);

  useEffect(() => {
    const dark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? false;
    applyAppearance(document.documentElement, prefs, dark);
  }, [prefs]);

  const applySessions = useCallback((all: SessionInfo[]) => setSessions(all), []);
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let gone = false;
    void backend.onSessionsChanged(applySessions).then((u) => (gone ? u() : (unlisten = u)));
    backend.listSessions().then(applySessions, (e: unknown) => setError(errorMessage(e)));
    const refresh = () =>
      backend.protocols().then(setProtocols, (e: unknown) => setError(errorMessage(e)));
    void refresh();
    const onFocus = () => {
      void refresh();
      setReload((n) => n + 1);
    };
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("focus", onFocus);
      gone = true;
      unlisten?.();
    };
  }, [backend, applySessions]);

  // Keep the pick while that session exists; otherwise the first open one.
  const picked =
    sessions.find((s) => s.id === target) ??
    sessions.find((s) => s.state === "open") ??
    sessions[0] ??
    null;
  const chosen = protocols.find((p) => p.id === protocol) ?? protocols[0] ?? null;
  const sessionId = picked?.id ?? null;
  const protocolId = chosen?.id ?? null;
  const frameLang = uiLang === "zh" ? "zh" : "en";
  // A file of the user's is read again after the window comes back.
  const version = chosen?.file ? reload : 0;

  // Reads every frame after the last one, then again if asked meanwhile.
  const read = useCallback(async () => {
    if (sessionId === null || protocolId === null) return;
    if (reading.current) {
      again.current = true;
      return;
    }
    reading.current = true;
    try {
      let more = true;
      while (more) {
        const chunk = await backend.readFrames(
          sessionId,
          protocolId,
          frameLang,
          next.current,
          READ_FRAMES,
        );
        next.current = chunk.next;
        if (chunk.missed > 0) setMissed((m) => m + chunk.missed);
        if (chunk.frames.length > 0) {
          setFrames((all) => [...all, ...chunk.frames].slice(-KEEP_FRAMES));
        }
        more = chunk.frames.length === READ_FRAMES || again.current;
        again.current = false;
      }
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      reading.current = false;
    }
  }, [backend, sessionId, protocolId, frameLang]);

  // A new session, protocol, language or protocol file: start from the
  // first frame.
  useEffect(() => {
    void version;
    next.current = 0;
    atBottom.current = true;
    setFrames([]);
    setMissed(0);
    setSelected(null);
    void read();
  }, [read, version]);

  // New data: read now, and once more after the decoder's gap.
  useEffect(() => {
    if (sessionId === null) return undefined;
    let settle: ReturnType<typeof setTimeout> | undefined;
    let unlisten: (() => void) | null = null;
    let gone = false;
    void backend
      .onLogChanged((ids) => {
        if (!ids.includes(sessionId)) return;
        void read();
        clearTimeout(settle);
        settle = setTimeout(() => void read(), SETTLE_MS);
      })
      .then((u) => (gone ? u() : (unlisten = u)));
    return () => {
      gone = true;
      clearTimeout(settle);
      unlisten?.();
    };
  }, [backend, sessionId, read]);

  // Follow new rows while the list is scrolled to the bottom.
  useEffect(() => {
    const el = list.current;
    if (el && atBottom.current) el.scrollTop = el.scrollHeight;
  }, [frames]);

  // Points for new frames; everything again when the fields change or the
  // frames start over.
  useEffect(() => {
    const key = plotted.join("\n");
    const done = plottedUpTo.current;
    // The frames start over with an empty list (new session or protocol).
    const fresh = done.key !== key || frames.length === 0;
    if (fresh) plot.current.clear();
    let last = fresh ? -1 : done.seq;
    if (plotted.length > 0) {
      for (const f of frames) {
        if (f.seq <= last) continue;
        const sample = sampleOf(f, plotted);
        if (sample.size > 0) plot.current.addSample(sample, f.timestampUs);
      }
    }
    last = frames.at(-1)?.seq ?? -1;
    plottedUpTo.current = { key, seq: last };
  }, [frames, plotted]);

  const togglePlot = (name: string) =>
    setPlotted((all) =>
      all.includes(name)
        ? all.filter((n) => n !== name)
        : all.length < MAX_SERIES
          ? [...all, name]
          : all,
    );

  const startEditing = () => {
    if (!chosen) return;
    backend.protocolSource(chosen.id).then(setEditing, (e: unknown) => setError(errorMessage(e)));
  };

  if (editing) {
    return (
      <div className="frames-window">
        <ProtocolEditor
          t={t}
          backend={backend}
          lang={frameLang}
          source={editing}
          onSaved={(id) => {
            void backend.protocols().then(setProtocols, (e: unknown) => setError(errorMessage(e)));
            setProtocol(id);
            writeProtocol(storage, id);
            setReload((n) => n + 1);
          }}
          onClose={() => setEditing(null)}
        />
      </div>
    );
  }

  const needle = filter.trim().toLowerCase();
  const matching = needle
    ? frames.filter((f) =>
        `${f.name} ${f.summary} ${f.bytes}`.toLowerCase().includes(needle),
      )
    : frames;
  const shown = matching.slice(-SHOWN_ROWS);
  const bad = frames.filter((f) => f.status !== "ok").length;
  const detail = frames.find((f) => f.seq === selected) ?? null;

  return (
    <div className="frames-window">
      <div className="frames-bar">
        <label>
          {t.framesPort}
          <select
            aria-label={t.framesPort}
            value={picked?.id ?? ""}
            disabled={sessions.length === 0}
            onChange={(e) => setTarget(Number(e.target.value))}
          >
            {sessions.map((s) => (
              <option key={s.id} value={s.id}>
                {s.alias ? `${s.alias} (${s.port})` : s.port}
              </option>
            ))}
          </select>
        </label>
        <label>
          {t.framesProtocol}
          <select
            aria-label={t.framesProtocol}
            value={chosen?.id ?? ""}
            onChange={(e) => {
              setProtocol(e.target.value);
              writeProtocol(storage, e.target.value);
            }}
          >
            {protocols.map((p) => (
              <option key={p.id} value={p.id}>
                {p.error ? t.protocolBroken(p.name) : p.name}
              </option>
            ))}
          </select>
        </label>
        <button
          type="button"
          className="chip"
          title={t.protocolFilesHint}
          onClick={() =>
            backend.openProtocolsDir().then(
              () => setError(null),
              (e: unknown) => setError(errorMessage(e)),
            )
          }
        >
          {t.protocolFiles}
        </button>
        <button type="button" className="chip edit-protocol" title={t.editProtocolHint} onClick={startEditing}>
          {t.editProtocol}
        </button>
        <button
          type="button"
          className="chip build-frame"
          title={t.buildFrameHint}
          aria-pressed={building !== null}
          onClick={() =>
            setBuilding(building ? null : builderSourceFor(chosen?.id ?? null, protocols))
          }
        >
          {t.buildFrame}
        </button>
        <input
          className="grow"
          type="search"
          aria-label={t.framesFilter}
          placeholder={t.framesFilter}
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        />
        <span className="muted">{t.framesCount(frames.length, bad)}</span>
      </div>
      {building && (
        <FrameBuilder
          t={t}
          backend={backend}
          lang={frameLang}
          protocols={protocols}
          initial={building}
          session={
            picked && picked.state === "open"
              ? { id: picked.id, label: picked.alias ? `${picked.alias} (${picked.port})` : picked.port }
              : null
          }
          copy={copy}
          onClose={() => setBuilding(null)}
        />
      )}
      {sessions.length === 0 && <p className="muted">{t.framesNoPort}</p>}
      {sessions.length > 0 && frames.length === 0 && <p className="muted">{t.framesNone}</p>}
      {missed > 0 && <p className="muted">{t.framesMissed(missed)}</p>}
      {chosen?.error && <p className="error">{chosen.error}</p>}
      {plotted.length > 0 && (
        <section className="frames-plot" aria-label={t.framesPlot}>
          <p className="muted">
            {t.framesPlot}:{" "}
            {plotted.map((name) => (
              <button
                key={name}
                type="button"
                className="chip"
                aria-pressed
                aria-label={t.plotField(name)}
                onClick={() => togglePlot(name)}
              >
                {name} ×
              </button>
            ))}
          </p>
          <PlotView
            data={plot.current}
            createChart={createChart}
            theme={chartThemeFromCss(getComputedStyle(document.documentElement))}
            emptyText={{ text: t.framesPlotEmpty, justfloat: t.framesPlotEmpty }}
            label={t.framesPlot}
            onError={setError}
          />
        </section>
      )}
      <div
        className="frames-list"
        ref={list}
        onScroll={(e) => {
          const el = e.currentTarget;
          atBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
        }}
      >
        <table className="frames-table">
          <thead>
            <tr>
              <th aria-label={t.frameStatus.ok} />
              <th>{t.frameTime}</th>
              <th>{t.frameDirection}</th>
              <th>{t.frameName}</th>
              <th>{t.frameSummary}</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((f) => (
              <tr
                key={f.seq}
                className={`frame st-${f.status}${f.seq === selected ? " selected" : ""}`}
                aria-selected={f.seq === selected}
                onClick={() => setSelected(f.seq === selected ? null : f.seq)}
              >
                <td className="mark" title={t.frameStatus[f.status]}>
                  {MARKS[f.status]}
                </td>
                <td className="time">{formatTime(f.timestampUs)}</td>
                <td className={`dir ${f.direction}`}>{f.direction.toUpperCase()}</td>
                <td className="name">{f.name}</td>
                <td className="summary">{f.summary}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {detail && (
        <section className="frame-detail" aria-label={detail.name}>
          <p>
            <strong>{detail.name}</strong>{" "}
            <span className={detail.status === "ok" ? "ok" : "error"}>
              {MARKS[detail.status]} {t.frameStatus[detail.status]}
            </span>
          </p>
          <code className="frame-bytes">{detail.bytes}</code>
          {detail.fields.length > 0 && (
            <table className="frame-fields">
              <thead>
                <tr>
                  <th>{t.frameField}</th>
                  <th>{t.frameValue}</th>
                  <th>{t.frameBytes}</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {detail.fields.map((field) => (
                  <tr key={`${field.offset}-${field.name}`}>
                    <td>{field.name}</td>
                    <td>{field.text}</td>
                    <td className="frame-bytes">
                      {detail.bytes
                        .split(" ")
                        .slice(field.offset, field.offset + field.len)
                        .join(" ")}
                    </td>
                    <td>
                      {typeof field.value === "number" && (
                        <button
                          type="button"
                          className="chip"
                          aria-pressed={plotted.includes(field.name)}
                          aria-label={t.plotField(field.name)}
                          title={t.plotField(field.name)}
                          onClick={() => togglePlot(field.name)}
                        >
                          ∿
                        </button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>
      )}
      {error && (
        <p className="error" role="status">
          {error}
        </p>
      )}
    </div>
  );
}
