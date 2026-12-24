// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
// The help page names buttons and settings by their labels. When a label is
// renamed or a feature added, these fail until the help page says the same.
import { describe, expect, it } from "vitest";
import { CLIENTS } from "./components/McpPanel";
import { type Lang, strings } from "./i18n";

const LANGS: Lang[] = ["en", "zh"];

function helpText(lang: Lang): string {
  const h = strings(lang).help;
  return [h.why, ...h.start, ...h.features.flat(), ...h.ai, ...h.keys.flat()].join("\n");
}

describe("help page", () => {
  it.each(LANGS)("uses the labels the window shows (%s)", (lang) => {
    const s = strings(lang);
    const text = helpText(lang);
    for (const label of [
      s.editProtocol,
      s.protocolFiles,
      s.mcpConfigFor.replace(/[:：]$/, ""),
      s.autoReconnect,
      s.detectBaud,
      s.baudStart,
      s.repeat,
      s.copyForAi,
      s.sendFile.replace(/^Send a file$/, "Send file"),
    ]) {
      expect(text, label).toContain(label);
    }
  });

  it.each(LANGS)("names every MCP client the AI page offers (%s)", (lang) => {
    const ai = strings(lang).help.ai.join("\n");
    for (const client of CLIENTS) {
      expect(ai, client.name).toContain(client.name);
    }
  });

  it("lists the same things in both languages", () => {
    const en = strings("en").help;
    const zh = strings("zh").help;
    expect(zh.features).toHaveLength(en.features.length);
    expect(zh.start).toHaveLength(en.start.length);
    expect(zh.ai).toHaveLength(en.ai.length);
    expect(zh.keys).toHaveLength(en.keys.length);
  });
});
