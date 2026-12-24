// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
// Nothing may stick out of the window, sideways or up and down: from the
// smallest window the app allows to a large one, in English and Chinese,
// with a port open, HEX on, the longest choice picked in every dropdown and
// each panel opened. A real browser lays the page out; jsdom cannot.
import { expect, type Page, test } from "@playwright/test";

/**
 * Elements reaching past the window, unless a box inside the window that
 * scrolls or clips holds them.
 */
async function overflow(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const width = window.innerWidth;
    const height = window.innerHeight;
    const found: string[] = [];
    const root = document.getElementById("root");
    // Whether a box between el and #root scrolls or clips along this axis
    // and itself lies inside the window (#root's own clipping does not
    // count: that is the window's edge).
    const scrolls = (el: Element, axis: "overflowX" | "overflowY") => {
      for (let p = el.parentElement; p && p !== root; p = p.parentElement) {
        if (getComputedStyle(p)[axis] === "visible") continue;
        const b = p.getBoundingClientRect();
        const inside =
          axis === "overflowX"
            ? b.right <= width + 0.5
            : b.bottom <= height + 0.5;
        if (inside) return true;
      }
      return false;
    };
    for (const el of document.querySelectorAll("#root *")) {
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) continue;
      // Wholly left of or above the window: placed off screen on purpose
      // (text measuring, screen-reader-only text), not pushed out.
      if (r.right <= 0 || r.bottom <= 0) continue;
      const wide = r.right > width + 0.5 || r.left < -0.5;
      const tall = r.bottom > height + 0.5 || r.top < -0.5;
      const past =
        (wide && !scrolls(el, "overflowX")) ||
        (tall && !scrolls(el, "overflowY"));
      if (!past) continue;
      const label =
        el.getAttribute("aria-label") ??
        el.textContent?.trim().slice(0, 30) ??
        "";
      const box = [r.left, r.top, r.right, r.bottom].map(Math.round).join(", ");
      found.push(
        `<${el.tagName.toLowerCase()} class="${el.getAttribute("class") ?? ""}"> "${label}" at ${box}`,
      );
    }
    const doc = document.documentElement;
    if (doc.scrollWidth > width || doc.scrollHeight > height) {
      found.push(`the page is ${doc.scrollWidth} × ${doc.scrollHeight} px`);
    }
    return found;
  });
}

async function fits(page: Page, step: string) {
  expect(await overflow(page), `${step}: elements past the window`).toEqual([]);
}

/** Picks the option with the longest text in every visible dropdown. */
async function longestChoices(page: Page) {
  for (const select of await page.locator("select:visible:enabled").all()) {
    const value = await select.evaluate((s: HTMLSelectElement) => {
      const options = [...s.options].filter((o) => !o.disabled);
      return options.reduce(
        (a, b) => (b.text.length > a.text.length ? b : a),
        options[0]!,
      ).value;
    });
    await select.selectOption(value);
  }
}

// The smallest window the app allows (640 × 420, tauri.conf.json), the
// default (1000 × 720) and a large one.
const SIZES = [
  { width: 640, height: 420 },
  { width: 1000, height: 720 },
  { width: 1440, height: 900 },
];

/** Buttons that end something rather than open it. */
const SKIP = /close|clear|send|stop|关闭|清空|发送|停止/i;

/**
 * Clicks every enabled button of the current page in turn (looked up by
 * name, as clicks change the page), checking the layout with each opened.
 */
async function openEachPanel(page: Page, where: string) {
  const names = await page
    .locator("#root button:visible:enabled:not(.nav-item)")
    .evaluateAll((buttons) =>
      buttons.map((b) =>
        (b.getAttribute("aria-label") ?? b.textContent ?? "").trim(),
      ),
    );
  for (const name of new Set(names)) {
    if (!name || SKIP.test(name)) continue;
    const button = page.getByRole("button", { name, exact: true }).first();
    if (!(await button.isVisible()) || !(await button.isEnabled())) continue;
    await button.click({ timeout: 5000 });
    await longestChoices(page);
    await fits(page, `${where}: after "${name}"`);
    await page.keyboard.press("Escape");
  }
}

