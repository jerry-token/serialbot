// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { describe, expect, it } from "vitest";
import {
  DEFAULT_PREFS,
  MONO_FONTS,
  applyAppearance,
  cleanFontName,
  monoFontStack,
  loadPrefs,
  normalize,
  resolveLanguage,
  resolveTheme,
  savePrefs,
} from "./prefs";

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

describe("preferences", () => {
  it("round-trip through storage", () => {
    const storage = memory();
    expect(loadPrefs(storage)).toEqual(DEFAULT_PREFS);
    const prefs = {
      theme: "dark" as const,
      language: "zh" as const,
      fontSize: 15,
      fontFamily: "JetBrains Mono",
      maxLines: 200_000,
      alwaysOnTop: true,
      ttySendBar: true,
      baudHint: false,
    };
    savePrefs(storage, prefs);
    expect(loadPrefs(storage)).toEqual(prefs);
    expect(loadPrefs(null)).toEqual(DEFAULT_PREFS);
  });

  it("bring bad values into range", () => {
    expect(
      normalize({
        theme: "neon",
        language: "fr",
        fontSize: 99,
        fontFamily: 42,
        maxLines: 12.7,
        alwaysOnTop: "yes",
      }),
    ).toEqual({
      theme: "system",
      language: "system",
      fontSize: 24,
      fontFamily: "",
      maxLines: 1_000,
      alwaysOnTop: false,
      ttySendBar: false,
      baudHint: true,
    });
    expect(normalize({ fontSize: Number.NaN, maxLines: 5e9 })).toMatchObject({
      fontSize: DEFAULT_PREFS.fontSize,
      maxLines: 1_000_000,
    });
    expect(normalize(null)).toEqual(DEFAULT_PREFS);
  });

  it("survive broken storage", () => {
    const storage = memory();
    storage.setItem("serialbot.preferences", "{not json");
    expect(loadPrefs(storage)).toEqual(DEFAULT_PREFS);
    const full = {
      ...memory(),
      setItem: () => {
        throw new Error("quota");
      },
    };
    expect(() => savePrefs(full, DEFAULT_PREFS)).not.toThrow();
  });

  it("resolve and apply the theme", () => {
    expect(resolveTheme("system", true)).toBe("dark");
    expect(resolveTheme("system", false)).toBe("light");
    expect(resolveTheme("light", true)).toBe("light");
    expect(resolveLanguage("system", "zh")).toBe("zh");
    expect(resolveLanguage("en", "zh")).toBe("en");
    const root = document.createElement("div");
    applyAppearance(root, { ...DEFAULT_PREFS, theme: "dark", fontSize: 16 }, false);
    expect(root.dataset.theme).toBe("dark");
    expect(root.style.getPropertyValue("--log-font-size")).toBe("16px");
    expect(root.style.getPropertyValue("--mono-font")).toBe(MONO_FONTS);
    expect(root.style.getPropertyValue("--mono-numeric")).toBe("slashed-zero");
    applyAppearance(root, { ...DEFAULT_PREFS, fontFamily: "Fira Code" }, false);
    expect(root.style.getPropertyValue("--mono-font")).toBe(`"Fira Code", ${MONO_FONTS}`);
    expect(root.style.getPropertyValue("--mono-numeric")).toBe("normal");
  });

  it("keep font names safe for CSS", () => {
    expect(cleanFontName('  Evil"; } body { x: "y ')).toBe("Evil  body  x: y");
    expect(cleanFontName("a\\b<c>'d")).toBe("abcd");
    expect(cleanFontName("x".repeat(300))).toHaveLength(100);
    expect(monoFontStack("  ")).toBe(MONO_FONTS);
    expect(normalize({ fontFamily: " Consolas;" }).fontFamily).toBe("Consolas");
    // The default fonts tell 0 from O on each system.
    const fonts = MONO_FONTS.split(", ").map((f) => f.replaceAll('"', ""));
    for (const font of ["SF Mono", "Menlo", "Cascadia Mono", "Consolas", "DejaVu Sans Mono"]) {
      expect(fonts).toContain(font);
    }
    // Linux's WebKit draws ui-monospace in the proportional UI font.
    expect(fonts).not.toContain("ui-monospace");
    expect(fonts.at(-1)).toBe("monospace");
  });
});
