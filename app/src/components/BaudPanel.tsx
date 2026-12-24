// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { useEffect } from "react";
import type { BaudStatus } from "../api";
import type { Strings } from "../i18n";

interface Props {
  t: Strings;
  /** The port is open; otherwise starting opens it first. */
  connected: boolean;
  /** The search running on the port, or its last one; null without one. */
  status: BaudStatus | null;
  /** Why the search could not start, or null. */
  error: string | null;
  onStart: () => void;
  onCancel: () => void;
  /** Changes the port to this rate. */
  onUse: (baudRate: number) => void;
  /** Whether garbled data puts a dot on the button. */
  remind: boolean;
  onRemind: (on: boolean) => void;
  /** Called while the panel is shown, so the dot goes away. */
  onSeen: () => void;
}

/** What a finished search says; null while there is nothing to say. */
function outcome(t: Strings, s: BaudStatus | null): string | null {
  if (s === null || !s.finished) return null;
  const best = s.guesses[0];
  if (!best) return s.heard === 0 ? t.baudSilent : t.baudNoise;
  if (!best.sure) return t.baudUnsure;
  return best.baudRate === s.current ? t.baudRight(best.baudRate) : t.baudFound(best.baudRate);
}

/**
 * Finds the port's baud rate when the user asks for it: starts and cancels
 * the search, and lists what was heard at each likely rate with a button
 * that switches to it. Nothing changes without that click.
 */
export function BaudPanel(props: Props) {
  const { t, connected, status, error, onSeen } = props;
  const running = status?.running === true;
  const text = outcome(t, status);
  // After every render: also when something new comes up while it is open.
  useEffect(onSeen);
  // A sure rate stands alone; possibilities are for the user to compare.
  const guesses = status?.finished
    ? status.guesses[0]?.sure
      ? status.guesses.slice(0, 1)
      : status.guesses
    : [];

  return (
    <div className="baud-panel">
      {text === null && !running && <p>{t.baudIntro}</p>}
      {running ? (
        <p role="status">
          {t.baudTrying(status.trying ?? status.current)}{" "}
          <span className="muted">{t.baudHeard(status.heard)}</span>
        </p>
      ) : (
        text !== null && <p role="status">{text}</p>
      )}
      {guesses.length > 0 && (
        <ul>
          {guesses.map((g) => (
            <li key={g.baudRate}>
              <code>{g.sample}</code>
              {g.baudRate === status?.current ? (
                <span className="muted">{t.baudCurrent(g.baudRate)}</span>
              ) : (
                <button
                  type="button"
                  className={g.sure ? "primary" : undefined}
                  onClick={() => props.onUse(g.baudRate)}
                >
                  {t.baudUse(g.baudRate)}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {(error ?? status?.error) && (
        <p className="error" role="alert">
          {error ?? status?.error}
        </p>
      )}
      {(running || text === null) && <p className="muted">{t.baudTip}</p>}
      <div className="baud-buttons">
        {running ? (
          <button type="button" onClick={props.onCancel}>
            {t.baudCancel}
          </button>
        ) : (
          <button
            type="button"
            className={text === null ? "primary" : undefined}
            onClick={props.onStart}
          >
            {text !== null ? t.baudAgain : connected ? t.baudStart : t.baudOpenStart}
          </button>
        )}
      </div>
      <label className="baud-remind">
        <input
          type="checkbox"
          checked={props.remind}
          onChange={(e) => props.onRemind(e.target.checked)}
        />
        {t.baudRemind}
      </label>
    </div>
  );
}
