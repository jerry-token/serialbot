// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { describe, expect, it } from "vitest";
import { GarbleWatch, unreadable } from "./garble";

const utf8 = (text: string) => new TextEncoder().encode(text);

/**
 * What an 8N1 receiver at `readAt` makes of `bytes` sent back to back at
 * `sentAt` (the Rust tests' `uart_received`, without framing errors).
 */
function received(bytes: Uint8Array, sentAt: number, readAt: number): Uint8Array {
  const bits: number[] = [1];
  for (const b of bytes) bits.push(0, ...Array.from({ length: 8 }, (_, i) => (b >> i) & 1), 1);
  const at = (t: number) => bits[Math.floor(t * sentAt)] ?? 1;
  const out: number[] = [];
  const step = 1 / readAt / 16;
  const end = bits.length / sentAt;
  for (let t = 0; t < end; t += step) {
    if (at(t) !== 0) continue;
    let byte = 0;
    for (let i = 0; i < 8; i++) byte |= at(t + (1.5 + i) / readAt) << i;
    out.push(byte);
    t += 9.5 / readAt;
  }
  return Uint8Array.from(out);
}

const LOG = utf8(
  Array.from({ length: 200 }, (_, i) => `[${i * 137}] sensor: temp=24.${i % 100} hum=51.8 ok\r\n`).join(""),
);

describe("garbled data", () => {
  it("is what a wrong baud rate gives", () => {
    expect([...received(LOG, 115200, 115200)]).toEqual([...LOG]);
    for (const [sent, read] of [
      [115200, 9600],
      [9600, 115200],
      [115200, 921600],
      [74880, 115200],
      [115200, 57600],
      [38400, 115200],
    ] as const) {
      expect(new GarbleWatch().push(received(LOG, sent, read), "utf-8"), `${sent} read at ${read}`).toBe(true);
    }
  });

  it("is not text in any of the usual forms", () => {
    const texts: [Uint8Array, string][] = [
      [LOG, "utf-8"],
      [utf8("温度：二十四度，湿度正常。\r\n".repeat(50)), "utf-8"],
      [utf8("\x1b[0;32mI (312) boot: ok\x1b[0m\r\n".repeat(50)), "utf-8"],
      [Uint8Array.from(Array.from({ length: 600 }, (_, i) => [0xc4, 0xe3, 0xba, 0xc3][i % 4]!)), "gbk"],
      [utf8("\t\ta\x07\x08 b\r\n".repeat(80)), "utf-8"],
    ];
    for (const [bytes, encoding] of texts) {
      // In pieces, as it arrives; characters cut at a window's edge are no noise.
      const watch = new GarbleWatch();
      for (let i = 0; i < bytes.length; i += 7) {
        expect(watch.push(bytes.subarray(i, i + 7), encoding)).toBe(false);
      }
    }
  });

  it("is reported once, and not after a short burst or much readable text", () => {
    const noise = new Uint8Array(512).fill(0x80);
    const burst = new GarbleWatch();
    expect(burst.push(noise.subarray(0, 200), "utf-8")).toBe(false);
    expect(burst.push(LOG, "utf-8")).toBe(false);
    expect(burst.push(noise, "utf-8")).toBe(false);
    const once = new GarbleWatch();
    expect(once.reported).toBe(false);
    expect(once.push(noise, "utf-8")).toBe(true);
    expect(once.reported).toBe(true);
    expect(once.push(noise, "utf-8")).toBe(false);
  });

  it("is measured as a share of the characters", () => {
    expect(unreadable(new Uint8Array(), "utf-8")).toBe(0);
    expect(unreadable(utf8("ab\x00\x7f"), "utf-8")).toBe(0.5);
    expect(unreadable(Uint8Array.from([0x41, 0xff]), "utf-8")).toBe(0.5);
    expect(unreadable(Uint8Array.from([0xff]), "no-such-encoding")).toBe(0);
  });
});
