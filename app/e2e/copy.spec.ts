// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { expect, test } from "@playwright/test";

// Lines copied from the log paste as lines (#196): the rows are positioned
// absolutely, so the browser's own copy would run them together.
test("lines copied from the log keep their line breaks", async ({ browser }) => {
  const context = await browser.newContext({ permissions: ["clipboard-read", "clipboard-write"] });
  const page = await context.newPage();
  await page.goto("/e2e/harness.html?lines");
  const rows = page.locator(".log .line");
  await expect(rows).toHaveCount(4);
  // Select from inside the second line to inside the fourth.
  await page.evaluate(() => {
    const lines = document.querySelectorAll(".log .line");
    const text = (el: Element) => {
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      let last: Text | null = null;
      for (let n = walker.nextNode(); n; n = walker.nextNode()) last = n as Text;
      return last!;
    };
    const range = document.createRange();
    const start = text(lines[1]!);
    range.setStart(start, start.data.indexOf("hum"));
    const end = text(lines[3]!);
    range.setEnd(end, 3);
    getSelection()!.removeAllRanges();
    getSelection()!.addRange(range);
  });
  await page.keyboard.press("ControlOrMeta+C");
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  // Each line keeps what the window shows of it, its timestamp included.
  expect(copied.replace(/\r\n/g, "\n")).toMatch(
    /^hum=51\.8\n\[\d\d:\d\d:\d\d\.002\] uart:~\$ version\n\[\d\d:\d\d:\d\d\.003\] fw $/,
  );
  await context.close();
});
