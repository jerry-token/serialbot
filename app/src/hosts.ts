// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
// Suggestions for the network host field: hosts used before and this
// computer's own addresses.

import type { LocalAddress } from "./api";

const KEY = "serialbot.recentHosts";

/** How many hosts used before are remembered. */
export const MAX_RECENT_HOSTS = 8;

/** Hosts used before, newest first (none when storage is unavailable or damaged). */
export function loadRecentHosts(storage: Storage | null): string[] {
  try {
    const raw = storage?.getItem(KEY);
    const list: unknown = raw ? JSON.parse(raw) : [];
    if (!Array.isArray(list)) return [];
    const hosts = list.filter((h): h is string => typeof h === "string" && h.trim() !== "");
    return hosts.slice(0, MAX_RECENT_HOSTS);
  } catch {
    return [];
  }
}

/**
 * `host` put first in `recent` (once, trimmed; an empty host changes
 * nothing), keeping at most {@link MAX_RECENT_HOSTS}.
 */
export function withRecentHost(recent: string[], host: string): string[] {
  const h = host.trim();
  if (h === "") return recent;
  return [h, ...recent.filter((r) => r !== h)].slice(0, MAX_RECENT_HOSTS);
}

/** Saves `recent`; a full or missing storage is ignored. */
export function saveRecentHosts(storage: Storage | null, recent: string[]): void {
  try {
    storage?.setItem(KEY, JSON.stringify(recent));
  } catch {
    // Suggestions are a convenience; nothing to report.
  }
}

/** One suggestion for the host field. */
export interface HostOption {
  value: string;
  /** What it is: "recent", this computer's adapter, or loopback. */
  source: "recent" | "local" | "loopback";
  /** The adapter's name, for this computer's addresses. */
  interface?: string;
}

/**
 * Suggestions for the host field: hosts used before, then this computer's
 * addresses (for a peer on the same computer), then 127.0.0.1; each value
 * once.
 */
export function hostOptions(recent: string[], addresses: LocalAddress[]): HostOption[] {
  const out: HostOption[] = [];
  const add = (o: HostOption) => {
    if (!out.some((x) => x.value === o.value)) out.push(o);
  };
  for (const value of recent) add({ value, source: "recent" });
  for (const a of addresses) add({ value: a.ip, source: "local", interface: a.interface });
  add({ value: "127.0.0.1", source: "loopback" });
  return out;
}

/** `ip:port`, or the ip alone while the port is not set. */
export function addressWithPort(ip: string, port: string): string {
  const p = port.trim();
  return /^\d+$/.test(p) ? `${ip}:${p}` : ip;
}
