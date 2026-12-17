// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { useEffect, useRef, useState } from "react";
import type { PortInfo, PortName } from "../api";
import { errorMessage } from "../api";
import type { Strings } from "../i18n";

interface Props {
  t: Strings;
  /** The selected port, or null when none is listed. */
  port: PortInfo | null;
  /** Every saved name, with where it stands now. */
  names: PortName[];
  /** Names the port (null removes its name); rejects with the reason. */
  onName: (port: string, name: string | null) => Promise<void>;
  /** Forgets a name whose device is not here. */
  onRemove: (name: string) => Promise<void>;
}

/**
 * Names the selected port, says how the name finds the device, and lists
 * the names no present port carries (unplugged, ambiguous or moved), each
 * with a button that forgets it.
 */
export function PortNamePanel({ t, port, names, onName, onRemove }: Props) {
  const [draft, setDraft] = useState(port?.name ?? "");
  const [error, setError] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  // Focused without scrolling: the panel may still be moving into the window.
  useEffect(() => input.current?.focus({ preventScroll: true }), []);
  useEffect(() => {
    setDraft(port?.name ?? "");
    setError(null);
  }, [port?.path, port?.name]);

  const run = async (action: () => Promise<void>) => {
    try {
      await action();
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  const unbound = names.filter((n) => n.status !== "bound");
  // A port that is not USB is known by its system name alone.
  const binding =
    port?.nameBinding === "location" && port.kind !== "usb" ? "path" : (port?.nameBinding ?? null);

  return (
    <div className="port-name">
      {port !== null && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void run(() => onName(port.path, draft.trim()));
          }}
        >
          <label>
            {t.portName} · {port.path}
            <input
              ref={input}
              value={draft}
              maxLength={32}
              placeholder={t.portNamePlaceholder}
              onChange={(e) => setDraft(e.target.value)}
            />
          </label>
          <div className="port-name-buttons">
            <button type="submit" className="primary" disabled={draft.trim() === ""}>
              {t.saveName}
            </button>
            {port.name && (
              <button type="button" onClick={() => void run(() => onName(port.path, null))}>
                {t.removeName}
              </button>
            )}
          </div>
        </form>
      )}
      {error !== null && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      <p className="muted">{binding ? t.nameBinding[binding] : t.portNameHint}</p>
      {unbound.length > 0 && (
        <div className="port-name-others">
          <h4>{t.otherNames}</h4>
          <ul>
            {unbound.map((n) => (
              <li key={n.name}>
                <div>
                  <strong>{n.name}</strong>
                  <span className="muted">
                    {n.status === "missing"
                      ? t.nameStatus.missing(n.lastPort)
                      : n.status === "ambiguous"
                        ? t.nameStatus.ambiguous(n.ports.join(", "))
                        : t.nameStatus.other_device(n.ports[0] ?? n.lastPort)}
                  </span>
                </div>
                <button type="button" onClick={() => void run(() => onRemove(n.name))}>
                  {t.removeName}
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
