// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import type { Strings } from "../i18n";
import { AiIcon, GearIcon, HelpIcon, TerminalIcon } from "./icons";

export type Page = "terminal" | "ai" | "help" | "settings";

interface Props {
  t: Strings;
  page: Page;
  onSelect: (page: Page) => void;
  /** Shows a green dot on the AI entry while the MCP server runs. */
  mcpRunning: boolean;
  /** Shows a green dot on Settings: a newer version is out and not seen yet. */
  updateAvailable?: boolean;
  /** The tooltip for that dot. */
  updateTitle?: string | undefined;
}

/** Narrow navigation rail on the left. */
export function Sidebar({ t, page, onSelect, mcpRunning, updateAvailable, updateTitle }: Props) {
  const item = (
    id: Page,
    label: string,
    icon: React.ReactNode,
    badge = false,
    title?: string,
  ) => (
    <button
      type="button"
      className={`nav-item ${page === id ? "active" : ""}`}
      aria-current={page === id ? "page" : undefined}
      title={badge ? title : undefined}
      onClick={() => onSelect(id)}
    >
      {icon}
      <span>{label}</span>
      {badge && <span className="badge" aria-hidden="true" />}
    </button>
  );
  return (
    <nav className="sidebar" aria-label="SerialBot">
      {item("terminal", t.navTerminal, <TerminalIcon />)}
      {item("ai", t.navAi, <AiIcon />, mcpRunning)}
      <span className="spacer" />
      {item("help", t.navHelp, <HelpIcon />)}
      {item("settings", t.navSettings, <GearIcon />, updateAvailable === true, updateTitle)}
    </nav>
  );
}
