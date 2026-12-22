// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Line } from "../terminal";
import { layout } from "../test-setup";
import { formatDelta, LogView } from "./LogView";

const lines: Line[] = Array.from({ length: 10_000 }, (_, i) => ({
  id: i,
  kind: "rx",
  timestampUs: 0,
  text: `line ${i}`,
}));

describe("formatDelta", () => {
  it("picks a unit by size", () => {
    expect(formatDelta(0)).toBe("+0.0ms");
    expect(formatDelta(850)).toBe("+0.8ms");
    expect(formatDelta(9_999)).toBe("+10.0ms");
    expect(formatDelta(12_400)).toBe("+12ms");
    expect(formatDelta(1_234_567)).toBe("+1.235s");
    expect(formatDelta(123_000_000)).toBe("+2m03s");
    expect(formatDelta(-5)).toBe("+0.0ms");
  });
});

describe("LogView virtualization", () => {
  beforeEach(() => {
    layout.viewport = 600; // About 33 rows of 18 px.
  });
  afterEach(() => {
    layout.viewport = 20_000;
  });

  const rows = () => screen.getByRole("log").querySelectorAll(".line");

  it("renders only the rows near the viewport", () => {
    render(<LogView lines={lines} showTimestamps={false} autoScroll={false} version={0} />);
    expect(rows().length).toBeGreaterThan(30);
    expect(rows().length).toBeLessThan(100);
    expect(screen.getByText("line 0")).toBeInTheDocument();
    expect(screen.queryByText("line 9999")).not.toBeInTheDocument();
    const container = screen.getByRole("log").firstElementChild as HTMLElement;
    expect(container.style.height).toBe(`${10_000 * 18}px`);
  });

  it("follows the newest line when auto-scrolling", async () => {
    render(<LogView lines={lines} showTimestamps={false} autoScroll version={1} />);
    expect(await screen.findByText("line 9999")).toBeInTheDocument();
    expect(screen.queryByText("line 0")).not.toBeInTheDocument();
  });

  it("brings the current search match into view", async () => {
    render(
      <LogView
        lines={lines}
        showTimestamps={false}
        autoScroll
        version={1}
        matches={new Set([5000])}
        currentMatch={5000}
      />,
    );
    const match = await screen.findByText("line 5000");
    expect(match).toHaveClass("current", "match");
  });

  it("lets the user scroll away from the match while data keeps coming (#168)", async () => {
    const props = {
      showTimestamps: false,
      autoScroll: false,
      matches: new Set([5000]),
      currentMatch: 5000,
    };
    const { rerender } = render(<LogView lines={lines} version={1} {...props} />);
    await screen.findByText("line 5000");
    // The wheel takes the view back to the start of the log.
    const log = screen.getByRole("log");
    log.scrollTop = 0;
    fireEvent.scroll(log);
    expect(await screen.findByText("line 0")).toBeInTheDocument();
    // New data arrives: the view stays where the user put it.
    const more = [...lines, { id: 10_000, kind: "rx" as const, timestampUs: 0, text: "line 10000" }];
    rerender(<LogView lines={more} version={2} {...props} />);
    expect(screen.getByText("line 0")).toBeInTheDocument();
    expect(screen.queryByText("line 5000")).not.toBeInTheDocument();
    // Turning the filter on shows the match again.
    rerender(<LogView lines={more} version={2} {...props} searchKey="x" />);
    expect(await screen.findByText("line 5000")).toBeInTheDocument();
    log.scrollTop = 0;
    fireEvent.scroll(log);
    await screen.findByText("line 0");
    // Stepping to another match does scroll to it.
    rerender(
      <LogView
        lines={more}
        version={2}
        {...props}
        searchKey="x"
        matches={new Set([5000, 8000])}
        currentMatch={8000}
      />,
    );
    expect(await screen.findByText("line 8000")).toBeInTheDocument();
  });
});

describe("copying from the log", () => {
  const few: Line[] = ["boot ok", "temp=24.31", "uart:~$ version", "fw 1.4.2"].map((text, i) => ({
    id: i,
    no: i + 1,
    kind: "rx",
    timestampUs: 0,
    text,
  }));

  function select(from: [number, number], to: [number, number]) {
    const rows = screen.getByRole("log").querySelectorAll(".line");
    const textOf = (row: Element) => {
      const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
      let last: Node | null = null;
      for (let n = walker.nextNode(); n; n = walker.nextNode()) last = n;
      return last as Text;
    };
    const range = document.createRange();
    range.setStart(textOf(rows[from[0]]!), from[1]);
    range.setEnd(textOf(rows[to[0]]!), to[1]);
    getSelection()!.removeAllRanges();
    getSelection()!.addRange(range);
    return range;
  }

  function copy() {
    const data = new Map<string, string>();
    const event = new Event("copy", { bubbles: true, cancelable: true }) as Event & {
      clipboardData: Pick<DataTransfer, "setData">;
    };
    event.clipboardData = { setData: (type: string, value: string) => void data.set(type, value) };
    screen.getByRole("log").dispatchEvent(event);
    return { text: data.get("text/plain"), prevented: event.defaultPrevented };
  }

  it("puts each selected row on its own line, without numbers or stars", () => {
    render(
      <LogView
        lines={few}
        showTimestamps={false}
        showLineNumbers
        bookmarks={new Set([1])}
        onToggleBookmark={() => {}}
        autoScroll={false}
        version={0}
      />,
    );
    select([1, 5], [3, 2]);
    expect(copy()).toEqual({ text: "24.31\nuart:~$ version\nfw", prevented: true });
  });

  it("leaves a selection inside one row to the browser", () => {
    render(<LogView lines={few} showTimestamps={false} autoScroll={false} version={0} />);
    select([2, 0], [2, 4]);
    expect(copy()).toEqual({ text: undefined, prevented: false });
    getSelection()!.removeAllRanges();
    expect(copy()).toEqual({ text: undefined, prevented: false });
  });
});
