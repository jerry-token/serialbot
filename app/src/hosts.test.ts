// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { describe, expect, it } from "vitest";
import type { LocalAddress } from "./api";
import {
  MAX_RECENT_HOSTS,
  addressWithPort,
  hostOptions,
  loadRecentHosts,
  saveRecentHosts,
  withRecentHost,
} from "./hosts";

function memory(): Storage {
  const data = new Map<string, string>();
  return {
    get length() {
      return data.size;
    },
    clear: () => data.clear(),
    getItem: (k) => data.get(k) ?? null,
    key: (i) => [...data.keys()][i] ?? null,
    removeItem: (k) => void data.delete(k),
    setItem: (k, v) => void data.set(k, v),
  };
}

const eth0: LocalAddress = {
  interface: "eth0",
  ip: "192.168.1.23",
  defaultRoute: true,
  virtualAdapter: false,
};

describe("recent hosts", () => {
  it("puts the newest first, once, and keeps a few", () => {
    let recent: string[] = [];
    recent = withRecentHost(recent, " 10.0.0.2 ");
    recent = withRecentHost(recent, "esp32.local");
    recent = withRecentHost(recent, "10.0.0.2");
    expect(recent).toEqual(["10.0.0.2", "esp32.local"]);
    expect(withRecentHost(recent, "  ")).toBe(recent);
    for (let i = 0; i < 20; i++) recent = withRecentHost(recent, `10.0.1.${i}`);
    expect(recent).toHaveLength(MAX_RECENT_HOSTS);
    expect(recent[0]).toBe("10.0.1.19");
  });

  it("are kept in storage, and damaged or missing storage gives none", () => {
    const storage = memory();
    expect(loadRecentHosts(storage)).toEqual([]);
    saveRecentHosts(storage, ["10.0.0.2", "esp32.local"]);
    expect(loadRecentHosts(storage)).toEqual(["10.0.0.2", "esp32.local"]);
    storage.setItem("serialbot.recentHosts", "{not json");
    expect(loadRecentHosts(storage)).toEqual([]);
    storage.setItem("serialbot.recentHosts", JSON.stringify({ a: 1 }));
    expect(loadRecentHosts(storage)).toEqual([]);
    storage.setItem("serialbot.recentHosts", JSON.stringify(["ok", 3, "", null, "x"]));
    expect(loadRecentHosts(storage)).toEqual(["ok", "x"]);
    expect(loadRecentHosts(null)).toEqual([]);
    const full = memory();
    full.setItem = () => {
      throw new Error("quota");
    };
    expect(() => saveRecentHosts(full, ["a"])).not.toThrow();
    saveRecentHosts(null, ["a"]);
  });
});

describe("host suggestions", () => {
  it("lists hosts used before, this computer's addresses, then loopback, each once", () => {
    const docker = { ...eth0, interface: "docker0", ip: "172.17.0.1", virtualAdapter: true };
    expect(hostOptions(["10.0.0.2", "192.168.1.23"], [eth0, docker])).toEqual([
      { value: "10.0.0.2", source: "recent" },
      { value: "192.168.1.23", source: "recent" },
      { value: "172.17.0.1", source: "local", interface: "docker0" },
      { value: "127.0.0.1", source: "loopback" },
    ]);
    expect(hostOptions([], [])).toEqual([{ value: "127.0.0.1", source: "loopback" }]);
  });

  it("adds the port only when one is set", () => {
    expect(addressWithPort("192.168.1.23", " 9000 ")).toBe("192.168.1.23:9000");
    expect(addressWithPort("192.168.1.23", "")).toBe("192.168.1.23");
    expect(addressWithPort("192.168.1.23", "90a")).toBe("192.168.1.23");
  });
});
