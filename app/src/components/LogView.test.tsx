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
