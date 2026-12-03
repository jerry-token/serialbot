// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { useEffect, useState } from "react";
import type { FontList } from "../api";
import type { Strings } from "../i18n";
import {
  FONT_SIZE_RANGE,
  MAX_LINES_RANGE,
  monoFontStack,
  normalize,
  type Language,
  type Preferences,
  type Theme,
} from "../prefs";

interface Props {
  t: Strings;
  prefs: Preferences;
  onChange: (prefs: Preferences) => void;
  /** The installed fonts; read when the panel opens. */
  loadFonts: () => Promise<FontList>;
}

/** Characters that look alike in some fonts, shown in the chosen one. */
const FONT_SAMPLE = "0O 1lI i| 5S 8B {} 0x3F 01 AB";

const THEMES: Theme[] = ["system", "light", "dark"];
/** Languages are named in themselves, so anyone can find their own. */
const LANGUAGES: Array<[Language, string | null]> = [
  ["system", null],
  ["en", "English"],
  ["zh", "简体中文"],
];

/**
 * App preferences. Choices apply at once; the number fields apply when
 * they lose focus or Enter is pressed, clamped to their range.
 */
export function SettingsPanel({ t, prefs, onChange, loadFonts }: Props) {
  const [fonts, setFonts] = useState<FontList | null>(null);
  useEffect(() => {
    let gone = false;
    loadFonts().then(
      (list) => !gone && setFonts(list),
      // Without the list, the default and the chosen font are still offered.
      () => !gone && setFonts({ monospace: [], other: [] }),
    );
    return () => {
      gone = true;
    };
  }, [loadFonts]);
  const chosen = prefs.fontFamily;
  const installed =
    !chosen || fonts === null || fonts.monospace.includes(chosen) || fonts.other.includes(chosen);
  const [fontSize, setFontSize] = useState(String(prefs.fontSize));
  const [maxLines, setMaxLines] = useState(String(prefs.maxLines));
  useEffect(() => setFontSize(String(prefs.fontSize)), [prefs.fontSize]);
  useEffect(() => setMaxLines(String(prefs.maxLines)), [prefs.maxLines]);
  const apply = (patch: Partial<Record<keyof Preferences, unknown>>) => {
    const next = normalize({ ...prefs, ...patch });
    // Show the clamped value even when it equals the current one.
    setFontSize(String(next.fontSize));
    setMaxLines(String(next.maxLines));
    onChange(next);
  };
  const numberField = (
    label: string,
    value: string,
    set: (v: string) => void,
    key: "fontSize" | "maxLines",
    range: readonly [number, number],
  ) => (
    <label>
      {label}
      <input
        aria-label={label}
        inputMode="decimal"
        title={`${range[0]} – ${range[1]}`}
        value={value}
        onChange={(e) => set(e.target.value)}
        onBlur={() => apply({ [key]: Number(value) })}
        onKeyDown={(e) => {
          if (e.key === "Enter") apply({ [key]: Number(value) });
        }}
      />
    </label>
  );
  return (
    <section className="card settings-panel" aria-label={t.settingsTitle}>
      <h2>{t.settingsTitle}</h2>
      <label>
        {t.theme}
        <select
          aria-label={t.theme}
          value={prefs.theme}
          onChange={(e) => apply({ theme: e.target.value })}
        >
          {THEMES.map((theme) => (
            <option key={theme} value={theme}>
              {t.themeNames[theme]}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t.language}
        <select
          aria-label={t.language}
          value={prefs.language}
          onChange={(e) => apply({ language: e.target.value })}
        >
          {LANGUAGES.map(([value, name]) => (
            <option key={value} value={value}>
              {name ?? t.languageSystem}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t.logFont}
        <select
          aria-label={t.logFont}
          value={chosen}
          onChange={(e) => apply({ fontFamily: e.target.value })}
        >
          <option value="">{t.logFontDefault}</option>
          {!installed && <option value={chosen}>{t.logFontMissing(chosen)}</option>}
          {fonts && fonts.monospace.length > 0 && (
            <optgroup label={t.logFontsMonospace}>
              {fonts.monospace.map((name) => (
                <option key={name} value={name}>
                  {name}
                </option>
              ))}
            </optgroup>
          )}
          {fonts && fonts.other.length > 0 && (
            <optgroup label={t.logFontsOther}>
              {fonts.other.map((name) => (
                <option key={name} value={name}>
                  {name}
                </option>
              ))}
            </optgroup>
          )}
        </select>
      </label>
      <p
        className="font-sample"
        aria-label={t.logFontSample}
        style={{
          fontFamily: monoFontStack(chosen),
          fontSize: `${prefs.fontSize + 2}px`,
          fontVariantNumeric: chosen ? "normal" : "slashed-zero",
        }}
      >
        {FONT_SAMPLE}
      </p>
      <p className="muted">{t.logFontHint}</p>
      {numberField(t.logFontSize, fontSize, setFontSize, "fontSize", FONT_SIZE_RANGE)}
      {numberField(t.logLines, maxLines, setMaxLines, "maxLines", MAX_LINES_RANGE)}
      <p className="muted">{t.logLinesHint}</p>
      <label>
        <input
          type="checkbox"
          checked={prefs.alwaysOnTop}
          onChange={(e) => apply({ alwaysOnTop: e.target.checked })}
        />
        {t.alwaysOnTop}
      </label>
    </section>
  );
}
