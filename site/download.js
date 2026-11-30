// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
// Fills the download table from the newest GitHub release (pre-releases
// included, since every release is a pre-release for now) and shows how
// often the files of every release were downloaded. Without JavaScript or if
// GitHub cannot be reached, every link still points at the releases page and
// the count stays hidden.

const RELEASES = "https://api.github.com/repos/jerry-token/serialbot/releases";
const PER_PAGE = 100;
/** Pages read at most: 1,000 releases. */
const MAX_PAGES = 10;

/** Size as GitHub shows it: binary megabytes, one decimal. */
export function formatSize(bytes) {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * For each file-name suffix, the release asset ending with it:
 * { suffix: { name, url, size } }. Suffixes without an asset are left out.
 */
export function pickAssets(release, suffixes) {
  const out = {};
  for (const suffix of suffixes) {
    const asset = (release?.assets ?? []).find((a) => a.name.endsWith(suffix));
    if (asset) {
      out[suffix] = { name: asset.name, url: asset.browser_download_url, size: formatSize(asset.size) };
    }
  }
  return out;
}

/** Updates the table rows (`tr[data-asset]`) and the release line. */
export function fillTable(doc, release) {
  const rows = [...doc.querySelectorAll("tr[data-asset]")];
  const found = pickAssets(release, rows.map((r) => r.dataset.asset));
  for (const row of rows) {
    const asset = found[row.dataset.asset];
    if (!asset) continue;
    const link = row.querySelector("a");
    link.href = asset.url;
    link.textContent = asset.name;
    row.querySelector(".size").textContent = asset.size;
  }
  const line = doc.querySelector(".release");
  if (line && release?.tag_name) {
    line.textContent = line.dataset.releaseLabel.replace("{tag}", release.tag_name);
  }
}

/** Downloads of every file of every release, as GitHub counts them. */
export function totalDownloads(releases) {
  let total = 0;
  for (const release of releases ?? []) {
    for (const asset of release?.assets ?? []) {
      total += Number.isFinite(asset?.download_count) ? asset.download_count : 0;
    }
  }
  return total;
}

/**
 * Every release, newest first, read page by page with `fetchJson(url)` until
 * a page is not full (at most MAX_PAGES pages).
 */
export async function allReleases(fetchJson) {
  const all = [];
  for (let page = 1; page <= MAX_PAGES; page++) {
    const list = await fetchJson(`${RELEASES}?per_page=${PER_PAGE}&page=${page}`);
    if (!Array.isArray(list)) break;
    all.push(...list);
    if (list.length < PER_PAGE) break;
  }
  return all;
}

/**
 * Shows `total` in every `.downloads` element, whose `data-label` holds the
 * text with `{n}`. With nothing counted the elements stay hidden.
 */
export function fillDownloads(doc, total) {
  if (!(total > 0)) return;
  const n = total.toLocaleString("en-US");
  for (const place of doc.querySelectorAll(".downloads")) {
    place.textContent = place.dataset.label.replace("{n}", n);
    place.hidden = false;
  }
}

if (typeof document !== "undefined") {
  allReleases((url) => fetch(url).then((r) => (r.ok ? r.json() : [])))
    .then((list) => {
      fillTable(document, list[0]);
      fillDownloads(document, totalDownloads(list));
    })
    .catch(() => {
      // The links to the releases page stay, and the count stays hidden.
    });
}
