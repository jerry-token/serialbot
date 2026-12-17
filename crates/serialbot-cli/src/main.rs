// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! The `serialbot-cli` program: the real terminal and serial ports around
//! [`serialbot_cli::run`].

use std::io::IsTerminal as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serialbot_cli::i18n::Lang;
use serialbot_cli::{Context, run};
use serialbot_core::SessionManager;

fn main() {
    let stdout = std::io::stdout();
    let out_is_terminal = stdout.is_terminal();
    let interactive = out_is_terminal && std::io::stdin().is_terminal();
    // Not locked for the whole run: `mcp stdio` writes to stdout from
    // another thread.
    let mut out = stdout;
    let mut err = std::io::stderr();
    // Ports named in the app open by name; `app:` ports go through the
    // running app (see `via_app`).
    let names = Arc::new(serialbot_cli::names::load(
        serialbot_cli::config::config_dir().as_deref(),
    ));
    let list_ports: Arc<serialbot_cli::PortLister> =
        Arc::new(serialbot_core::transport::serial::list_ports);
    let manager = Arc::new(SessionManager::new(
        serialbot_cli::names::opener(
            Arc::clone(&names),
            Arc::clone(&list_ports),
            serialbot_cli::via_app::opener(
                serialbot_cli::config::config_dir(),
                Box::new(serialbot_core::transport::open),
            ),
        ),
        Arc::new(serialbot_core::clock::SystemClock),
        serialbot_core::session::SessionOptions::default(),
    ));
    // A lost session follows its named device to a new port name.
    manager.set_port_finder(serialbot_core::names::port_finder(
        Arc::clone(&names),
        Arc::clone(&list_ports),
    ));
    let interrupted = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&interrupted);
    // Without a handler Ctrl+C would kill the process before the port is
    // closed and the log file finished; a second Ctrl+C still kills it.
    let _ = ctrlc::set_handler(move || {
        if flag.swap(true, Ordering::Relaxed) {
            std::process::exit(130);
        }
    });
    let mut ctx = Context {
        out: &mut out,
        err: &mut err,
        out_is_terminal,
        no_color: std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()),
        lang: Lang::from_env(),
        manager: Arc::clone(&manager),
        list_ports,
        interrupted,
        utc_offset_min: jiff::Zoned::now().offset().seconds() / 60,
        stdin: Some(Box::new(std::io::stdin())),
        interactive,
        config_dir: serialbot_cli::config::config_dir(),
        protocols_dir: serialbot_cli::config::config_dir()
            .map(|d| serialbot_decode::custom::folder(&d)),
        client_dirs: dirs::config_dir()
            .zip(dirs::home_dir())
            .map(|(config, home)| serialbot_mcp::clients::Dirs { config, home }),
        names,
    };
    let code = run(std::env::args_os(), &mut ctx);
    manager.close_all();
    std::process::exit(i32::from(code));
}
