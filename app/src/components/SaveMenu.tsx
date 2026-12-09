// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { useState } from "react";
import type { CaptureStatus, ExportFormat } from "../api";
import { formatBytes } from "../api";
import type { Strings } from "../i18n";
import { SaveIcon } from "./icons";
import { Popover } from "./Popover";

interface Props {
  t: Strings;
  /** Disabled when no session is selected. */
  enabled: boolean;
  /** The session is in TTY mode: logs are saved as the terminal shows them. */
  tty: boolean;
  /** Hex view is on: the format starts as hex. */
  hexView: boolean;
  capture: CaptureStatus | null;
  /** Each returns a message to show, or null (e.g. the dialog was cancelled). */
  onExport: (format: ExportFormat) => Promise<string | null>;
  onStartCapture: (format: ExportFormat) => Promise<string | null>;
  onStopCapture: () => Promise<string | null>;
}

/** The formats offered; "log" becomes "terminal" for a session in TTY mode. */
type Choice = "log" | "hex" | "raw";

/** Saving the selected session's log: once, or continuously. */
export function SaveMenu({
  t,
  enabled,
  tty,
  hexView,
  capture,
  onExport,
  onStartCapture,
  onStopCapture,
}: Props) {
  // Until a format is chosen, it follows the view: hex for hex data.
  const [chosen, setChosen] = useState<Choice | null>(null);
  const choice: Choice = chosen ?? (hexView ? "hex" : "log");
  const format: ExportFormat = choice === "log" && tty ? "terminal" : choice;
  const [note, setNote] = useState<string | null>(null);
  const active = capture?.active === true;
  const run = (action: () => Promise<string | null>) => {
    setNote(null);
    action().then(setNote, (e: unknown) => setNote(String(e)));
  };

  return (
    <Popover
      label={t.save}
      className={`icon-button${active ? " recording" : ""}`}
      alignRight
      button={<SaveIcon size={16} />}
    >
      <label>
        {t.saveFormat}
        <select
          aria-label={t.saveFormat}
          value={choice}
          disabled={active}
          onChange={(e) => setChosen(e.target.value as Choice)}
        >
          <option value="log">{t.formatLog}</option>
          <option value="hex">{t.formatHex}</option>
          <option value="raw">{t.formatRaw}</option>
        </select>
      </label>
      {choice === "log" && tty && <span className="muted capture-path">{t.formatLogTty}</span>}
      {choice === "hex" && <span className="muted capture-path">{t.formatHexHint}</span>}
      <div className="popover-stack">
        <button type="button" disabled={!enabled} onClick={() => run(() => onExport(format))}>
          {t.exportNow}
        </button>
        {active ? (
          <button type="button" className="danger" onClick={() => run(onStopCapture)}>
            {t.stopCapture}
          </button>
        ) : (
          <button
            type="button"
            title={t.captureHint}
            disabled={!enabled}
            onClick={() => run(() => onStartCapture(format))}
          >
            {t.startCapture}
          </button>
        )}
        {active && capture?.path && (
          <span className="muted capture-path">
            {capture.path} · {formatBytes(capture.bytes)}
          </span>
        )}
        {note && <span className="note capture-path">{note}</span>}
      </div>
    </Popover>
  );
}
