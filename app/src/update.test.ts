// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { describe, expect, it } from "vitest";
import {
  CHECK_EVERY_MS,
  EMPTY_UPDATE,
  available,
  checkDue,
  compareVersions,
  loadUpdateState,
  newerRelease,
  parseVersion,
  pickDownload,
  saveUpdateState,
  type AppInfo,
  type Release,
} from "./update";

const beta16: AppInfo = {
  version: "0.3.0-beta.16",
  release: true,
  store: false,
  os: "windows",
  arch: "x86_64",
};

const BASE = "https://github.com/jerry-token/serialbot/releases";

/** A release as GitHub lists it. */
function gh(tag: string, extra: Record<string, unknown> = {}) {
  return {
    tag_name: tag,
    html_url: `${BASE}/tag/${tag}`,
    prerelease: tag.includes("-"),
    draft: false,
    published_at: "2026-12-20T08:00:00Z",
    assets: [
      { name: "SerialBot_0.3.0_x64-setup.exe", browser_download_url: `${BASE}/download/${tag}/setup.exe` },
      { name: "SerialBot_0.3.0_universal.dmg", browser_download_url: `${BASE}/download/${tag}/x.dmg` },
      { name: "SerialBot_0.3.0_amd64.deb", browser_download_url: `${BASE}/download/${tag}/x.deb` },
    ],
    ...extra,
  };
}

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

describe("versions", () => {
  it("are parsed with or without v, build metadata ignored", () => {
    expect(parseVersion("v0.3.0-beta.16")).toEqual({ core: [0, 3, 0], pre: ["beta", "16"] });
    expect(parseVersion(" 1.2.3+build.5 ")).toEqual({ core: [1, 2, 3], pre: [] });
    for (const bad of ["", "1.2", "1.2.3.4", "v1.x.3", "1.2.3-", "latest"]) {
      expect(parseVersion(bad), bad).toBeNull();
    }
  });

  it("compare as semantic versioning says", () => {
    const ordered = [
      "0.2.9",
      "0.3.0-alpha.2",
      "0.3.0-beta",
      "0.3.0-beta.2",
      "0.3.0-beta.9",
      "0.3.0-beta.16",
      "0.3.0-beta.16.1",
      "0.3.0-beta.x",
      "0.3.0-rc.1",
      "0.3.0",
      "0.3.1",
      "0.10.0",
      "1.0.0",
    ];
    for (let i = 0; i < ordered.length; i++) {
      for (let j = 0; j < ordered.length; j++) {
        const a = ordered[i] ?? "";
        const b = ordered[j] ?? "";
        expect(Math.sign(compareVersions(a, b)), `${a} vs ${b}`).toBe(Math.sign(i - j));
      }
    }
    expect(compareVersions("v1.0.0", "1.0.0")).toBe(0);
    // Text that is not a version sorts first.
    expect(compareVersions("junk", "0.0.1")).toBeLessThan(0);
    expect(compareVersions("0.0.1", "junk")).toBeGreaterThan(0);
    expect(compareVersions("junk", "other")).toBe(0);
  });
});

describe("the installer for this system", () => {
  const assets = [
    { name: "SerialBot_0.3.0_x64-setup.exe", url: "exe" },
    { name: "serialbot_windows_x64.exe", url: "portable" },
    { name: "SerialBot_0.3.0_universal.dmg", url: "dmg" },
    { name: "SerialBot_0.3.0_amd64.deb", url: "deb" },
  ];

  it("is the Windows setup program or the macOS disk image", () => {
    expect(pickDownload(assets, "windows", "x86_64")).toBe("exe");
    expect(pickDownload(assets, "macos", "aarch64")).toBe("dmg");
    expect(pickDownload(assets, "macos", "x86_64")).toBe("dmg");
  });

  it("is left to the release page on Linux, other machines and missing files", () => {
    expect(pickDownload(assets, "linux", "x86_64")).toBeNull();
    expect(pickDownload(assets, "windows", "aarch64")).toBeNull();
    expect(pickDownload([], "windows", "x86_64")).toBeNull();
  });
});