for (const locale of ["en-US", "zh-CN"]) {
  for (const viewport of SIZES) {
    test.describe(`${locale} at ${viewport.width} × ${viewport.height}`, () => {
      test.use({ locale, viewport });

      test("nothing sticks out of the window", async ({ page }) => {
        const errors: string[] = [];
        page.on("pageerror", (e) => errors.push(e.message));
        await page.goto("/e2e/harness.html");
        await expect(page.locator(".send-controls")).toBeVisible();
        await fits(page, "start");

        await page.locator(".toolbar button.primary").first().click();
        await expect(page.locator(".statusbar .state.open")).toBeVisible();
        await fits(page, "port open");

        await page
          .locator(".send-controls input[type=checkbox]")
          .first()
          .check();
        await fits(page, "HEX send");
        await longestChoices(page);
        await fits(page, "longest choices");

        // Each page of the sidebar, and on it every button that opens something.
        const pages = await page.locator(".nav-item").count();
        for (let i = 0; i < pages; i++) {
          const nav = page.locator(".nav-item").nth(i);
          const pageName =
            (await nav.getAttribute("aria-label")) ??
            (await nav.textContent()) ??
            "";
          await nav.click();
          await fits(page, `page "${pageName.trim()}"`);
          await openEachPanel(page, pageName.trim());
          // Pages with tabs (Settings: General / About): each one.
          for (const tab of await page.getByRole("tab").all()) {
            await tab.click();
            await fits(page, `page "${pageName.trim()}", tab "${(await tab.textContent())?.trim()}"`);
          }
        }
        expect(errors).toEqual([]);
      });

      test("the network fields and this computer's addresses fit", async ({ page }) => {
        const errors: string[] = [];
        page.on("pageerror", (e) => errors.push(e.message));
        await page.goto("/e2e/harness.html");
        await expect(page.locator(".send-controls")).toBeVisible();
        for (const kind of ["tcp", "tcp-server", "udp"]) {
          await page.locator(".kind-select").selectOption(kind);
          for (const field of await page.locator(".toolbar input:visible").all()) {
            const port = (await field.getAttribute("class"))?.includes("net-port");
            await field.fill(port ? "65535" : "192.168.100.200");
          }
          await fits(page, `${kind} fields`);
          const addresses = page.locator(".toolbar .addresses-button");
          if (kind === "tcp") {
            await expect(addresses).toHaveCount(0);
            continue;
          }
          await addresses.click();
          await expect(page.locator(".local-addresses li").first()).toBeVisible();
          await fits(page, `${kind}: this computer's addresses`);
          await page.keyboard.press("Escape");
        }
        expect(errors).toEqual([]);
      });

      test("the frames window fits", async ({ page }) => {
        const errors: string[] = [];
        page.on("pageerror", (e) => errors.push(e.message));
        await page.goto("/e2e/harness.html#frames");
        await expect(page.locator(".frames-table .frame").first()).toBeVisible();
        await fits(page, "frames");
        await page.locator(".frames-table .frame").first().click();
        await expect(page.locator(".frame-detail")).toBeVisible();
        await fits(page, "frame fields");
        await page.locator(".frame-fields button").first().click();
        await expect(page.locator(".frames-plot")).toBeVisible();
        await fits(page, "plotted field");
        await page.locator(".frames-bar .chip.edit-protocol").click();
        await expect(page.locator(".protocol-editor")).toBeVisible();
        await expect(page.locator(".preview-frames li").first()).toBeVisible();
        await fits(page, "protocol editor");
        await page.locator(".protocol-editor .frames-bar .close").click();
        await page.locator(".frames-bar .chip.build-frame").click();
        await expect(page.locator(".frame-builder .frame-bytes")).toBeVisible();
        await fits(page, "frame builder");
        expect(errors).toEqual([]);
      });
    });
  }
}

