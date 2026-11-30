// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { describe, expect, it } from "vitest";
import { FRAMES_SESSION_KEY, askFramesSession, readFramesSession } from "./framesSession";

function storage(): Storage {
  const items = new Map<string, string>();
  return {
    get length() {
      return items.size;
    },
    clear: () => items.clear(),
    getItem: (k) => items.get(k) ?? null,
    key: (i) => [...items.keys()][i] ?? null,
    removeItem: (k) => void items.delete(k),
    setItem: (k, v) => void items.set(k, v),
  };
}

describe("frames session", () => {
  it("round-trips, and changes on every ask", () => {
    const s = storage();
    expect(readFramesSession(s)).toBeNull();
    askFramesSession(s, 3);
    expect(readFramesSession(s)).toBe(3);
    const first = s.getItem(FRAMES_SESSION_KEY);
    askFramesSession(s, null);
    expect(readFramesSession(s)).toBe(3);
    const later = Date.now;
    Date.now = () => later() + 1000;
    askFramesSession(s, 3);
    Date.now = later;
    expect(s.getItem(FRAMES_SESSION_KEY)).not.toBe(first);
  });

  it("ignores bad values and missing storage", () => {
    const s = storage();
    for (const bad of ["{", "null", '{"id":"3"}', '{"id":1.5}', "[]"]) {
      s.setItem(FRAMES_SESSION_KEY, bad);
      expect(readFramesSession(s)).toBeNull();
    }
    expect(readFramesSession(null)).toBeNull();
    const full = { ...storage(), setItem: () => { throw new Error("full"); } } as Storage;
    expect(() => askFramesSession(full, 1)).not.toThrow();
    askFramesSession(null, 1);
  });
});
