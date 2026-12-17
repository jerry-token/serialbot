// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! The port names the user gave in the app (`ports.json` next to its
//! settings), so `serialbot-cli open host` opens the port named "host".
//! The command-line tool only reads them; the app changes them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serialbot_core::manager::Opener;
use serialbot_core::names::{FILE_NAME, NameBook, NameError, Port};
use serialbot_core::transport::TransportError;

use crate::PortLister;

/// The app's names file: the first of the app's settings folders (see
/// [`crate::config::app_dirs`]) that has one, otherwise where the app
/// would write it. `None` without a config directory.
pub fn file(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .map(|d| d.join(FILE_NAME))
        .find(|f| f.is_file())
        .or_else(|| dirs.first().map(|d| d.join(FILE_NAME)))
}

/// The names in the app's names file under `config_dir`; none without one.
pub fn load(config_dir: Option<&Path>) -> NameBook {
    config_dir
        .and_then(|dir| file(&crate::config::app_dirs(dir)))
        .map_or_else(NameBook::default, NameBook::open)
}

/// `inner`, opening a port given by its saved name as the port it names
/// now. An unplugged, ambiguous or moved name fails with the reason;
/// system port names, network addresses and `app:` ports pass unchanged.
pub fn opener(book: Arc<NameBook>, list: Arc<PortLister>, inner: Box<Opener>) -> Box<Opener> {
    Box::new(move |config| {
        let saved = book.get();
        if saved.names.is_empty()
            || config.path.contains("://")
            || config.path.starts_with(crate::via_app::PREFIX)
        {
            return inner(config);
        }
        let ports = Port::all(&list()?);
        match saved.port_of(&ports, &config.path) {
            Ok(path) => {
                let mut named = config.clone();
                named.path = path;
                inner(&named)
            }
            Err(NameError::Unknown(_)) => inner(config),
            Err(e) => Err(TransportError::NotFound(e.to_string())),
        }
    })
}

#[cfg(test)]
mod tests {
    use serialbot_core::transport::mock;
    use serialbot_core::transport::serial::{PortInfo, PortKind, SerialConfig};

    use super::*;

    fn usb(path: &str, serial: &str) -> PortInfo {
        PortInfo {
            path: path.into(),
            kind: PortKind::Usb {
                vid: 0x0403,
                pid: 0x6001,
                serial_number: Some(serial.into()),
                manufacturer: None,
                product: None,
            },
        }
    }

    fn opened(open: &Opener, path: &str) -> Result<String, String> {
        open(&SerialConfig::new(path, 9600))
            .map(|c| c.info.name)
            .map_err(|e| e.to_string())
    }

    #[test]
    fn saved_names_open_the_port_they_name() {
        let book = Arc::new(NameBook::default());
        let before = Port::all(&[usb("mock7", "A1")]);
        book.update(|n| n.set(&before, "mock7", "host")).unwrap();
        let now = Arc::new(std::sync::Mutex::new(vec![usb("mock9", "A1")]));
        let present = Arc::clone(&now);
        let list: Arc<PortLister> = Arc::new(move || Ok(present.lock().unwrap().clone()));
        let inner: Box<Opener> = Box::new(|c: &SerialConfig| {
            Ok(mock::connection(&c.path, std::time::Duration::from_millis(5)).0)
        });
        let open = opener(Arc::clone(&book), list, inner);
        assert_eq!(opened(&open, "host"), Ok("mock9".into()));
        assert_eq!(opened(&open, "mock3"), Ok("mock3".into()));
        assert_eq!(opened(&open, "app:host"), Ok("app:host".into()));
        assert_eq!(opened(&open, "tcp://host:1"), Ok("tcp://host:1".into()));
        now.lock().unwrap().push(usb("mock10", "A1"));
        let twins = opened(&open, "host").unwrap_err();
        assert!(twins.contains("mock10"), "{twins}");
        now.lock().unwrap().clear();
        assert!(opened(&open, "host").unwrap_err().contains("not present"));
        let failing: Arc<PortLister> =
            Arc::new(|| Err(TransportError::PermissionDenied("udev".into())));
        let inner: Box<Opener> =
            Box::new(|c: &SerialConfig| Err(TransportError::Busy(c.path.clone())));
        let open = opener(book, failing, inner);
        assert!(opened(&open, "host").unwrap_err().contains("udev"));
        let empty = opener(
            Arc::new(NameBook::default()),
            Arc::new(|| Ok(Vec::new())),
            Box::new(|c: &SerialConfig| Err(TransportError::Busy(c.path.clone()))),
        );
        assert!(opened(&empty, "host").unwrap_err().contains("host"));
    }

    #[test]
    fn the_names_file_is_found_in_the_app_folders() {
        let root = std::env::temp_dir().join(format!("serialbot-cli-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&b).unwrap();
        assert_eq!(file(&[a.clone(), b.clone()]), Some(a.join(FILE_NAME)));
        std::fs::write(
            b.join(FILE_NAME),
            r#"{"names":[{"name":"x","by":"location","location":"COM1","port":"COM1"}]}"#,
        )
        .unwrap();
        assert_eq!(file(&[a.clone(), b.clone()]), Some(b.join(FILE_NAME)));
        assert_eq!(file(&[]), None);
        assert!(load(None).get().names.is_empty());
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(
            a.join(FILE_NAME),
            r#"{"names":[{"name":"y","by":"location","location":"COM2","port":"COM2"}]}"#,
        )
        .unwrap();
        assert_eq!(load(Some(&a)).get().names[0].name, "y");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
