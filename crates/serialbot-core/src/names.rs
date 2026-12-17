// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Port names the user keeps: "host" for COM5, found again after the
//! operating system numbers the port differently.
//!
//! A name is tied to a device in one of two ways:
//!
//! - [`Binding::Serial`]: the USB vendor id, product id and serial number.
//!   The device keeps its name in any USB socket, under any port name.
//!   Used only when the serial number is unique among the ports present
//!   when the name is given; cloned chips often all report the same one.
//! - [`Binding::Location`]: where the device is plugged in (the port's
//!   path; on Linux its `/dev/serial/by-path` entry, because `ttyUSB0` and
//!   `ttyUSB1` swap with plugging order), plus the USB ids when there are
//!   any. Used for devices without a usable serial number, such as most
//!   CH340 boards. The location includes the whole chain of USB hubs.
//!
//! A name never moves to a port it does not match: two devices with the
//! same serial number, or a different device in the remembered socket,
//! leave the name unbound ([`Status`]) rather than guessed.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::transport::serial::{PortInfo, PortKind};

/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 32;

/// The file names are kept in, in the app's config directory.
pub const FILE_NAME: &str = "ports.json";

/// Where Linux lists serial devices by the USB socket they are plugged in.
const BY_PATH: &str = "/dev/serial/by-path";

/// A port present now, as names see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    /// The name to open it by (`COM5`, `/dev/ttyUSB0`).
    pub path: String,
    /// USB vendor id, for USB devices.
    pub vid: Option<u16>,
    /// USB product id, for USB devices.
    pub pid: Option<u16>,
    /// USB serial number, if the device reports a non-empty one.
    pub serial: Option<String>,
    /// Where the device is plugged in: its `/dev/serial/by-path` entry on
    /// Linux when there is one, otherwise `path`.
    pub location: String,
}

impl Port {
    /// The port behind `info`, located through `/dev/serial/by-path` on
    /// Linux.
    pub fn from_info(info: &PortInfo) -> Self {
        Self::from_info_in(info, Path::new(BY_PATH))
    }

    /// Like [`Port::from_info`], with `by_path` as the by-path directory.
    pub fn from_info_in(info: &PortInfo, by_path: &Path) -> Self {
        let (vid, pid, serial) = match &info.kind {
            PortKind::Usb {
                vid,
                pid,
                serial_number,
                ..
            } => (
                Some(*vid),
                Some(*pid),
                serial_number
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            ),
            _ => (None, None, None),
        };
        Self {
            path: info.path.clone(),
            vid,
            pid,
            serial,
            location: location_in(&info.path, by_path),
        }
    }

    /// All ports in `infos`.
    pub fn all(infos: &[PortInfo]) -> Vec<Self> {
        infos.iter().map(Self::from_info).collect()
    }
}

/// The `by_path` entry linking to `path` (as `by-path:<entry>`), or `path`
/// itself when there is none.
fn location_in(path: &str, by_path: &Path) -> String {
    let Ok(target) = std::fs::canonicalize(path) else {
        return path.to_owned();
    };
    let mut entries: Vec<_> = std::fs::read_dir(by_path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| std::fs::canonicalize(e.path()).is_ok_and(|t| t == target))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    entries
        .into_iter()
        .next()
        .map_or_else(|| path.to_owned(), |e| format!("by-path:{e}"))
}

/// How a name finds its device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Binding {
    /// By USB vendor id, product id and serial number, in any socket.
    Serial,
    /// By where the device is plugged in (and its USB ids, if any).
    Location,
}

impl Binding {
    /// `"serial"` or `"location"`, as tools and the app report it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Serial => "serial",
            Self::Location => "location",
        }
    }
}

/// A name the user gave a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedName {
    /// The name.
    pub name: String,
    /// How it finds its device.
    pub by: Binding,
    /// USB vendor id, if the device had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vid: Option<u16>,
    /// USB product id, if the device had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u16>,
    /// USB serial number ([`Binding::Serial`] only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// Where the device was plugged in ([`Binding::Location`] only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// The port the device was last seen as.
    pub port: String,
}

/// Where a name stands among the ports present now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Its device is this port.
    Bound(String),
    /// No port present matches.
    Missing,
    /// Several ports match (same serial number); none gets the name.
    Ambiguous(Vec<String>),
    /// The remembered socket holds another device (other USB ids, or a
    /// device that another name claims by its serial number).
    OtherDevice(String),
}