describe("the newer release", () => {
  it("is the newest one newer than this copy, with its installer", () => {
    const list = [gh("v0.3.0-beta.15"), gh("v0.3.0-beta.18"), gh("v0.3.0-beta.17")];
    expect(newerRelease(list, beta16)).toEqual({
      version: "0.3.0-beta.18",
      page: `${BASE}/tag/v0.3.0-beta.18`,
      download: `${BASE}/download/v0.3.0-beta.18/setup.exe`,
      published: "2026-12-20T08:00:00Z",
    });
    expect(newerRelease(list, { ...beta16, os: "macos" })?.download).toContain("x.dmg");
    expect(newerRelease(list, { ...beta16, os: "linux" })?.download).toBe(
      `${BASE}/tag/v0.3.0-beta.18`,
    );
  });

  it("is none when this copy is the newest", () => {
    expect(newerRelease([gh("v0.3.0-beta.16"), gh("v0.3.0-beta.2")], beta16)).toBeNull();
    expect(newerRelease([], beta16)).toBeNull();
  });

  it("offers betas to beta users and only releases to release users", () => {
    const list = [gh("v0.3.0-rc.1"), gh("v0.3.0")];
    expect(newerRelease(list, beta16)?.version).toBe("0.3.0");
    expect(newerRelease([gh("v0.3.0-rc.1")], beta16)?.version).toBe("0.3.0-rc.1");
    const onRelease = { ...beta16, version: "0.3.0" };
    expect(newerRelease([gh("v0.3.1-beta.1"), gh("v0.3.0")], onRelease)).toBeNull();
    // A release marked as a pre-release on GitHub counts as one.
    expect(newerRelease([gh("v0.3.1", { prerelease: true })], onRelease)).toBeNull();
    expect(newerRelease([gh("v0.3.1", { prerelease: false })], onRelease)?.version).toBe("0.3.1");
  });

  it("skips drafts and anything that is not a release", () => {
    const list: unknown[] = [
      gh("v0.4.0", { draft: true }),
      gh("nightly"),
      { tag_name: "v0.5.0" },
      { html_url: `${BASE}/tag/v0.5.0` },
      null,
      "v0.6.0",
      gh("v0.3.0-beta.17", { assets: "none", published_at: 5 }),
    ];
    expect(newerRelease(list, beta16)).toEqual({
      version: "0.3.0-beta.17",
      page: `${BASE}/tag/v0.3.0-beta.17`,
      download: `${BASE}/tag/v0.3.0-beta.17`,
      published: "",
    });
    expect(
      newerRelease([gh("v0.3.0-beta.17", { assets: [null, { name: 3 }] })], beta16)?.download,
    ).toBe(`${BASE}/tag/v0.3.0-beta.17`);
    expect(newerRelease({ message: "API rate limit exceeded" }, beta16)).toBeNull();
    expect(newerRelease(null, beta16)).toBeNull();
  });
});

describe("the remembered state", () => {
  const found: Release = {
    version: "0.3.0-beta.17",
    page: `${BASE}/tag/v0.3.0-beta.17`,
    download: `${BASE}/tag/v0.3.0-beta.17`,
    published: "",
  };

  it("is kept in storage; damaged or missing storage gives the empty state", () => {
    const storage = memory();
    expect(loadUpdateState(storage)).toEqual(EMPTY_UPDATE);
    saveUpdateState(storage, { checkedAt: 42, latest: found });
    expect(loadUpdateState(storage)).toEqual({ checkedAt: 42, latest: found });
    storage.setItem("serialbot.update", "{broken");
    expect(loadUpdateState(storage)).toEqual(EMPTY_UPDATE);
    storage.setItem(
      "serialbot.update",
      JSON.stringify({ checkedAt: "x", latest: { version: 3 }, seen: "0.3.0-beta.17" }),
    );
    expect(loadUpdateState(storage)).toEqual(EMPTY_UPDATE);
    storage.setItem(
      "serialbot.update",
      JSON.stringify({ checkedAt: 7, latest: { ...found, published: 1 } }),
    );
    expect(loadUpdateState(storage)).toEqual({ checkedAt: 7, latest: found });
    expect(loadUpdateState(null)).toEqual(EMPTY_UPDATE);
    const full = memory();
    full.setItem = () => {
      throw new Error("quota");
    };
    expect(() => saveUpdateState(full, EMPTY_UPDATE)).not.toThrow();
  });

  it("offers a release newer than this copy, not to the Store or a development build", () => {
    const state = { checkedAt: 1, latest: found };
    expect(available(state, beta16)).toBe(found);
    // Installed since the check: nothing to offer.
    expect(available(state, { ...beta16, version: "0.3.0-beta.17" })).toBeNull();
    expect(available(state, { ...beta16, store: true })).toBeNull();
    expect(available(state, { ...beta16, release: false })).toBeNull();
    expect(available(state, null)).toBeNull();
    expect(available(EMPTY_UPDATE, beta16)).toBeNull();
  });

  it("asks GitHub once a day, never for the Store or a development build", () => {
    const now = 10 * CHECK_EVERY_MS;
    expect(checkDue(EMPTY_UPDATE, beta16, now)).toBe(true);
    expect(checkDue({ checkedAt: now - CHECK_EVERY_MS + 1, latest: null }, beta16, now)).toBe(false);
    expect(checkDue({ checkedAt: now - CHECK_EVERY_MS, latest: null }, beta16, now)).toBe(true);
    expect(checkDue(EMPTY_UPDATE, { ...beta16, store: true }, now)).toBe(false);
    expect(checkDue(EMPTY_UPDATE, { ...beta16, release: false }, now)).toBe(false);
    expect(checkDue(EMPTY_UPDATE, null, now)).toBe(false);
  });
});
