// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
// Notices received data that looks like the noise of a wrong baud rate.
// It only decides whether to point at the detect button; it changes nothing.

/** Bytes judged together. */
const WINDOW = 128;
/** This share of unreadable characters makes a window garbled. */
const GARBLED = 0.25;
/** So many garbled windows in a row are needed: a boot ROM's few lines at another rate are not. */
const IN_A_ROW = 3;
/** After so many readable windows the rate is right, and judging stops. */
const READABLE = 16;

/**
 * The share of characters, 0 to 1, that text in `encoding` does not
 * contain: bytes that decode to nothing and control characters other than
 * tabs, line ends, escapes and the like. 0 for no bytes and for unknown
 * encodings.
 */
export function unreadable(bytes: Uint8Array, encoding: string): number {
  let text: string;
  try {
    text = new TextDecoder(encoding).decode(bytes);
  } catch {
    return 0;
  }
  let bad = 0;
  let all = 0;
  for (const c of text) {
    const code = c.codePointAt(0) ?? 0;
    all += 1;
    const control =
      (code < 0x20 && !(code >= 0x07 && code <= 0x0d) && code !== 0x1b) ||
      (code >= 0x7f && code <= 0x9f);
    if (control || code === 0xfffd) bad += 1;
  }
  return all === 0 ? 0 : bad / all;
}

/** Watches one session's received bytes until it can tell. */
export class GarbleWatch {
  private readonly window = new Uint8Array(WINDOW);
  private filled = 0;
  private garbled = 0;
  private readable = 0;

  /** Whether garbled data was reported. */
  get reported(): boolean {
    return this.garbled === IN_A_ROW;
  }

  /**
   * Takes received bytes; returns true once when they look garbled. After
   * that, or after enough readable text, it stops looking.
   */
  push(bytes: ArrayLike<number>, encoding: string): boolean {
    let at = 0;
    while (at < bytes.length && this.readable < READABLE && this.garbled < IN_A_ROW) {
      this.window[this.filled] = bytes[at] ?? 0;
      this.filled += 1;
      at += 1;
      if (this.filled < WINDOW) continue;
      this.filled = 0;
      if (unreadable(this.window, encoding) < GARBLED) {
        this.garbled = 0;
        this.readable += 1;
        continue;
      }
      this.garbled += 1;
      if (this.garbled === IN_A_ROW) return true;
    }
    return false;
  }
}