impl Status {
    /// `"bound"`, `"missing"`, `"ambiguous"` or `"other_device"`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Bound(_) => "bound",
            Self::Missing => "missing",
            Self::Ambiguous(_) => "ambiguous",
            Self::OtherDevice(_) => "other_device",
        }
    }

    /// The ports involved: the bound port, the matching ports or the port
    /// holding another device.
    pub fn ports(&self) -> Vec<String> {
        match self {
            Self::Bound(p) | Self::OtherDevice(p) => vec![p.clone()],
            Self::Missing => Vec::new(),
            Self::Ambiguous(ports) => ports.clone(),
        }
    }
}

/// Why a name could not be given, found or used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    /// The name is empty, too long or reserved.
    #[error("{0}")]
    Invalid(String),
    /// Another device has this name.
    #[error("the name {name:?} is already used by {port}; pick another, such as \"{name}-2\"")]
    Taken {
        /// The name asked for.
        name: String,
        /// The port (or last seen port) of the device that has it.
        port: String,
    },
    /// No port with this path is present.
    #[error("no port {0} is present")]
    NoPort(String),
    /// No device has this name.
    #[error("no port is named {0:?}")]
    Unknown(String),
    /// The named device is not plugged in.
    #[error("the device named {name:?} (last seen as {port}) is not present")]
    Missing {
        /// The name.
        name: String,
        /// Where it was last seen.
        port: String,
    },
    /// Several ports match the name.
    #[error(
        "several ports match the name {name:?} ({}): they report the same serial number; name the port again",
        ports.join(", ")
    )]
    Ambiguous {
        /// The name.
        name: String,
        /// The matching ports.
        ports: Vec<String>,
    },
    /// The remembered socket holds another device.
    #[error(
        "the name {name:?} belongs to the device that was in {port}; another device is there now"
    )]
    OtherDevice {
        /// The name.
        name: String,
        /// The port now holding another device.
        port: String,
    },
    /// The names file could not be written.
    #[error("could not save port names: {0}")]
    Save(String),
}

/// The names the user keeps, as stored in [`FILE_NAME`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortNames {
    /// The names, in the order they were given.
    #[serde(default)]
    pub names: Vec<SavedName>,
}

impl PortNames {
    /// Each name with where it stands among `ports`.
    ///
    /// A port claimed by a name bound by serial number and by another bound
    /// by location goes to the serial number; the other name reports
    /// [`Status::OtherDevice`].
    pub fn resolve(&self, ports: &[Port]) -> Vec<(SavedName, Status)> {
        let mut out: Vec<(SavedName, Status)> = self
            .names
            .iter()
            .map(|n| (n.clone(), status(n, ports)))
            .collect();
        let by_serial: Vec<String> = out
            .iter()
            .filter(|(n, _)| n.by == Binding::Serial)
            .filter_map(|(_, s)| match s {
                Status::Bound(p) => Some(p.clone()),
                _ => None,
            })
            .collect();
        for (n, s) in &mut out {
            if n.by == Binding::Location
                && let Status::Bound(p) = s
                && by_serial.contains(p)
            {
                *s = Status::OtherDevice(p.clone());
            }
        }
        out
    }

    /// The name of the port at `path`, if one is bound to it.
    pub fn name_of(&self, ports: &[Port], path: &str) -> Option<(String, Binding)> {
        self.resolve(ports)
            .into_iter()
            .find(|(_, s)| matches!(s, Status::Bound(p) if p == path))
            .map(|(n, _)| (n.name, n.by))
    }

    /// The port named `name`, or why there is none.
    pub fn port_of(&self, ports: &[Port], name: &str) -> Result<String, NameError> {
        let (saved, status) = self
            .resolve(ports)
            .into_iter()
            .find(|(n, _)| n.name == name)
            .ok_or_else(|| NameError::Unknown(name.to_owned()))?;
        match status {
            Status::Bound(port) => Ok(port),
            Status::Missing => Err(NameError::Missing {
                name: saved.name,
                port: saved.port,
            }),
            Status::Ambiguous(ports) => Err(NameError::Ambiguous {
                name: saved.name,
                ports,
            }),
            Status::OtherDevice(port) => Err(NameError::OtherDevice {
                name: saved.name,
                port,
            }),
        }
    }