// The status bar of the default main window and of a session window, with a
// long port name, a raised read priority and six-figure byte counts: only
// the port and state may be cut short (their title has them whole).
for (const locale of ["en-US", "zh-CN"]) {
  for (const [width, height, hash] of [
    [1000, 720, ""],
    [900, 640, "#session=1"],
  ] as const) {
    test(`${locale}: the status bar shows each part whole at ${width} × ${height}${hash}`, async ({
      browser,
    }) => {
      const context = await browser.newContext({ locale, viewport: { width, height } });
      const page = await context.newPage();
      await page.goto(`/e2e/harness.html?busy${hash}`);
      const state = page.locator(".statusbar .state.open");
      await expect(state).toBeVisible();
      await expect(page.locator(".statusbar")).toContainText("987654");
      await expect(state).toHaveAttribute("title", /\/dev\/tty\.usbserial-A50285BI/);
      const cut = await page
        .locator(".statusbar > :not(.state)")
        .evaluateAll((parts) =>
          parts
            .filter((p) => p.scrollWidth > p.clientWidth + 0.5)
            .map((p) => `"${p.textContent?.trim()}" ${p.clientWidth}/${p.scrollWidth} px`),
        );
      expect(cut, "status bar parts cut short").toEqual([]);
      await context.close();
    });
  }
}

// The port-name panel with a long name and names that are unplugged,
// ambiguous (two long macOS port names) or moved to another device.
for (const locale of ["en-US", "zh-CN"]) {
  for (const viewport of SIZES) {
    test(`${locale}: the port-name panel fits at ${viewport.width} × ${viewport.height}`, async ({
      browser,
    }) => {
      const context = await browser.newContext({ locale, viewport });
      const page = await context.newPage();
      await page.goto("/e2e/harness.html?names");
      const select = page.locator(".port-select");
      await expect(select).toHaveAttribute("title", "COM3 (主机-ESP32-S3-DevKitC-左边那块)");
      await fits(page, "a named port");
      await page.locator(".name-button").click();
      const panel = page.locator(".port-name");
      await expect(panel.locator("li")).toHaveCount(3);
      await expect(panel.locator("input")).toHaveValue("主机-ESP32-S3-DevKitC-左边那块");
      await fits(page, "port-name panel");
      // Its text wraps inside it; nothing is cut off at its right edge.
      expect(await panel.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
      const box = (await panel.boundingBox())!;
      for (const button of await panel.getByRole("button").all()) {
        const b = (await button.boundingBox())!;
        expect(b.x + b.width, "a button inside the panel").toBeLessThanOrEqual(box.x + box.width + 0.5);
      }
      await context.close();
    });
  }
}

// The baud rate panel in each of its states: before, during and after a
// search, with long samples; and the dot that points at its button.
for (const locale of ["en-US", "zh-CN"]) {
  for (const viewport of SIZES) {
    test(`${locale}: the baud rate panel fits at ${viewport.width} × ${viewport.height}`, async ({
      browser,
    }) => {
      const context = await browser.newContext({ locale, viewport });
      for (const [how, buttons] of [
        ["sure", 1],
        ["unsure", 2],
        ["noise", 0],
        ["silent", 0],
      ] as const) {
        const page = await context.newPage();
        await page.goto(`/e2e/harness.html?baud=${how}`);
        await expect(page.locator(".toolbar .danger")).toBeVisible();
        const button = page.locator(".baud-button");
        await expect(button.locator(".badge-dot")).toHaveCount(0);
        await button.click();
        const panel = page.locator(".baud-panel");
        const inside = async (step: string) => {
          await fits(page, `${how}: ${step}`);
          expect(await panel.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
        };
        await inside("before");
        await panel.locator(".baud-buttons button").click();
        await expect(panel.getByRole("status")).toContainText("1500000");
        await inside("during");
        await expect(panel.locator("li button")).toHaveCount(buttons);
        await expect(panel.getByRole("status")).not.toContainText("…");
        await inside("after");
        if (buttons > 0) {
          await panel.locator("li button").first().click();
          await expect(page.locator(".toolbar .baud")).toHaveValue("1500000");
          await expect(panel).toHaveCount(0);
        }
        await page.close();
      }
      const page = await context.newPage();
      const toolbar = async () => (await page.locator(".toolbar").boundingBox())?.height;
      await page.goto("/e2e/harness.html?baud=sure");
      await expect(page.locator(".toolbar .danger")).toBeVisible();
      const plain = await toolbar();
      await page.goto("/e2e/harness.html?baud=garbled");
      await expect(page.locator(".baud-button .badge-dot")).toBeVisible();
      await fits(page, "garbled");
      // The dot takes no room.
      expect(await toolbar()).toBe(plain);
      await context.close();
    });
  }
}
