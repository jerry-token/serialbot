// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
// Which session the frames window shows, asked by the main window through
// local storage (both windows share it; the other one gets a storage event).

/**
 * Storage key of the session the main window asks the frames window to
 * show: `{ id, at }`, where `at` changes on every ask so that asking twice
 * for the same session still reaches a window that was switched by hand.
 */
export const FRAMES_SESSION_KEY = "serialbot.frames.session";

/** The session the main window last asked for, or null. */
export function readFramesSession(storage: Storage | null): number | null {
  try {
    const value: unknown = JSON.parse(storage?.getItem(FRAMES_SESSION_KEY) ?? "null");
    const id = (value as { id?: unknown } | null)?.id;
    return typeof id === "number" && Number.isInteger(id) ? id : null;
  } catch {
    return null;
  }
}

/** Asks the frames window (open now or opened next) to show session `id`. */
export function askFramesSession(storage: Storage | null, id: number | null): void {
  if (id === null) return;
  try {
    storage?.setItem(FRAMES_SESSION_KEY, JSON.stringify({ id, at: Date.now() }));
  } catch {
    // Without storage the window keeps its own pick.
  }
}
