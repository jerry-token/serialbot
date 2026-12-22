// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { useVirtualizer } from "@tanstack/react-virtual";
import { type CSSProperties, type ReactNode, useLayoutEffect, useRef } from "react";
import type { Style } from "../ansi";
import type { Highlighter } from "../highlight";
import type { Line } from "../terminal";
import { formatTime } from "../timefmt";

interface Props {
  /** Lines to show (already filtered). */
  lines: readonly Line[];
  showTimestamps: boolean;
  /** Show the time since the previous shown line. */
  showDelta?: boolean;
  /** Show line numbers in a gutter. */
  showLineNumbers?: boolean;
  autoScroll: boolean;
  /** Changes whenever the lines change, so the view scrolls. */
  version: number;
  /** Ids of lines that match the search, if searching. */
  matches?: ReadonlySet<number>;
  /** The match to scroll to. */
  currentMatch?: number | null;
  /**
   * The search and filter in force; when it changes, the current match is
   * scrolled to again (the lines shown may have changed around it).
   */
  searchKey?: string;
  /** Marks the user's keywords, if any. */
  highlight?: Highlighter | null;
  /** Ids of bookmarked lines; with `onToggleBookmark`, each row gets a ☆. */
  bookmarks?: ReadonlySet<number> | undefined;
  onToggleBookmark?: (id: number) => void;
  /** A line to bring into view once; a new `seq` scrolls again. */
  jumpTo?: { id: number; seq: number } | null;
  /** Names the ☆ of line `no` for screen readers. */
  bookmarkLabel?: (no: number) => string;
}

/** `text` with the keywords marked, or as is without a highlighter. */
function marked(text: string, highlight: Highlighter | null): ReactNode {
  if (!highlight) return text;
  // Segments never reorder within a text, so the index is a stable key.
  return highlight(text).map((s, i) =>
    s.color ? (
      <mark key={i} className="kw" style={{ backgroundColor: s.color }}>
        {s.text}
      </mark>
    ) : (
      s.text
    ),
  );
}

const PREFIX: Record<Line["kind"], string> = { rx: "", tx: "→ ", marker: "# ", info: "! " };

/** CSS for an ANSI style; inverse swaps the colors (defaults included). */
export function styleCss(style: Style): CSSProperties {
  const css: CSSProperties = {};
  const fg = style.inverse ? (style.bg ?? "var(--log-bg)") : style.fg;
  const bg = style.inverse ? (style.fg ?? "var(--rx)") : style.bg;
  if (fg) css.color = fg;
  if (bg) css.backgroundColor = bg;
  if (style.bold) css.fontWeight = 600;
  if (style.dim) css.opacity = 0.7;
  if (style.italic) css.fontStyle = "italic";
  if (style.underline) css.textDecoration = "underline";
  return css;
}

/**
 * Time between two lines: "+0.8ms" under 10 ms, "+12ms" under a second,
 * "+1.234s" under a minute, "+2m03s" beyond. Lines out of order (a clock
 * step) show "+0ms" rather than a negative gap.
 */
export function formatDelta(us: number): string {
  const d = Math.max(0, us);
  if (d < 10_000) return `+${(d / 1000).toFixed(1)}ms`;
  if (d < 1_000_000) return `+${Math.round(d / 1000)}ms`;
  if (d < 60_000_000) return `+${(d / 1_000_000).toFixed(3)}s`;
  const s = Math.floor(d / 1_000_000);
  return `+${Math.floor(s / 60)}m${String(s % 60).padStart(2, "0")}s`;
}

/** Estimated height of one unwrapped row, refined by measuring rendered rows. */
const ROW_HEIGHT = 18;

/**
 * The log, virtualized: only rows near the viewport are in the DOM, so tens
 * of thousands of lines stay smooth. Rows wrap, so their heights are
 * measured as they render.
 */
/**
 * The text of the part of `range` inside the log rows under `root`, one row
 * per line; `null` when the range does not span two rows (the browser's own
 * copy is right then). The rows are positioned absolutely, so the browser
 * would run them together on one line (#196). The bookmark button and the
 * line number are left out, as the browser leaves them out of a selection.
 */
export function copiedLines(root: Element, range: Range): string | null {
  const rows = [...root.querySelectorAll(".log-rows > .line")]
    .filter((row) => range.intersectsNode(row))
    .sort((a, b) => Number(a.getAttribute("data-index")) - Number(b.getAttribute("data-index")));
  if (rows.length < 2) return null;
  return rows
    .map((row) => {
      const part = document.createRange();
      part.selectNodeContents(row);
      if (row.contains(range.startContainer)) part.setStart(range.startContainer, range.startOffset);
      if (row.contains(range.endContainer)) part.setEnd(range.endContainer, range.endOffset);
      const copy = part.cloneContents();
      for (const skip of copy.querySelectorAll(".bm, .ln")) skip.remove();
      return copy.textContent ?? "";
    })
    .join("\n");
}