    /// Names the port at `path` `name`, replacing the name it had. Binds by
    /// serial number when the port's is unique among `ports`, otherwise by
    /// location.
    ///
    /// Fails when `name` is invalid, the port is not in `ports`, or another
    /// device has the name (even one not plugged in now).
    pub fn set(&mut self, ports: &[Port], path: &str, name: &str) -> Result<Binding, NameError> {
        let name = check_name(name, ports)?;
        let port = ports
            .iter()
            .find(|p| p.path == path)
            .ok_or_else(|| NameError::NoPort(path.to_owned()))?;
        let mine = self.name_of(ports, path).map(|(n, _)| n);
        if let Some(other) = self
            .names
            .iter()
            .find(|n| n.name == name && mine.as_deref() != Some(n.name.as_str()))
        {
            return Err(NameError::Taken {
                name,
                port: other.port.clone(),
            });
        }
        if let Some(old) = mine {
            self.names.retain(|n| n.name != old);
        }
        let serial_unique = port.serial.as_ref().is_some_and(|s| {
            ports
                .iter()
                .filter(|p| p.vid == port.vid && p.pid == port.pid && p.serial.as_ref() == Some(s))
                .count()
                == 1
        });
        let by = if serial_unique {
            Binding::Serial
        } else {
            Binding::Location
        };
        // A location name of this socket would only shadow the new name.
        self.names.retain(|n| {
            !(n.by == Binding::Location && n.location.as_deref() == Some(&port.location))
        });
        self.names.push(SavedName {
            name,
            by,
            vid: port.vid,
            pid: port.pid,
            serial: if serial_unique {
                port.serial.clone()
            } else {
                None
            },
            location: if serial_unique {
                None
            } else {
                Some(port.location.clone())
            },
            port: port.path.clone(),
        });
        Ok(by)
    }

    /// Forgets the name of the port at `path`; returns it, if it had one.
    pub fn clear(&mut self, ports: &[Port], path: &str) -> Option<String> {
        let (name, _) = self.name_of(ports, path)?;
        self.names.retain(|n| n.name != name);
        Some(name)
    }

    /// Forgets `name`; `false` if no device had it.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.names.len();
        self.names.retain(|n| n.name != name);
        self.names.len() != before
    }

    /// Records the port each present named device is now; `true` if any
    /// changed (so the file is worth saving).
    pub fn note_ports(&mut self, ports: &[Port]) -> bool {
        let mut changed = false;
        for (saved, status) in self.resolve(ports) {
            if let Status::Bound(port) = status
                && let Some(n) = self.names.iter_mut().find(|n| n.name == saved.name)
                && n.port != port
            {
                n.port = port;
                changed = true;
            }
        }
        changed
    }
}

/// Where `saved` stands among `ports`, before serial-over-location
/// precedence.
fn status(saved: &SavedName, ports: &[Port]) -> Status {
    match saved.by {
        Binding::Serial => {
            let mut matching: Vec<String> = ports
                .iter()
                .filter(|p| p.vid == saved.vid && p.pid == saved.pid && p.serial == saved.serial)
                .map(|p| p.path.clone())
                .collect();
            match matching.len() {
                0 => Status::Missing,
                1 => Status::Bound(matching.remove(0)),
                _ => Status::Ambiguous(matching),
            }
        }
        Binding::Location => match ports
            .iter()
            .find(|p| Some(&p.location) == saved.location.as_ref())
        {
            None => Status::Missing,
            Some(p) if saved.vid.is_some() && (p.vid, p.pid) != (saved.vid, saved.pid) => {
                Status::OtherDevice(p.path.clone())
            }
            Some(p) => Status::Bound(p.path.clone()),
        },
    }
}

/// `name` trimmed, or why it cannot be a port name.
fn check_name(name: &str, ports: &[Port]) -> Result<String, NameError> {
    let name = name.trim();
    let invalid = |why: String| Err(NameError::Invalid(why));
    if name.is_empty() {
        return invalid("a port name cannot be empty".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return invalid(format!(
            "a port name has at most {MAX_NAME_CHARS} characters"
        ));
    }
    if name.chars().any(char::is_control) {
        return invalid("a port name cannot contain control characters".into());
    }
    if name.contains("://") {
        return invalid("a port name cannot look like a network address".into());
    }
    if let Some(digits) = name.strip_prefix('s')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        return invalid("a port name cannot look like a session id (s1, s2, ...)".into());
    }
    if ports.iter().any(|p| p.path == name) {
        return invalid("a port name cannot be another port's system name".into());
    }
    Ok(name.to_owned())
}

