// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { useEffect, useState } from "react";
import type { FontList, TrayChange, TrayPreferences } from "../api";
import type { AppInfo, Release } from "../update";
import { AppLogo, GitHubIcon, GlobeIcon, NotesIcon } from "./icons";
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
  tray: TrayPreferences | null;
  traySave: "idle" | "saving" | "failed";
  onTrayChange: (change: TrayChange) => void;
  onChange: (prefs: Preferences) => void;
  /** The installed fonts; read when the panel opens. */
  loadFonts: () => Promise<FontList>;
  /** The update check: what this copy is and what was found. */
  updates: UpdatesProps;
}

/** The two halves of Settings. */
type Tab = "general" | "about";

/** What the About tab shows about updates. */
export interface UpdatesProps {
  /** This copy, or null while it is not known. */
  info: AppInfo | null;
  /** A newer release, or null. */
  release: Release | null;
  checking: boolean;
  /** Why the last check asked for here failed, if it did. */
  error: string | null;
  /** A check asked for here found nothing newer. */
  upToDate: boolean;
  onCheck: () => void;
  /** Opens a release page, a download or the repository outside the app. */
  onOpen: (url: string) => void;
}

/** The project's pages the About tab links to. */
const REPOSITORY = "https://github.com/jerry-token/serialbot";
const RELEASES = `${REPOSITORY}/releases`;
const WEBSITE = "https://serialbot.aiany.cc";

/** Logo, name and version; the update button; recent changes. */
function About({ t, u }: { t: Strings; u: UpdatesProps }) {
  const { info, release } = u;
  const checks = info !== null && info.release && !info.store;
  return (
    <div className="about">
      <div className="about-head">
        <AppLogo size={56} />
        <div>
          <div className="about-name">SerialBot</div>
          <div className="muted about-version">{info ? t.aboutVersion(info.version) : "…"}</div>
        </div>
        {checks && (
          <div className="about-update">
            {!release && u.upToDate && !u.checking && (
              <span className="muted" role="status">
                {t.updateLatest}
              </span>
            )}
            {!release && u.error && !u.checking && (
              <span className="error-text" role="status">
                {t.updateFailed(u.error)}
              </span>
            )}
            {release ? (
              <button
                type="button"
                className="primary update-button"
                title={t.updateDot}
                onClick={() => u.onOpen(release.download)}
              >
                <span className="badge-dot" aria-hidden="true" />
                {t.updateTo(release.version)}
              </button>
            ) : (
              <button type="button" disabled={u.checking} onClick={u.onCheck}>
                {u.checking ? t.updateChecking : t.updateCheck}
              </button>
            )}
          </div>
        )}
      </div>
      {info?.store && <p className="muted">{t.updateStore}</p>}
      {info && !info.release && !info.store && <p className="muted">{t.updateDev}</p>}
      <div className="about-links">
        <button type="button" className="link-button" onClick={() => u.onOpen(release?.page ?? RELEASES)}>
          <NotesIcon size={15} />
          {t.updateNotes}
        </button>
        <button type="button" className="link-button" onClick={() => u.onOpen(WEBSITE)}>
          <GlobeIcon size={15} />
          {t.aboutWebsite}
        </button>
      </div>
    </div>
  );
}

/** A note asking for a star on GitHub; closed for as long as Settings stays open. */
function StarNote({ t, onOpen }: { t: Strings; onOpen: (url: string) => void }) {
  const [open, setOpen] = useState(true);
  if (!open) return null;
  return (
    <aside className="star-note" aria-label={t.starTitle}>
      <span className="star" aria-hidden="true">
        ⭐
      </span>
      <span className="star-text">{t.starAsk}</span>
      <button type="button" className="link-button" onClick={() => onOpen(REPOSITORY)}>
        <GitHubIcon size={15} />
        {t.starButton}
      </button>
      <button
        type="button"
        className="icon-button star-close"
        aria-label={t.close}
        title={t.close}
        onClick={() => setOpen(false)}
      >
        ×
      </button>
    </aside>
  );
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
export function SettingsPanel({
  t, prefs, onChange, loadFonts, updates, tray, traySave, onTrayChange,
}: Props) {
  // With a newer version out, Settings opens on About, where it is offered.
  const [tab, setTab] = useState<Tab>(updates.release ? "about" : "general");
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
  const general = (
    <>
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
      {tray && (
        <>
          {tray.launchAtLogin !== undefined && (
            <label>
              <input
                type="checkbox"
                disabled={traySave === "saving"}
                checked={tray.launchAtLogin}
                onChange={(e) => onTrayChange({ launchAtLogin: e.target.checked })}
              />
              {t.launchAtLogin}
            </label>
          )}
          <label>
            <input
              type="checkbox"
              disabled={traySave === "saving"}
              checked={tray.startHidden}
              onChange={(e) => onTrayChange({ startHidden: e.target.checked })}
            />
            {t.startHidden}
          </label>
          <label>
            <input
              type="checkbox"
              disabled={traySave === "saving"}
              checked={tray.closeToTray}
              onChange={(e) => onTrayChange({ closeToTray: e.target.checked })}
            />
            {t.closeToTray}
          </label>
          <p className="muted">{t.trayHint}</p>
          {traySave === "failed" && <p role="alert" className="error-text">{t.trayFailed}</p>}
        </>
      )}
    </>
  );
  const tabs: Array<[Tab, string]> = [
    ["general", t.settingsGeneral],
    ["about", t.settingsAbout],
  ];
  return (
    <section className="settings-page" aria-label={t.settingsTitle}>
      <nav className="settings-tabs" role="tablist" aria-label={t.settingsTitle}>
        {tabs.map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="tab"
            id={`settings-tab-${id}`}
            aria-selected={tab === id}
            aria-controls="settings-tabpanel"
            className={tab === id ? "active" : undefined}
            onClick={() => setTab(id)}
          >
            {label}
            {id === "about" && updates.release && <span className="badge-dot" aria-hidden="true" />}
          </button>
        ))}
      </nav>
      <div
        className="card settings-panel"
        role="tabpanel"
        id="settings-tabpanel"
        aria-labelledby={`settings-tab-${tab}`}
      >
        <h2>{tab === "general" ? t.settingsGeneral : t.settingsAbout}</h2>
        {tab === "general" ? general : <About t={t} u={updates} />}
      </div>
      <StarNote t={t} onOpen={updates.onOpen} />
    </section>
  );
}
