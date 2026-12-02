// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! `app:` ports: a port the SerialBot app has open, used through the app.
//!
//! `serialbot-cli send app:COM3 …` (or `app:<alias>`) does not open COM3,
//! which the app holds; it reaches the app's session on it over the app's
//! MCP server ([`serialbot_mcp::remote`]). Every command that takes a port
//! takes an `app:` one. The app must be running with its MCP server on;
//! it asks before each change, as it does for an AI agent.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serialbot_core::manager::Opener;
use serialbot_core::transport::serial::SerialConfig;
use serialbot_core::transport::{Connection, TransportError};
use serialbot_mcp::remote::Remote;

use crate::config;

/// The prefix that sends a port through the app.
pub const PREFIX: &str = "app:";

/// The URLs and token of the app's MCP server, from its `mcp.json` in
/// `config_dir` (or the Store version's folder); `None` while it is off.
pub fn app_server(config_dir: &std::path::Path) -> Option<(Vec<String>, String)> {
    let (port, token) = config::app_mcp_in(&config::app_dirs(config_dir))?;
    let urls = (0..serialbot_mcp::server::PORT_ATTEMPTS)
        .filter_map(|i| port.checked_add(i))
        .map(|p| format!("http://127.0.0.1:{p}{}", serialbot_mcp::MCP_PATH))
        .collect();
    Some((urls, token))
}

/// Opens ports with `open`, except `app:` ones, which go through the app
/// found from `config_dir`. The connection to the app is made on the first
/// `app:` port and shared by the next ones.
pub fn opener(config_dir: Option<PathBuf>, open: Box<Opener>) -> Box<Opener> {
    let remote: Mutex<Option<Arc<Remote>>> = Mutex::new(None);
    Box::new(
        move |config: &SerialConfig| -> Result<Connection, TransportError> {
            let Some(name) = config.path.strip_prefix(PREFIX) else {
                return open(config);
            };
            let mut shared = remote
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if shared.is_none() {
                *shared = Some(Arc::new(connect(config_dir.as_deref())?));
            }
            let app = shared
                .as_ref()
                .map(Arc::clone)
                .ok_or(TransportError::Disconnected)?;
            app.open(name)
        },
    )
}

/// Connects to the app's MCP server.
fn connect(config_dir: Option<&std::path::Path>) -> Result<Remote, TransportError> {
    let off = || {
        TransportError::NotFound(
            "SerialBot is not running with its MCP server on (turn it on in the app's AI page)"
                .into(),
        )
    };
    let (urls, token) = config_dir.and_then(app_server).ok_or_else(off)?;
    Remote::connect(&urls, &token).map_err(|_| off())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("serialbot-via-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn app_ports_need_the_apps_server_others_open_as_usual() {
        let d = dir("off");
        assert_eq!(app_server(&d), None);
        let opened = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&opened);
        let open = opener(
            Some(d.clone()),
            Box::new(move |c: &SerialConfig| {
                seen.lock().unwrap().push(c.path.clone());
                Err(TransportError::NotFound(c.path.clone()))
            }),
        );
        assert!(open(&SerialConfig::new("COM3", 9600)).is_err());
        assert_eq!(*opened.lock().unwrap(), ["COM3"]);
        let Err(TransportError::NotFound(why)) = open(&SerialConfig::new("app:COM3", 9600)) else {
            panic!("an app: port without the app");
        };
        assert!(why.contains("MCP server on"), "{why}");
        assert_eq!(
            opened.lock().unwrap().len(),
            1,
            "app: ports never open directly"
        );
        assert!(matches!(
            opener(
                None,
                Box::new(|c: &SerialConfig| Err(TransportError::NotFound(c.path.clone())))
            )(&SerialConfig::new("app:x", 1)),
            Err(TransportError::NotFound(_))
        ));

        // On, but nothing listens: still "not running".
        std::fs::write(
            d.join("mcp.json"),
            r#"{"enabled": true, "port": 1, "token": "t"}"#,
        )
        .unwrap();
        let (urls, token) = app_server(&d).unwrap();
        assert_eq!(urls[0], "http://127.0.0.1:1/mcp");
        assert_eq!(urls.len(), 10);
        assert_eq!(token, "t");
        assert!(open(&SerialConfig::new("app:COM3", 9600)).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