/// The names kept in a file, shared by everything in one program.
#[derive(Debug)]
pub struct NameBook {
    file: Option<PathBuf>,
    names: Mutex<PortNames>,
}

impl NameBook {
    /// The names in `file` (none if it is missing or unreadable; an
    /// unreadable file is left alone until the next change rewrites it).
    pub fn open(file: PathBuf) -> Self {
        let names = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            file: Some(file),
            names: Mutex::new(names),
        }
    }

    /// A book that is never saved, holding `names`.
    pub fn in_memory(names: PortNames) -> Self {
        Self {
            file: None,
            names: Mutex::new(names),
        }
    }

    /// The names now.
    pub fn get(&self) -> PortNames {
        self.lock().clone()
    }

    /// Changes the names with `change` and saves them when it succeeds and
    /// changed anything. A failed change or save keeps the names as they
    /// were.
    pub fn update<R>(
        &self,
        change: impl FnOnce(&mut PortNames) -> Result<R, NameError>,
    ) -> Result<R, NameError> {
        let mut names = self.lock();
        let mut changed = names.clone();
        let result = change(&mut changed)?;
        if *names != changed {
            self.save(&changed)?;
            *names = changed;
        }
        Ok(result)
    }

    /// Records where named devices are now (see [`PortNames::note_ports`]),
    /// saving if anything moved. A failed save is ignored: the next change
    /// writes the file again.
    pub fn note_ports(&self, ports: &[Port]) {
        let _ = self.update(|n| {
            n.note_ports(ports);
            Ok(())
        });
    }

    fn save(&self, names: &PortNames) -> Result<(), NameError> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let text =
            serde_json::to_string_pretty(names).map_err(|e| NameError::Save(e.to_string()))?;
        let failed = |e: std::io::Error| NameError::Save(format!("{}: {e}", file.display()));
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, text + "\n")
            .and_then(|()| std::fs::rename(&tmp, file))
            .map_err(failed)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PortNames> {
        self.names
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Default for NameBook {
    fn default() -> Self {
        Self::in_memory(PortNames::default())
    }
}

/// Lists the ports present, for [`port_finder`].
pub type Lister = dyn Fn() -> Result<Vec<PortInfo>, crate::transport::TransportError> + Send + Sync;

/// A [`crate::manager::PortFinder`] that follows named devices: a lost
/// session whose alias is a saved name (or whose port was a named device's
/// last port) reopens wherever that device is now.
pub fn port_finder(book: Arc<NameBook>, list: Arc<Lister>) -> Arc<crate::manager::PortFinder> {
    Arc::new(move |path: &str, alias: Option<&str>| {
        let names = book.get();
        let name = alias
            .filter(|a| names.names.iter().any(|n| n.name == *a))
            .map(str::to_owned)
            .or_else(|| {
                names
                    .names
                    .iter()
                    .find(|n| n.port == path)
                    .map(|n| n.name.clone())
            })?;
        let ports = Port::all(&list().ok()?);
        names.port_of(&ports, &name).ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb(path: &str, vid: u16, pid: u16, serial: Option<&str>) -> Port {
        Port {
            path: path.into(),
            vid: Some(vid),
            pid: Some(pid),
            serial: serial.map(Into::into),
            location: path.into(),
        }
    }

    fn at(mut port: Port, location: &str) -> Port {
        port.location = location.into();
        port
    }

    const CH340: (u16, u16) = (0x1a86, 0x7523);
    const FTDI: (u16, u16) = (0x0403, 0x6001);

    fn ch340(path: &str) -> Port {
        usb(path, CH340.0, CH340.1, None)
    }

    fn ftdi(path: &str, serial: &str) -> Port {
        usb(path, FTDI.0, FTDI.1, Some(serial))
    }

    #[test]
    fn a_unique_serial_number_follows_the_device_to_another_port() {
        let mut names = PortNames::default();
        let before = [ftdi("COM5", "A1"), ch340("COM3")];
        assert_eq!(names.set(&before, "COM5", "host"), Ok(Binding::Serial));
        let after = [ch340("COM3"), ftdi("COM9", "A1")];
        assert_eq!(names.port_of(&after, "host"), Ok("COM9".into()));
        assert_eq!(
            names.name_of(&after, "COM9"),
            Some(("host".into(), Binding::Serial))
        );
        assert_eq!(names.name_of(&after, "COM3"), None);
        assert!(names.note_ports(&after));
        assert_eq!(names.names[0].port, "COM9");
        assert!(!names.note_ports(&after));
    }

    #[test]
    fn identical_boards_without_serial_numbers_are_told_apart_by_socket() {
        let mut names = PortNames::default();
        let ports = [
            at(ch340("/dev/ttyUSB0"), "by-path:usb-0:1.1"),
            at(ch340("/dev/ttyUSB1"), "by-path:usb-0:1.2"),
            at(ch340("/dev/ttyUSB2"), "by-path:usb-0:1.3"),
        ];
        for (path, name) in [
            ("/dev/ttyUSB0", "left"),
            ("/dev/ttyUSB1", "middle"),
            ("/dev/ttyUSB2", "right"),
        ] {
            assert_eq!(names.set(&ports, path, name), Ok(Binding::Location));
        }
        // After a reboot the kernel numbers them in another order.
        let reboot = [
            at(ch340("/dev/ttyUSB0"), "by-path:usb-0:1.3"),
            at(ch340("/dev/ttyUSB1"), "by-path:usb-0:1.1"),
            at(ch340("/dev/ttyUSB2"), "by-path:usb-0:1.2"),
        ];
        assert_eq!(names.port_of(&reboot, "left"), Ok("/dev/ttyUSB1".into()));
        assert_eq!(names.port_of(&reboot, "middle"), Ok("/dev/ttyUSB2".into()));
        assert_eq!(names.port_of(&reboot, "right"), Ok("/dev/ttyUSB0".into()));
    }

    #[test]
    fn boards_behind_chained_hubs_keep_their_names() {
        let mut names = PortNames::default();
        let hub = |tty: &str, chain: &str| {
            at(
                ch340(tty),
                &format!("by-path:pci-0000:00:14.0-usb-0:{chain}:1.0-port0"),
            )
        };
        let ports = [hub("/dev/ttyUSB0", "1.4.1"), hub("/dev/ttyUSB1", "1.4.2.3")];
        names.set(&ports, "/dev/ttyUSB0", "first").unwrap();
        names.set(&ports, "/dev/ttyUSB1", "second").unwrap();
        let replugged = [hub("/dev/ttyUSB0", "1.4.2.3"), hub("/dev/ttyUSB1", "1.4.1")];
        assert_eq!(
            names.port_of(&replugged, "first"),
            Ok("/dev/ttyUSB1".into())
        );
        assert_eq!(
            names.port_of(&replugged, "second"),
            Ok("/dev/ttyUSB0".into())
        );
        // The whole hub moved to another socket of the computer: the names
        // wait for their sockets instead of landing on other boards.
        let moved = [hub("/dev/ttyUSB0", "2.4.1"), hub("/dev/ttyUSB1", "2.4.2.3")];
        assert!(
            names
                .resolve(&moved)
                .iter()
                .all(|(_, s)| *s == Status::Missing)
        );
        assert_eq!(names.name_of(&moved, "/dev/ttyUSB0"), None);
    }

    #[test]
    fn names_hold_whatever_order_the_ports_are_numbered_in() {
        // Four boards without serial numbers and two with: the computer
        // numbers them in a different order each time.
        let boards = |order: &[usize]| -> Vec<Port> {
            order
                .iter()
                .enumerate()
                .map(|(n, &board)| {
                    let tty = format!("/dev/ttyUSB{n}");
                    match board {
                        0..=3 => at(ch340(&tty), &format!("by-path:usb-0:1.{board}")),
                        4 => at(ftdi(&tty, "F4"), &format!("by-path:usb-0:2.{n}")),
                        _ => at(ftdi(&tty, "F5"), &format!("by-path:usb-0:3.{n}")),
                    }
                })
                .collect()
        };
        let first: Vec<usize> = (0..6).collect();
        let mut names = PortNames::default();
        let ports = boards(&first);
        for board in 0..6 {
            names
                .set(
                    &ports,
                    &format!("/dev/ttyUSB{board}"),
                    &format!("board{board}"),
                )
                .unwrap();
        }
        let mut order = first;
        let mut seed: u32 = 7;
        for _ in 0..50 {
            for i in (1..order.len()).rev() {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                order.swap(i, (seed >> 16) as usize % (i + 1));
            }
            let ports = boards(&order);
            for (n, &board) in order.iter().enumerate() {
                assert_eq!(
                    names.port_of(&ports, &format!("board{board}")),
                    Ok(format!("/dev/ttyUSB{n}")),
                    "order {order:?}"
                );
            }
        }
    }

    #[test]
    fn a_board_that_changes_identity_in_download_mode_keeps_both_names() {
        let mut names = PortNames::default();
        let normal = [usb("COM7", 0x2341, 0x8036, None)];
        names.set(&normal, "COM7", "leo").unwrap();
        // The bootloader comes up with another product id and port.
        let download = [usb("COM8", 0x2341, 0x0036, None)];
        assert_eq!(names.resolve(&download)[0].1, Status::Missing);
        assert_eq!(names.name_of(&download, "COM8"), None);
        names.set(&download, "COM8", "leo-download").unwrap();
        // Back in normal mode, each name finds its own form of the board.
        assert_eq!(names.port_of(&normal, "leo"), Ok("COM7".into()));
        assert_eq!(
            names
                .port_of(&normal, "leo-download")
                .unwrap_err()
                .to_string(),
            "the device named \"leo-download\" (last seen as COM8) is not present"
        );
        // A board whose identity stays but whose port number changes is
        // found under the new number.
        let mut s3 = PortNames::default();
        s3.set(&[usb("COM3", 0x303a, 0x1001, Some("F4:12"))], "COM3", "esp")
            .unwrap();
        assert_eq!(
            s3.port_of(&[usb("COM11", 0x303a, 0x1001, Some("F4:12"))], "esp"),
            Ok("COM11".into())
        );
    }

    #[test]
    fn a_repeated_serial_number_falls_back_to_the_socket() {
        let mut names = PortNames::default();
        let clones = [ftdi("COM5", "A50285BI"), ftdi("COM6", "A50285BI")];
        assert_eq!(names.set(&clones, "COM5", "a"), Ok(Binding::Location));
        assert_eq!(names.set(&clones, "COM6", "b"), Ok(Binding::Location));
        assert_eq!(names.names[0].serial, None);
        assert_eq!(names.port_of(&clones, "a"), Ok("COM5".into()));
        assert_eq!(names.port_of(&clones, "b"), Ok("COM6".into()));
    }

    #[test]
    fn two_devices_with_a_named_serial_number_leave_the_name_unbound() {
        let mut names = PortNames::default();
        assert_eq!(
            names.set(&[ftdi("COM5", "X")], "COM5", "host"),
            Ok(Binding::Serial)
        );
        let twins = [ftdi("COM5", "X"), ftdi("COM7", "X")];
        let status = &names.resolve(&twins)[0].1;
        assert_eq!(
            *status,
            Status::Ambiguous(vec!["COM5".into(), "COM7".into()])
        );
        assert_eq!((status.as_str(), status.ports().len()), ("ambiguous", 2));
        assert_eq!(names.name_of(&twins, "COM5"), None);
        let err = names.port_of(&twins, "host").unwrap_err();
        assert!(matches!(err, NameError::Ambiguous { .. }));
        assert!(err.to_string().contains("COM5, COM7"), "{err}");
    }

    #[test]
    fn another_device_in_the_remembered_socket_does_not_get_the_name() {
        let mut names = PortNames::default();
        names.set(&[ch340("COM3")], "COM3", "board").unwrap();
        let swapped = [usb("COM3", 0x10c4, 0xea60, None)];
        let status = &names.resolve(&swapped)[0].1;
        assert_eq!(*status, Status::OtherDevice("COM3".into()));
        assert_eq!(
            (status.as_str(), status.ports()),
            ("other_device", vec!["COM3".into()])
        );
        assert_eq!(names.name_of(&swapped, "COM3"), None);
        assert!(matches!(
            names.port_of(&swapped, "board"),
            Err(NameError::OtherDevice { .. })
        ));
        // The same model in that socket cannot be told apart, so it is named.
        assert_eq!(names.port_of(&[ch340("COM3")], "board"), Ok("COM3".into()));
        assert_eq!(Status::Bound("COM3".into()).as_str(), "bound");
        assert_eq!(Status::Missing.ports(), Vec::<String>::new());
    }

    #[test]
    fn naming_a_device_by_serial_number_forgets_its_socket_name() {
        let mut names = PortNames::default();
        names.set(&[ch340("COM3")], "COM3", "cheap").unwrap();
        // A board with a serial number now sits in that socket.
        let ports = [usb("COM3", CH340.0, CH340.1, Some("S1"))];
        assert_eq!(names.set(&ports, "COM3", "good"), Ok(Binding::Serial));
        assert_eq!(names.names.len(), 1);
        assert_eq!(
            names.name_of(&ports, "COM3").map(|n| n.0),
            Some("good".into())
        );
    }

    #[test]
    fn a_location_name_yields_to_a_serial_name_on_the_same_port() {
        let names = PortNames {
            names: vec![
                SavedName {
                    name: "socket".into(),
                    by: Binding::Location,
                    vid: Some(FTDI.0),
                    pid: Some(FTDI.1),
                    serial: None,
                    location: Some("COM5".into()),
                    port: "COM5".into(),
                },
                SavedName {
                    name: "device".into(),
                    by: Binding::Serial,
                    vid: Some(FTDI.0),
                    pid: Some(FTDI.1),
                    serial: Some("A1".into()),
                    location: None,
                    port: "COM9".into(),
                },
            ],
        };
        let ports = [ftdi("COM5", "A1")];
        assert_eq!(
            names.name_of(&ports, "COM5"),
            Some(("device".into(), Binding::Serial))
        );
        assert_eq!(
            names.resolve(&ports)[0].1,
            Status::OtherDevice("COM5".into())
        );
    }

    #[test]
    fn names_are_unique_even_for_unplugged_devices() {
        let mut names = PortNames::default();
        names.set(&[ftdi("COM5", "A1")], "COM5", "host").unwrap();
        let other = [ftdi("COM6", "B2")];
        let err = names.set(&other, "COM6", " host ").unwrap_err();
        assert_eq!(
            err,
            NameError::Taken {
                name: "host".into(),
                port: "COM5".into()
            }
        );
        assert!(err.to_string().contains("host-2"));
        assert_eq!(names.set(&other, "COM6", "host-2"), Ok(Binding::Serial));
    }

    #[test]
    fn renaming_a_port_replaces_its_name() {
        let mut names = PortNames::default();
        let ports = [ftdi("COM5", "A1")];
        names.set(&ports, "COM5", "host").unwrap();
        names.set(&ports, "COM5", "host").unwrap();
        names.set(&ports, "COM5", "main").unwrap();
        assert_eq!(names.names.len(), 1);
        assert_eq!(
            names.name_of(&ports, "COM5").map(|n| n.0),
            Some("main".into())
        );
        assert_eq!(names.clear(&ports, "COM5"), Some("main".into()));
        assert_eq!(names.clear(&ports, "COM5"), None);
        assert!(names.names.is_empty());
    }

    #[test]
    fn unknown_and_unplugged_names_say_so() {
        let mut names = PortNames::default();
        names.set(&[ftdi("COM5", "A1")], "COM5", "host").unwrap();
        assert_eq!(
            names.port_of(&[], "host"),
            Err(NameError::Missing {
                name: "host".into(),
                port: "COM5".into()
            })
        );
        assert_eq!(
            names.port_of(&[], "nope"),
            Err(NameError::Unknown("nope".into()))
        );
        assert_eq!(
            names.set(&[], "COM5", "x"),
            Err(NameError::NoPort("COM5".into()))
        );
        assert!(names.remove("host"));
        assert!(!names.remove("host"));
    }

    #[test]
    fn bad_names_are_refused() {
        let mut names = PortNames::default();
        let ports = [ftdi("COM5", "A1"), ch340("COM3")];
        let long = "x".repeat(33);
        for bad in ["", "  ", "s12", "tcp://x:1", "a\nb", "COM3", long.as_str()] {
            assert!(
                matches!(names.set(&ports, "COM5", bad), Err(NameError::Invalid(_))),
                "{bad:?}"
            );
        }
        assert!(names.set(&ports, "COM5", "s").is_ok());
        assert!(names.set(&ports, "COM5", "s1x").is_ok());
        assert!(names.set(&ports, "COM5", "主机").is_ok());
        assert!(names.set(&ports, "COM5", &"字".repeat(32)).is_ok());
    }

    #[test]
    fn ports_without_usb_ids_are_named_by_path() {
        let mut names = PortNames::default();
        let pty = Port {
            path: "/dev/pts/3".into(),
            vid: None,
            pid: None,
            serial: None,
            location: "/dev/pts/3".into(),
        };
        assert_eq!(
            names.set(std::slice::from_ref(&pty), "/dev/pts/3", "pty"),
            Ok(Binding::Location)
        );
        assert_eq!(names.port_of(&[pty], "pty"), Ok("/dev/pts/3".into()));
        assert_eq!(
            (Binding::Serial.as_str(), Binding::Location.as_str()),
            ("serial", "location")
        );
    }

    #[test]
    fn port_info_becomes_a_port_located_by_path() {
        let dir = std::env::temp_dir().join(format!("serialbot-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("by-path")).unwrap();
        let dev = dir.join("ttyUSB7");
        std::fs::write(&dev, b"").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            &dev,
            dir.join("by-path")
                .join("pci-0000:00:14.0-usb-0:2:1.0-port0"),
        )
        .unwrap();
        let info = PortInfo {
            path: dev.to_string_lossy().into_owned(),
            kind: PortKind::Usb {
                vid: CH340.0,
                pid: CH340.1,
                serial_number: Some("  ".into()),
                manufacturer: None,
                product: None,
            },
        };
        let port = Port::from_info_in(&info, &dir.join("by-path"));
        assert_eq!(port.serial, None, "a blank serial number is none");
        assert_eq!(port.vid, Some(CH340.0));
        #[cfg(unix)]
        assert_eq!(port.location, "by-path:pci-0000:00:14.0-usb-0:2:1.0-port0");
        let missing = PortInfo {
            path: "COM42".into(),
            kind: PortKind::Pci,
        };
        let port = Port::from_info_in(&missing, &dir.join("by-path"));
        assert_eq!((port.location.as_str(), port.vid), ("COM42", None));
        assert_eq!(Port::all(&[missing]).len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_finder_follows_named_devices_only() {
        let info = |path: &str, serial: &str| PortInfo {
            path: path.into(),
            kind: PortKind::Usb {
                vid: FTDI.0,
                pid: FTDI.1,
                serial_number: Some(serial.into()),
                manufacturer: None,
                product: None,
            },
        };
        let book = Arc::new(NameBook::default());
        let before = [ftdi("/dev/ttyUSB0", "A1")];
        book.update(|n| n.set(&before, "/dev/ttyUSB0", "host"))
            .unwrap();
        let now = vec![info("/dev/ttyUSB3", "A1"), info("/dev/ttyUSB0", "B2")];
        let find = port_finder(Arc::clone(&book), Arc::new(move || Ok(now.clone())));
        assert_eq!(
            find("/dev/ttyUSB0", Some("host")),
            Some("/dev/ttyUSB3".into())
        );
        // A session opened without the alias is found by its last port.
        assert_eq!(find("/dev/ttyUSB0", None), Some("/dev/ttyUSB3".into()));
        assert_eq!(
            find("/dev/ttyUSB0", Some("renamed")),
            Some("/dev/ttyUSB3".into())
        );
        assert_eq!(find("/dev/ttyUSB9", Some("other")), None);
        let gone = port_finder(book, Arc::new(|| Ok(Vec::new())));
        assert_eq!(gone("/dev/ttyUSB0", Some("host")), None);
    }

    #[test]
    fn the_book_saves_changes_and_reads_them_back() {
        let dir = std::env::temp_dir().join(format!("serialbot-book-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join(FILE_NAME);
        let book = NameBook::open(file.clone());
        assert!(book.get().names.is_empty());
        let ports = [ftdi("COM5", "A1")];
        assert_eq!(
            book.update(|n| n.set(&ports, "COM5", "host")),
            Ok(Binding::Serial)
        );
        // A refused change keeps the names as they were.
        assert!(book.update(|n| n.set(&ports, "COM5", "")).is_err());
        let again = NameBook::open(file.clone());
        assert_eq!(again.get().port_of(&ports, "host"), Ok("COM5".into()));
        again.note_ports(&[ftdi("COM8", "A1")]);
        assert_eq!(NameBook::open(file.clone()).get().names[0].port, "COM8");
        // A broken file reads as no names.
        std::fs::write(&file, b"{nope").unwrap();
        assert!(NameBook::open(file).get().names.is_empty());
        // A book that cannot write says so and keeps its names.
        std::fs::write(dir.join("plain"), b"").unwrap();
        let blocked = NameBook::open(dir.join("plain").join(FILE_NAME));
        assert!(matches!(
            blocked.update(|n| n.set(&ports, "COM5", "host")),
            Err(NameError::Save(_))
        ));
        assert!(blocked.get().names.is_empty());
        assert!(
            NameBook::default()
                .update(|n| n.set(&ports, "COM5", "h"))
                .is_ok()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
