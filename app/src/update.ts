// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
// Checking for a newer release on GitHub. Nothing is installed: a dot on
// Settings stays while one is out, and Settings → About offers it.

/** What the backend says about this copy (`app_info`). */
export interface AppInfo {
  /** e.g. "0.3.0-beta.16". */
  version: string;
  /** Built by a release; a development build is not compared. */
  release: boolean;
  /** Installed from the Microsoft Store, which updates it by itself. */
  store: boolean;
  /** "windows", "macos" or "linux". */
  os: string;
  /** "x86_64", "aarch64"… */
  arch: string;
}

/** A release newer than this copy. */
export interface Release {
  version: string;
  /** Its page on GitHub, with the notes. */
  page: string;
  /** The installer for this system, or the page when there is no one file. */
  download: string;
  /** ISO date and time, or "" if GitHub did not say. */
  published: string;
}

/** The latest releases, newest first, as GitHub lists them. */
export const RELEASES_API = "https://api.github.com/repos/jerry-token/serialbot/releases?per_page=20";

/** Automatic checks run at most this often. */
export const CHECK_EVERY_MS = 24 * 60 * 60 * 1000;

interface Version {
  core: [number, number, number];
  pre: string[];
}

/** Parses "1.2.3" or "v1.2.3-beta.4" (build metadata is ignored); null if it is not a version. */
export function parseVersion(text: string): Version | null {
  const m = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/.exec(text.trim());
  if (!m) return null;
  return {
    core: [Number(m[1]), Number(m[2]), Number(m[3])],
    pre: m[4] ? m[4].split(".") : [],
  };
}

/**
 * Compares two versions as semantic versioning does: a pre-release comes
 * before its release (0.3.0-beta.16 < 0.3.0), and its parts compare as
 * numbers when both are numbers (beta.9 < beta.16). Negative, zero or
 * positive; text that is not a version sorts first.
 */
export function compareVersions(a: string, b: string): number {
  const x = parseVersion(a);
  const y = parseVersion(b);
  if (!x || !y) return (x ? 1 : 0) - (y ? 1 : 0);
  for (const i of [0, 1, 2] as const) {
    if (x.core[i] !== y.core[i]) return x.core[i] - y.core[i];
  }
  if (x.pre.length === 0 || y.pre.length === 0) return y.pre.length - x.pre.length;
  for (let i = 0; i < Math.min(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i] ?? "";
    const q = y.pre[i] ?? "";
    if (p === q) continue;
    const pn = /^\d+$/.test(p);
    const qn = /^\d+$/.test(q);
    if (pn && qn) return Number(p) - Number(q);
    if (pn !== qn) return pn ? -1 : 1;
    return p < q ? -1 : 1;
  }
  return x.pre.length - y.pre.length;
}

interface GitHubAsset {
  name?: unknown;
  browser_download_url?: unknown;
}

interface GitHubRelease {
  tag_name?: unknown;
  html_url?: unknown;
  draft?: unknown;
  prerelease?: unknown;
  published_at?: unknown;
  assets?: unknown;
}

/**
 * The installer for `os` / `arch` among a release's files: the Windows
 * setup program, the macOS disk image. Linux has several formats (.deb,
 * AppImage), so its users pick on the release page; that is also the
 * answer when nothing matches.
 */
export function pickDownload(
  assets: Array<{ name: string; url: string }>,
  os: string,
  arch: string,
): string | null {
  const ends = (suffix: string) => assets.find((a) => a.name.endsWith(suffix))?.url ?? null;
  if (os === "windows" && arch === "x86_64") return ends("_x64-setup.exe");
  if (os === "macos") return ends("_universal.dmg");
  return null;
}

/**
 * The newest release that is newer than `info.version`, from GitHub's
 * list. Drafts are skipped, and so are pre-releases for someone on a final
 * release (someone on a beta is offered newer betas and releases). Null
 * when there is none, or the list is not one.
 */
export function newerRelease(list: unknown, info: AppInfo): Release | null {
  if (!Array.isArray(list)) return null;
  const onPreRelease = (parseVersion(info.version)?.pre.length ?? 0) > 0;
  let best: Release | null = null;
  for (const item of list as GitHubRelease[]) {
    if (typeof item !== "object" || item === null || item.draft === true) continue;
    if (typeof item.tag_name !== "string" || typeof item.html_url !== "string") continue;
    const version = item.tag_name.replace(/^v/, "");
    const parsed = parseVersion(version);
    if (!parsed) continue;
    if (!onPreRelease && (parsed.pre.length > 0 || item.prerelease === true)) continue;
    if (compareVersions(version, info.version) <= 0) continue;
    if (best && compareVersions(version, best.version) <= 0) continue;
    const assets = (Array.isArray(item.assets) ? (item.assets as GitHubAsset[]) : []).flatMap((a) =>
      typeof a?.name === "string" && typeof a.browser_download_url === "string"
        ? [{ name: a.name, url: a.browser_download_url }]
        : [],
    );
    best = {
      version,
      page: item.html_url,
      download: pickDownload(assets, info.os, info.arch) ?? item.html_url,
      published: typeof item.published_at === "string" ? item.published_at : "",
    };
  }
  return best;
}

/** What is remembered between runs. */
export interface UpdateState {
  /** When GitHub was last asked (ms since 1970), or 0. */
  checkedAt: number;
  /** The newer release found then, if any. */
  latest: Release | null;
}

const KEY = "serialbot.update";

export const EMPTY_UPDATE: UpdateState = { checkedAt: 0, latest: null };

/** The remembered state; empty when storage is missing or damaged. */
export function loadUpdateState(storage: Storage | null): UpdateState {
  try {
    const raw = storage?.getItem(KEY);
    if (!raw) return EMPTY_UPDATE;
    const v = JSON.parse(raw) as Partial<UpdateState>;
    const latest = v.latest;
    const valid =
      latest &&
      typeof latest === "object" &&
      typeof latest.version === "string" &&
      typeof latest.page === "string" &&
      typeof latest.download === "string";
    return {
      checkedAt: typeof v.checkedAt === "number" ? v.checkedAt : 0,
      latest: valid
        ? { ...latest, published: typeof latest.published === "string" ? latest.published : "" }
        : null,
    };
  } catch {
    return EMPTY_UPDATE;
  }
}

/** Remembers `state`; a full or missing storage is ignored. */
export function saveUpdateState(storage: Storage | null, state: UpdateState): void {
  try {
    storage?.setItem(KEY, JSON.stringify(state));
  } catch {
    // Only a convenience: the next check finds the release again.
  }
}

/**
 * The release to tell the user about: newer than this copy (one installed
 * since the check is not), and not for a development or Store copy.
 */
export function available(state: UpdateState, info: AppInfo | null): Release | null {
  if (!info || !info.release || info.store || !state.latest) return null;
  return compareVersions(state.latest.version, info.version) > 0 ? state.latest : null;
}

/** Whether an automatic check is due at `now`. */
export function checkDue(state: UpdateState, info: AppInfo | null, now: number): boolean {
  return !!info && info.release && !info.store && now - state.checkedAt >= CHECK_EVERY_MS;
}