export function LogView({
  lines,
  showTimestamps,
  showDelta = false,
  showLineNumbers = false,
  autoScroll,
  version,
  matches,
  currentMatch = null,
  searchKey = "",
  highlight = null,
  bookmarks,
  onToggleBookmark,
  jumpTo = null,
  bookmarkLabel = (no) => `Bookmark line ${no}`,
}: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: lines.length,
    getScrollElement: () => ref.current,
    estimateSize: () => ROW_HEIGHT,
    getItemKey: (index) => lines[index]?.id ?? index,
    overscan: 20,
    // Used until the element is measured (and in tests without layout).
    initialRect: { width: 800, height: 600 },
  });

  // New data follows the newest line, unless a search match is shown.
  useLayoutEffect(() => {
    if (currentMatch === null && autoScroll && lines.length > 0) {
      virtualizer.scrollToIndex(lines.length - 1, { align: "end" });
    }
    // `lines` changes with `version`; the virtualizer object is stable.
  }, [version, autoScroll, currentMatch, lines.length]);

  // A match is scrolled to when it becomes the current one, not again when
  // data arrives: the user may scroll away from it (#168).
  useLayoutEffect(() => {
    if (currentMatch === null) return;
    const index = lines.findIndex((line) => line.id === currentMatch);
    if (index >= 0) virtualizer.scrollToIndex(index, { align: "center" });
  }, [currentMatch, searchKey]);

  // A jump scrolls once; later data does not pull the view back to it.
  useLayoutEffect(() => {
    if (!jumpTo) return;
    const index = lines.findIndex((line) => line.id === jumpTo.id);
    if (index >= 0) virtualizer.scrollToIndex(index, { align: "center" });
  }, [jumpTo?.seq]);

  // The gutter is as wide as the largest number shown.
  const gutter = `${String(lines.at(-1)?.no ?? 0).length + 1}ch`;
  return (
    <div
      className="log"
      ref={ref}
      role="log"
      aria-live="off"
      onCopy={(e) => {
        const selection = window.getSelection();
        if (!selection || selection.rangeCount === 0 || selection.isCollapsed) return;
        const text = copiedLines(e.currentTarget, selection.getRangeAt(0));
        if (text === null) return;
        e.clipboardData.setData("text/plain", text);
        e.preventDefault();
      }}
      style={{ "--gutter": gutter } as CSSProperties}
    >
      <div className="log-rows" style={{ height: virtualizer.getTotalSize() }}>
        {virtualizer.getVirtualItems().map((item) => {
          const line = lines[item.index];
          if (!line) return null;
          const match = matches?.has(line.id) ? " match" : "";
          const current = line.id === currentMatch ? " current" : "";
          const ai = line.ai ? " ai" : "";
          const isMarked = bookmarks?.has(line.id) ?? false;
          const bookmark = isMarked ? " bookmarked" : "";
          const jumped = line.id === jumpTo?.id ? " jumped" : "";
          return (
            <div
              key={item.key}
              data-index={item.index}
              ref={virtualizer.measureElement}
              className={`line ${line.kind}${ai}${match}${current}${bookmark}${jumped}`}
              style={{ transform: `translateY(${item.start}px)` }}
            >
              {onToggleBookmark && (
                <button
                  type="button"
                  className="bm"
                  aria-pressed={isMarked}
                  aria-label={bookmarkLabel(line.no ?? 0)}
                  onClick={() => onToggleBookmark(line.id)}
                >
                  {isMarked ? "★" : "☆"}
                </button>
              )}
              {showLineNumbers && (
                <span className="ln" aria-hidden="true">
                  {line.no ?? ""}
                </span>
              )}
              {showTimestamps && <span className="ts">[{formatTime(line.timestampUs)}] </span>}
              {showDelta && (
                <span className="delta">
                  {item.index > 0
                    ? formatDelta(line.timestampUs - (lines[item.index - 1]?.timestampUs ?? 0))
                    : ""}{" "}
                </span>
              )}
              {line.ai && <span className="ai-tag">AI</span>}
              {PREFIX[line.kind]}
              {line.parts
                ? line.parts.map((part, i) =>
                    part.style ? (
                      // Parts never reorder within a line, so the index is a stable key.
                      <span key={i} style={styleCss(part.style)}>
                        {marked(part.text, highlight)}
                      </span>
                    ) : (
                      <span key={i}>{marked(part.text, highlight)}</span>
                    ),
                  )
                : marked(line.text, highlight)}
            </div>
          );
        })}
      </div>
    </div>
  );
}
