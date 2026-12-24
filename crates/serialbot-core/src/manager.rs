// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! The session manager: the single owner of every open port.
//!
//! Windows, the MCP server and the CLI all go through one manager per
//! process, so a port can never be opened twice by the same app and every
//! client sees the same sessions.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::clock::Clock;
use crate::session::{Session, SessionError, SessionId, SessionOptions, SessionState};
use crate::transport::serial::SerialConfig;
use crate::transport::{Connection, TransportError, TransportInfo};

/// Opens a connection for a configuration. Production code uses
/// [`crate::transport::serial::open`]; tests inject mock connections.
pub type Opener = dyn Fn(&SerialConfig) -> Result<Connection, TransportError> + Send + Sync;

/// Errors returned by the manager.
#[derive(Debug, thiserror::Error)]
pub enum ManagerError {
    /// No session has this id.
    #[error("no session {0}")]
    UnknownSession(SessionId),
    /// No session has this alias.
    #[error("no session named {0:?}")]
    UnknownAlias(String),
    /// Another call is opening this port right now.
    #[error("{0} is being opened by another request")]
    PortOpening(String),
    /// Another call that is opening a port right now reserved this alias.
    #[error("the name {0:?} is reserved by a port being opened")]
    AliasReserved(String),
    /// Another live session already holds the port.
    #[error("{port} is already open in session {session}")]
    PortInUse {
        /// The port that was requested.
        port: String,
        /// The session holding it.
        session: SessionId,
    },
    /// The alias is taken by another session.
    #[error("the name {alias:?} is already used by session {session}")]
    AliasInUse {
        /// The requested alias.
        alias: String,
        /// The session using it.
        session: SessionId,
    },
    /// Opening or running the session failed.
    #[error(transparent)]
    Session(#[from] SessionError),
}

impl From<TransportError> for ManagerError {
    fn from(e: TransportError) -> Self {
        Self::Session(SessionError::Transport(e))
    }
}

/// Snapshot of a session for listings (UI tabs, `session.list`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    /// Session id.
    pub id: SessionId,
    /// User-chosen name, if any.
    pub alias: Option<String>,
    /// Connection description.
    pub info: TransportInfo,
    /// Lifecycle state.
    pub state: SessionState,
    /// Whether the manager reopens the port when the device comes back
    /// (see [`SessionManager::reconnect_lost`]).
    pub auto_reconnect: bool,
    /// Whether AI agents may use it (see [`SessionManager::set_ai_access`]).
    pub ai_access: bool,
    /// Whether its port was handed back on request (see
    /// [`SessionManager::release`]); it waits for a manual reopen.
    pub released: bool,
    /// How its reader thread is scheduled (see [`crate::priority`]).
    pub read_priority: crate::priority::ReadPriority,
}

/// Finds where a lost session's device is now: given the port it was on
/// and the session's alias, the port to reopen, or `None` to try the same
/// port again (see [`SessionManager::set_port_finder`]).
pub type PortFinder = dyn Fn(&str, Option<&str>) -> Option<String> + Send + Sync;

/// Owns all sessions of the process.
pub struct SessionManager {
    sessions: Mutex<Registry>,
    next_id: Mutex<u32>,
    opener: Box<Opener>,
    clock: Arc<dyn Clock>,
    options: SessionOptions,
    finder: Mutex<Option<Arc<PortFinder>>>,
}

impl std::fmt::Debug for SessionManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionManager")
            .field("sessions", &self.list())
            .finish_non_exhaustive()
    }
}

/// Sessions plus the ports currently being opened.
#[derive(Default)]
struct Registry {
    sessions: BTreeMap<SessionId, Arc<Session>>,
    /// Ports reserved by an open call in progress (normalized names).
    opening: HashSet<String>,
    /// Aliases reserved by an open call in progress.
    opening_aliases: HashSet<String>,
    /// How each session's port was opened, for reconnecting.
    configs: HashMap<SessionId, SerialConfig>,
    /// Sessions to reconnect automatically.
    auto: HashSet<SessionId>,
    /// Sessions whose port was handed back on purpose: not reconnected
    /// automatically until reopened by hand.
    released: HashSet<SessionId>,
    /// Sessions the user withheld from AI agents.
    ai_blocked: HashSet<SessionId>,
}

impl SessionManager {
    /// Creates a manager that opens ports with `opener`.
    pub fn new(opener: Box<Opener>, clock: Arc<dyn Clock>, options: SessionOptions) -> Self {
        Self {
            sessions: Mutex::new(Registry::default()),
            next_id: Mutex::new(1),
            opener,
            clock,
            options,
            finder: Mutex::new(None),
        }
    }

    /// Lets [`SessionManager::reconnect`] follow a device that came back
    /// under another port name (a board that rebooted and was numbered
    /// anew): `finder` names the port to reopen. The session continues on
    /// that port, and later reconnects start from it.
    pub fn set_port_finder(&self, finder: Arc<PortFinder>) {
        *self
            .finder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(finder);
    }

    /// Creates a manager for real serial ports and network endpoints (see
    /// [`crate::transport::open`]) using the system clock.
    pub fn with_serial_ports() -> Self {
        Self::new(
            Box::new(crate::transport::open),
            Arc::new(crate::clock::SystemClock),
            SessionOptions::default(),
        )
    }

    /// Opens `config.path` in a new session.
    ///
    /// Fails with [`ManagerError::PortInUse`] if an open session already
    /// holds the port (closed or disconnected sessions do not block it), and
    /// with [`ManagerError::AliasInUse`] if `alias` is taken.
    pub fn open(
        &self,
        config: &SerialConfig,
        alias: Option<String>,
    ) -> Result<Arc<Session>, ManagerError> {
        let wanted = port_key(&config.path);
        // Reserve the port under the lock, then open it *without* the lock:
        // an OS open can take seconds (Bluetooth ports on Windows), and
        // listing sessions must not stall meanwhile.
        {
            let mut reg = self.lock();
            if let Some(holder) = reg
                .sessions
                .values()
                .find(|s| s.state() == SessionState::Open && port_key(&s.info().name) == wanted)
            {
                return Err(ManagerError::PortInUse {
                    port: config.path.clone(),
                    session: holder.id(),
                });
            }
            if reg.opening.contains(&wanted) {
                return Err(ManagerError::PortOpening(config.path.clone()));
            }
            if let Some(name) = &alias {
                check_alias_free(&reg.sessions, name, None)?;
                if reg.opening_aliases.contains(name) {
                    return Err(ManagerError::AliasReserved(name.clone()));
                }
                reg.opening_aliases.insert(name.clone());
            }
            reg.opening.insert(wanted.clone());
        }
        let started = (self.opener)(config)
            .map_err(ManagerError::from)
            .and_then(|connection| {
                Session::start(
                    self.allocate_id(),
                    connection,
                    Arc::clone(&self.clock),
                    self.options,
                )
                .map_err(ManagerError::from)
            });
        let mut reg = self.lock();
        reg.opening.remove(&wanted);
        if let Some(name) = &alias {
            reg.opening_aliases.remove(name);
        }
        let session = Arc::new(started?);
        session.set_alias(alias);
        reg.sessions.insert(session.id(), Arc::clone(&session));
        reg.configs.insert(session.id(), config.clone());
        Ok(session)
    }

    /// Reopens the port of a disconnected or failed session with its
    /// original settings and continues the session (same id, alias and log;
    /// see [`Session::reattach`]). Does nothing for an open session.
    ///
    /// Fails if the device is not back yet (the opener's error), if another
    /// open session now holds the port ([`ManagerError::PortInUse`]), or if
    /// the session was closed.
    pub fn reconnect(&self, id: SessionId) -> Result<(), ManagerError> {
        let finder = self
            .finder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let moved = finder.and_then(|find| {
            let (path, alias) = {
                let reg = self.lock();
                let session = reg.sessions.get(&id)?;
                (reg.configs.get(&id)?.path.clone(), session.alias())
            };
            find(&path, alias.as_deref()).filter(|new| port_key(new) != port_key(&path))
        });
        let (session, config, key) = {
            let mut reg = self.lock();
            let session = reg
                .sessions
                .get(&id)
                .cloned()
                .ok_or(ManagerError::UnknownSession(id))?;
            match session.state() {
                SessionState::Open => return Ok(()),
                SessionState::Closed => {
                    return Err(SessionError::NotOpen(SessionState::Closed).into());
                }
                SessionState::Disconnected | SessionState::Failed(_) => {}
            }
            let mut config = reg
                .configs
                .get(&id)
                .cloned()
                .ok_or(ManagerError::UnknownSession(id))?;
            if let Some(path) = &moved {
                config.path.clone_from(path);
            }
            let key = port_key(&config.path);
            if let Some(holder) = reg.sessions.values().find(|s| {
                s.id() != id && s.state() == SessionState::Open && port_key(&s.info().name) == key
            }) {
                return Err(ManagerError::PortInUse {
                    port: config.path.clone(),
                    session: holder.id(),
                });
            }
            if !reg.opening.insert(key.clone()) {
                return Err(ManagerError::PortOpening(config.path.clone()));
            }
            (session, config, key)
        };
        // Open without the lock, as in `open`.
        let result = (self.opener)(&config)
            .map_err(ManagerError::from)
            .and_then(|connection| session.reattach(connection).map_err(ManagerError::from));
        let mut reg = self.lock();
        reg.opening.remove(&key);
        if result.is_ok() {
            reg.released.remove(&id);
            if moved.is_some() {
                reg.configs.insert(id, config);
            }
        }
        result
    }

    /// Like [`SessionManager::reconnect`], but with new port settings (baud
    /// rate, framing, …) that are kept for later reconnects. The path must
    /// name the session's port; settings stay unchanged if reopening fails.
    pub fn reopen(&self, id: SessionId, config: &SerialConfig) -> Result<(), ManagerError> {
        let previous = {
            let mut reg = self.lock();
            let current = reg
                .configs
                .get(&id)
                .cloned()
                .ok_or(ManagerError::UnknownSession(id))?;
            if port_key(&current.path) != port_key(&config.path) {
                return Err(TransportError::InvalidConfig(format!(
                    "session {id} is on {}, not {}",
                    current.path, config.path
                ))
                .into());
            }
            reg.configs.insert(id, config.clone());
            current
        };
        let result = self.reconnect(id);
        if let (Err(_), Some(slot)) = (&result, self.lock().configs.get_mut(&id)) {
            *slot = previous;
        }
        result
    }

    /// Hands a session's port back to the operating system, keeping the
    /// session and its log (see [`Session::release`]). Automatic
    /// reconnecting leaves it alone until [`SessionManager::reconnect`]
    /// reopens it.
    pub fn release(&self, id: SessionId) -> Result<(), ManagerError> {
        let session = self.get(id)?;
        session.release()?;
        self.lock().released.insert(id);
        Ok(())
    }

    /// Whether the session's port was handed back with
    /// [`SessionManager::release`] and not reopened since (false for
    /// unknown sessions).
    pub fn is_released(&self, id: SessionId) -> bool {
        self.lock().released.contains(&id)
    }

    /// Changes a session's baud rate without closing the port, and
    /// remembers it for reconnecting.
    pub fn set_baud_rate(&self, id: SessionId, baud_rate: u32) -> Result<(), ManagerError> {
        if baud_rate == 0 {
            return Err(TransportError::InvalidConfig("baud rate must be positive".into()).into());
        }
        let session = self.get(id)?;
        session.set_baud_rate(baud_rate)?;
        if let Some(config) = self.lock().configs.get_mut(&id) {
            config.baud_rate = baud_rate;
        }
        Ok(())
    }

    /// The rate a session's port is set to; network endpoints have one too,
    /// which means nothing.
    pub fn baud_rate(&self, id: SessionId) -> Result<u32, ManagerError> {
        self.lock()
            .configs
            .get(&id)
            .map(|c| c.baud_rate)
            .ok_or(ManagerError::UnknownSession(id))
    }

    /// Finds a session's baud rate by listening ([`Session::detect_baud`]).
    /// The rate itself is not changed: call
    /// [`SessionManager::set_baud_rate`] with the one to use.
    pub fn detect_baud(
        &self,
        id: SessionId,
        timing: &crate::baud::Timing,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(crate::baud::Progress),
        actor: crate::log::Actor,
    ) -> Result<crate::baud::Report, ManagerError> {
        let session = self.get(id)?;
        let current = self.baud_rate(id)?;
        Ok(session.detect_baud(current, timing, cancel, progress, actor)?)
    }

    /// Turns automatic reconnecting of a session on or off.
    pub fn set_auto_reconnect(&self, id: SessionId, on: bool) -> Result<(), ManagerError> {
        let mut reg = self.lock();
        if !reg.sessions.contains_key(&id) {
            return Err(ManagerError::UnknownSession(id));
        }
        if on {
            reg.auto.insert(id);
        } else {
            reg.auto.remove(&id);
        }
        Ok(())
    }

    /// Tries once to reconnect every disconnected or failed session that
    /// has automatic reconnecting on; returns the ids that reconnected.
    /// Callers run this periodically (the app about once a second). A
    /// device that is not back yet is simply tried again next time.
    pub fn reconnect_lost(&self) -> Vec<SessionId> {
        let lost: Vec<SessionId> = {
            let reg = self.lock();
            reg.auto
                .iter()
                .copied()
                .filter(|id| !reg.released.contains(id))
                .filter(|id| {
                    reg.sessions.get(id).is_some_and(|s| {
                        matches!(
                            s.state(),
                            SessionState::Disconnected | SessionState::Failed(_)
                        )
                    })
                })
                .collect()
        };
        let mut lost = lost;
        lost.sort_unstable();
        lost.into_iter()
            .filter(|&id| self.reconnect(id).is_ok())
            .collect()
    }

    /// Lets AI agents use a session or withholds it from them. Sessions
    /// start shared; the MCP tools refuse withheld ones.
    pub fn set_ai_access(&self, id: SessionId, allowed: bool) -> Result<(), ManagerError> {
        let mut reg = self.lock();
        if !reg.sessions.contains_key(&id) {
            return Err(ManagerError::UnknownSession(id));
        }
        if allowed {
            reg.ai_blocked.remove(&id);
        } else {
            reg.ai_blocked.insert(id);
        }
        Ok(())
    }

    /// Whether AI agents may use the session (unknown sessions: false).
    pub fn ai_access(&self, id: SessionId) -> bool {
        let reg = self.lock();
        reg.sessions.contains_key(&id) && !reg.ai_blocked.contains(&id)
    }

    /// Lists every session, open or not, in id order.
    pub fn list(&self) -> Vec<SessionSummary> {
        let reg = self.lock();
        reg.sessions
            .values()
            .map(|s| SessionSummary {
                id: s.id(),
                alias: s.alias(),
                info: s.info(),
                state: s.state(),
                auto_reconnect: reg.auto.contains(&s.id()),
                ai_access: !reg.ai_blocked.contains(&s.id()),
                released: reg.released.contains(&s.id()),
                read_priority: s.read_priority(),
            })
            .collect()
    }

    /// Looks a session up by id.
    pub fn get(&self, id: SessionId) -> Result<Arc<Session>, ManagerError> {
        self.lock()
            .sessions
            .get(&id)
            .cloned()
            .ok_or(ManagerError::UnknownSession(id))
    }

    /// Looks a session up by alias (exact match).
    pub fn find_by_alias(&self, alias: &str) -> Result<Arc<Session>, ManagerError> {
        self.lock()
            .sessions
            .values()
            .find(|s| s.alias().as_deref() == Some(alias))
            .cloned()
            .ok_or_else(|| ManagerError::UnknownAlias(alias.to_owned()))
    }

    /// Renames a session; `None` clears the alias.
    pub fn set_alias(&self, id: SessionId, alias: Option<String>) -> Result<(), ManagerError> {
        let reg = self.lock();
        let session = reg
            .sessions
            .get(&id)
            .ok_or(ManagerError::UnknownSession(id))?;
        if let Some(name) = &alias {
            check_alias_free(&reg.sessions, name, Some(id))?;
        }
        session.set_alias(alias);
        Ok(())
    }

    /// Closes the port of a session but keeps it listed with its log.
    pub fn close(&self, id: SessionId) -> Result<(), ManagerError> {
        let session = self.get(id)?;
        session.close();
        Ok(())
    }

    /// Closes a session and forgets it, dropping its log.
    pub fn remove(&self, id: SessionId) -> Result<(), ManagerError> {
        let session = {
            let mut reg = self.lock();
            reg.configs.remove(&id);
            reg.auto.remove(&id);
            reg.released.remove(&id);
            reg.ai_blocked.remove(&id);
            reg.sessions
                .remove(&id)
                .ok_or(ManagerError::UnknownSession(id))?
        };
        session.close();
        Ok(())
    }

    /// Closes every session (application shutdown).
    pub fn close_all(&self) {
        let sessions: Vec<_> = self.lock().sessions.values().cloned().collect();
        for s in sessions {
            s.close();
        }
    }

    fn allocate_id(&self) -> SessionId {
        let mut next = self.next_id.lock().unwrap_or_else(PoisonError::into_inner);
        let id = SessionId(*next);
        *next = next.wrapping_add(1).max(1);
        id
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn check_alias_free(
    sessions: &BTreeMap<SessionId, Arc<Session>>,
    alias: &str,
    except: Option<SessionId>,
) -> Result<(), ManagerError> {
    match sessions
        .values()
        .find(|s| Some(s.id()) != except && s.alias().as_deref() == Some(alias))
    {
        Some(s) => Err(ManagerError::AliasInUse {
            alias: alias.to_owned(),
            session: s.id(),
        }),
        None => Ok(()),
    }
}

/// Normalizes a port name for comparison: Windows names are
/// case-insensitive and may carry the `\\.\` prefix.
fn port_key(path: &str) -> String {
    if cfg!(windows) {
        path.strip_prefix(r"\\.\")
            .unwrap_or(path)
            .to_ascii_uppercase()
    } else {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;
    use crate::transport::mock::{self, MockDevice};
    use std::time::Duration;

    /// A manager whose opener creates mock connections and hands the device
    /// ends to the test.
    fn manager() -> (SessionManager, Arc<Mutex<Vec<MockDevice>>>) {
        let devices = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&devices);
        let opener = move |c: &SerialConfig| {
            if c.path == "missing" {
                return Err(TransportError::NotFound(c.path.clone()));
            }
            let (conn, dev) = mock::connection(&c.path, Duration::from_millis(5));
            sink.lock().unwrap().push(dev);
            Ok(conn)
        };
        let m = SessionManager::new(
            Box::new(opener),
            Arc::new(ManualClock::new(0)),
            SessionOptions::default(),
        );
        (m, devices)
    }

    /// A manager whose ports can be unplugged and plugged back in.
    fn pluggable() -> (
        SessionManager,
        Arc<std::sync::atomic::AtomicBool>,
        Arc<Mutex<Vec<MockDevice>>>,
    ) {
        let present = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let devices = Arc::new(Mutex::new(Vec::new()));
        let (p, sink) = (Arc::clone(&present), Arc::clone(&devices));
        let opener = move |c: &SerialConfig| {
            if !p.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(TransportError::NotFound(c.path.clone()));
            }
            let (conn, dev) = mock::connection(&c.path, Duration::from_millis(5));
            sink.lock().unwrap().push(dev);
            Ok(conn)
        };
        let m = SessionManager::new(
            Box::new(opener),
            Arc::new(ManualClock::new(0)),
            SessionOptions::default(),
        );
        (m, present, devices)
    }

    /// The control half of a mock connection that records every DTR/RTS
    /// change asked of it.
    struct Recording {
        inner: Box<dyn crate::transport::TransportControl>,
        lines: Arc<Mutex<Vec<String>>>,
    }

    impl crate::transport::TransportControl for Recording {
        fn write_all(&mut self, data: &[u8]) -> Result<(), TransportError> {
            self.inner.write_all(data)
        }
        fn set_dtr(&mut self, level: bool) -> Result<(), TransportError> {
            self.lines
                .lock()
                .unwrap()
                .push(format!("DTR={}", u8::from(level)));
            self.inner.set_dtr(level)
        }
        fn set_rts(&mut self, level: bool) -> Result<(), TransportError> {
            self.lines
                .lock()
                .unwrap()
                .push(format!("RTS={}", u8::from(level)));
            self.inner.set_rts(level)
        }
        fn line_states(&mut self) -> Result<crate::transport::LineStates, TransportError> {
            self.inner.line_states()
        }
        fn send_break(&mut self, duration: Duration) -> Result<(), TransportError> {
            self.inner.send_break(duration)
        }
        fn set_baud_rate(&mut self, baud_rate: u32) -> Result<(), TransportError> {
            self.inner.set_baud_rate(baud_rate)
        }
    }

    #[test]
    fn a_first_open_leaves_dtr_and_rts_as_the_port_has_them() {
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let devices = Arc::new(Mutex::new(Vec::new()));
        let (seen, sink) = (Arc::clone(&lines), Arc::clone(&devices));
        let opener = move |c: &SerialConfig| {
            let (mut conn, dev) = mock::connection(&c.path, Duration::from_millis(5));
            conn.control = Box::new(Recording {
                inner: conn.control,
                lines: Arc::clone(&seen),
            });
            sink.lock().unwrap().push(dev);
            Ok(conn)
        };
        let m = SessionManager::new(
            Box::new(opener),
            Arc::new(ManualClock::new(0)),
            SessionOptions::default(),
        );
        let config = SerialConfig::new("ttyUSB0", 115_200);
        let markers = |s: &Session| -> Vec<String> {
            s.read(crate::Cursor(0), usize::MAX)
                .unwrap()
                .entries
                .into_iter()
                .filter_map(|e| match e.kind {
                    crate::EntryKind::Marker { label } => Some(label),
                    crate::EntryKind::Data { .. } => None,
                })
                .collect()
        };

        // Opening drives neither line: they stay as the port has them.
        let first = m.open(&config, None).unwrap();
        assert!(lines.lock().unwrap().is_empty());
        assert_eq!(first.output_signals(), crate::OutputSignals::default());
        assert!(markers(&first).is_empty());

        // Levels set in one session do not carry over to the next one.
        first.set_dtr(false).unwrap();
        first.set_rts(true).unwrap();
        m.close(first.id()).unwrap();
        lines.lock().unwrap().clear();
        let second = m.open(&config, None).unwrap();
        assert!(
            lines.lock().unwrap().is_empty(),
            "a new session restores nothing"
        );
        assert_eq!(second.output_signals(), crate::OutputSignals::default());
        assert!(markers(&second).is_empty());

        // Only a reconnect of the same session drives them again.
        second.set_rts(false).unwrap();
        lines.lock().unwrap().clear();
        unplug(&second, &devices, 1);
        m.reconnect(second.id()).unwrap();
        assert_eq!(*lines.lock().unwrap(), ["RTS=0"]);
        assert_eq!(
            markers(&second).last().map(String::as_str),
            Some("RTS=0 restored")
        );
    }

    /// Disconnects the device opened `nth` (0-based) and waits until `s`
    /// notices.
    fn unplug(s: &Session, devices: &Mutex<Vec<MockDevice>>, nth: usize) {
        devices.lock().unwrap()[nth].disconnect();
        while s.state() == SessionState::Open {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn sessions_can_be_withheld_from_ai() {
        let (m, _present, _devices) = pluggable();
        let s = m.open(&cfg("COM3"), None).unwrap();
        assert!(m.ai_access(s.id()));
        assert!(m.list()[0].ai_access);
        m.set_ai_access(s.id(), false).unwrap();
        assert!(!m.ai_access(s.id()));
        assert!(!m.list()[0].ai_access);
        m.set_ai_access(s.id(), true).unwrap();
        assert!(m.ai_access(s.id()));
        m.set_ai_access(s.id(), false).unwrap();
        m.remove(s.id()).unwrap();
        assert!(!m.ai_access(s.id()), "unknown sessions are not accessible");
        assert!(matches!(
            m.set_ai_access(s.id(), true),
            Err(ManagerError::UnknownSession(_))
        ));
    }

    #[test]
    fn released_ports_wait_for_a_manual_reopen() {
        let (m, _present, devices) = pluggable();
        let s = m.open(&cfg("COM3"), None).unwrap();
        m.set_auto_reconnect(s.id(), true).unwrap();
        m.release(s.id()).unwrap();
        assert_eq!(s.state(), SessionState::Disconnected);
        assert!(s.write(b"x").is_err(), "nothing to write to");
        let labels: Vec<String> = s
            .read(crate::Cursor(0), usize::MAX)
            .unwrap()
            .entries
            .into_iter()
            .filter_map(|e| match e.kind {
                crate::EntryKind::Marker { label } => Some(label),
                crate::EntryKind::Data { .. } => None,
            })
            .collect();
        assert_eq!(labels, ["released"]);

        assert!(
            m.reconnect_lost().is_empty(),
            "auto-reconnect leaves it alone"
        );
        assert_eq!(devices.lock().unwrap().len(), 1);
        m.reconnect(s.id()).unwrap();
        assert_eq!(s.state(), SessionState::Open);
        assert_eq!(devices.lock().unwrap().len(), 2, "opened again");
        s.write(b"hi").unwrap();
        assert_eq!(devices.lock().unwrap()[1].take_written(), b"hi");

        // Once reopened, a lost device is reconnected automatically again.
        unplug(&s, &devices, 1);
        assert_eq!(m.reconnect_lost(), [s.id()]);

        // A lost session can be released too; a closed one cannot.
        unplug(&s, &devices, 2);
        m.release(s.id()).unwrap();
        m.close(s.id()).unwrap();
        assert!(m.release(s.id()).is_err());
        assert!(matches!(
            m.release(SessionId(99)),
            Err(ManagerError::UnknownSession(_))
        ));
        m.remove(s.id()).unwrap();
    }

    #[test]
    fn detection_starts_at_the_configured_rate_and_does_not_change_it() {
        let (m, _present, devices) = pluggable();
        let s = m.open(&cfg("COM1"), None).unwrap();
        m.set_baud_rate(s.id(), 57_600).unwrap();
        let mut tried = Vec::new();
        let go = std::sync::atomic::AtomicBool::new(false);
        let timing = crate::baud::Timing {
            limit: Duration::from_millis(60),
            settle: Duration::ZERO,
            dwell: Duration::from_millis(10),
            promising: Duration::from_millis(10),
        };
        let mut detect = |id| {
            m.detect_baud(
                id,
                &timing,
                &go,
                &mut |p| tried.push(p.baud_rate),
                crate::log::Actor::User,
            )
        };
        assert_eq!(detect(s.id()).unwrap().heard, 0);
        assert!(matches!(
            detect(SessionId(99)),
            Err(ManagerError::UnknownSession(_))
        ));
        assert_eq!(tried[0], 57_600);
        // Reconnecting still uses the configured rate.
        unplug(&s, &devices, 0);
        m.reconnect(s.id()).unwrap();
        assert_eq!(m.baud_rate(s.id()).unwrap(), 57_600);
        assert!(m.baud_rate(SessionId(99)).is_err());
    }

    #[test]
    fn baud_rate_changes_apply_now_and_on_reconnect() {
        let bauds = Arc::new(Mutex::new(Vec::new()));
        let devices = Arc::new(Mutex::new(Vec::new()));
        let (b, d) = (Arc::clone(&bauds), Arc::clone(&devices));
        let m = SessionManager::new(
            Box::new(move |c: &SerialConfig| {
                b.lock().unwrap().push(c.baud_rate);
                let (conn, dev) = mock::connection(&c.path, Duration::from_millis(5));
                d.lock().unwrap().push(dev);
                Ok(conn)
            }),
            Arc::new(ManualClock::new(0)),
            SessionOptions::default(),
        );
        let s = m.open(&cfg("COM3"), None).unwrap();
        m.set_baud_rate(s.id(), 921_600).unwrap();
        assert_eq!(devices.lock().unwrap()[0].baud_rate(), 921_600);
        assert!(m.set_baud_rate(s.id(), 0).is_err());
        m.release(s.id()).unwrap();
        assert!(m.set_baud_rate(s.id(), 9600).is_err(), "not open");
        m.reconnect(s.id()).unwrap();
        assert_eq!(*bauds.lock().unwrap(), [115_200, 921_600]);
    }

    #[test]
    fn reopen_continues_with_new_settings() {
        let present = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let bauds = Arc::new(Mutex::new(Vec::new()));
        let devices = Arc::new(Mutex::new(Vec::new()));
        let (is_present, opened_bauds, opened) = (
            Arc::clone(&present),
            Arc::clone(&bauds),
            Arc::clone(&devices),
        );
        let m = SessionManager::new(
            Box::new(move |c: &SerialConfig| {
                if !is_present.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(TransportError::NotFound(c.path.clone()));
                }
                opened_bauds.lock().unwrap().push(c.baud_rate);
                let (conn, dev) = mock::connection(&c.path, Duration::from_millis(5));
                opened.lock().unwrap().push(dev);
                Ok(conn)
            }),
            Arc::new(ManualClock::new(0)),
            SessionOptions::default(),
        );
        let s = m.open(&cfg("COM3"), None).unwrap();
        assert!(!m.is_released(s.id()));
        m.release(s.id()).unwrap();
        assert!(m.list()[0].released);
        assert!(m.is_released(s.id()));
        assert!(!m.is_released(SessionId(99)));

        // Another port is refused and changes nothing.
        let err = m.reopen(s.id(), &cfg("COM4")).unwrap_err();
        assert!(err.to_string().contains("not COM4"), "{err}");
        assert!(matches!(
            m.reopen(SessionId(99), &cfg("COM3")),
            Err(ManagerError::UnknownSession(_))
        ));

        // A failed reopen keeps the old settings.
        present.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(m.reopen(s.id(), &SerialConfig::new("COM3", 9600)).is_err());
        assert!(m.list()[0].released, "still waiting");
        present.store(true, std::sync::atomic::Ordering::SeqCst);

        m.reopen(s.id(), &SerialConfig::new("COM3", 921_600))
            .unwrap();
        assert_eq!(s.state(), SessionState::Open);
        assert!(!m.list()[0].released);
        // Later reconnects use the new settings too.
        unplug(&s, &devices, 1);
        m.reconnect(s.id()).unwrap();
        assert_eq!(*bauds.lock().unwrap(), [115_200, 921_600, 921_600]);
    }

    #[test]
    fn reconnect_continues_the_session_when_the_device_is_back() {
        let (m, present, devices) = pluggable();
        let s = m.open(&cfg("COM3"), Some("board".into())).unwrap();
        m.reconnect(s.id()).unwrap(); // Open: nothing to do.
        unplug(&s, &devices, 0);
        present.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(matches!(
            m.reconnect(s.id()),
            Err(ManagerError::Session(SessionError::Transport(
                TransportError::NotFound(_)
            )))
        ));
        assert_eq!(s.state(), SessionState::Disconnected);
        present.store(true, std::sync::atomic::Ordering::SeqCst);
        m.reconnect(s.id()).unwrap();
        assert_eq!(s.state(), SessionState::Open);
        assert_eq!(m.find_by_alias("board").unwrap().id(), s.id());
        assert_eq!(
            devices.lock().unwrap().len(),
            2,
            "opened with the same settings"
        );
        assert!(matches!(
            m.reconnect(SessionId(99)),
            Err(ManagerError::UnknownSession(_))
        ));
    }

    #[test]
    fn reconnect_follows_a_device_that_came_back_under_another_name() {
        let (m, _present, devices) = pluggable();
        let s = m.open(&cfg("/dev/ttyACM0"), Some("board".into())).unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&asked);
        m.set_port_finder(Arc::new(move |path: &str, alias: Option<&str>| {
            log.lock().unwrap().push(format!("{path} {alias:?}"));
            (alias == Some("board")).then(|| "/dev/ttyACM1".to_owned())
        }));
        unplug(&s, &devices, 0);
        m.reconnect(s.id()).unwrap();
        assert_eq!(s.state(), SessionState::Open);
        assert_eq!(s.info().name, "/dev/ttyACM1");
        assert_eq!(m.list()[0].info.name, "/dev/ttyACM1");
        assert_eq!(
            asked.lock().unwrap().as_slice(),
            ["/dev/ttyACM0 Some(\"board\")"]
        );
        // Later reconnects start from the new port; the same name is no move.
        unplug(&s, &devices, 1);
        m.reconnect(s.id()).unwrap();
        assert_eq!(asked.lock().unwrap()[1], "/dev/ttyACM1 Some(\"board\")");
        assert_eq!(s.info().name, "/dev/ttyACM1");
        // A port another open session holds is not taken over.
        let other = m.open(&cfg("/dev/ttyACM2"), None).unwrap();
        m.set_port_finder(Arc::new(|_: &str, _: Option<&str>| {
            Some("/dev/ttyACM2".to_owned())
        }));
        unplug(&s, &devices, 2);
        assert!(matches!(
            m.reconnect(s.id()),
            Err(ManagerError::PortInUse { .. })
        ));
        assert_eq!(s.info().name, "/dev/ttyACM1");
        drop(other);
    }

    #[test]
    fn reconnect_respects_ports_taken_meanwhile_and_closed_sessions() {
        let (m, _present, devices) = pluggable();
        let s = m.open(&cfg("COM3"), None).unwrap();
        unplug(&s, &devices, 0);
        let other = m.open(&cfg("COM3"), None).unwrap();
        assert!(matches!(
            m.reconnect(s.id()),
            Err(ManagerError::PortInUse { session, .. }) if session == other.id()
        ));
        m.close(other.id()).unwrap();
        m.reconnect(s.id()).unwrap();
        m.close(s.id()).unwrap();
        assert!(matches!(
            m.reconnect(s.id()),
            Err(ManagerError::Session(SessionError::NotOpen(
                SessionState::Closed
            )))
        ));
    }

    #[test]
    fn lost_sessions_reconnect_automatically_when_enabled() {
        let (m, present, devices) = pluggable();
        let a = m.open(&cfg("COM3"), None).unwrap();
        let b = m.open(&cfg("COM4"), None).unwrap();
        m.set_auto_reconnect(a.id(), true).unwrap();
        assert!(m.list()[0].auto_reconnect);
        assert!(!m.list()[1].auto_reconnect);
        assert!(m.reconnect_lost().is_empty(), "nothing is lost");
        unplug(&a, &devices, 0);
        unplug(&b, &devices, 1);
        present.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(m.reconnect_lost().is_empty(), "the device is not back yet");
        present.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(m.reconnect_lost(), [a.id()]);
        assert_eq!(a.state(), SessionState::Open);
        assert_eq!(
            b.state(),
            SessionState::Disconnected,
            "auto reconnect is off for b"
        );

        m.set_auto_reconnect(a.id(), false).unwrap();
        assert!(!m.list()[0].auto_reconnect);
        assert!(matches!(
            m.set_auto_reconnect(SessionId(99), true),
            Err(ManagerError::UnknownSession(_))
        ));
        m.set_auto_reconnect(b.id(), true).unwrap();
        m.remove(b.id()).unwrap();
        assert!(
            m.reconnect_lost().is_empty(),
            "removed sessions are forgotten"
        );
    }

    fn cfg(path: &str) -> SerialConfig {
        SerialConfig::new(path, 115_200)
    }

    #[test]
    fn open_assigns_increasing_ids_and_lists_sessions() {
        let (m, _d) = manager();
        let a = m.open(&cfg("COM3"), Some("main board".into())).unwrap();
        let b = m.open(&cfg("COM5"), None).unwrap();
        assert_eq!((a.id(), b.id()), (SessionId(1), SessionId(2)));
        let list = m.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].alias.as_deref(), Some("main board"));
        assert_eq!(list[0].info.name, "COM3");
        assert_eq!(list[1].state, SessionState::Open);
        assert!(format!("{m:?}").contains("COM5"));
    }

    #[test]
    fn the_same_port_cannot_be_opened_twice() {
        let (m, _d) = manager();
        let a = m.open(&cfg("COM3"), None).unwrap();
        let err = m.open(&cfg("COM3"), None).unwrap_err();
        assert!(
            matches!(err, ManagerError::PortInUse { ref port, session } if port == "COM3" && session == a.id())
        );
        // Once closed, the port can be opened again in a new session.
        m.close(a.id()).unwrap();
        let b = m.open(&cfg("COM3"), None).unwrap();
        assert_ne!(a.id(), b.id());
    }

    #[test]
    fn port_names_are_compared_like_the_os_does() {
        let (m, _d) = manager();
        m.open(&cfg("COM3"), None).unwrap();
        let again = m.open(&cfg("com3"), None);
        if cfg!(windows) {
            assert!(matches!(again, Err(ManagerError::PortInUse { .. })));
        } else {
            assert!(again.is_ok(), "names are case-sensitive on Unix");
        }
    }

    #[test]
    fn a_disconnected_session_frees_its_port() {
        let (m, devices) = manager();
        let a = m.open(&cfg("COM3"), None).unwrap();
        devices.lock().unwrap()[0].disconnect();
        while a.state() == SessionState::Open {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(m.open(&cfg("COM3"), None).is_ok());
    }

    #[test]
    fn open_errors_are_passed_through() {
        let (m, _d) = manager();
        let err = m.open(&cfg("missing"), None).unwrap_err();
        assert!(matches!(
            err,
            ManagerError::Session(SessionError::Transport(TransportError::NotFound(_)))
        ));
        assert!(m.list().is_empty());
    }

    #[test]
    fn aliases_are_unique_and_searchable() {
        let (m, _d) = manager();
        let a = m.open(&cfg("COM3"), Some("modem".into())).unwrap();
        let b = m.open(&cfg("COM5"), None).unwrap();
        assert!(matches!(
            m.open(&cfg("COM7"), Some("modem".into())),
            Err(ManagerError::AliasInUse { session, .. }) if session == a.id()
        ));
        assert!(matches!(
            m.set_alias(b.id(), Some("modem".into())),
            Err(ManagerError::AliasInUse { .. })
        ));
        // Renaming a session to its own alias is fine.
        m.set_alias(a.id(), Some("modem".into())).unwrap();
        assert_eq!(m.find_by_alias("modem").unwrap().id(), a.id());
        m.set_alias(a.id(), None).unwrap();
        assert!(matches!(
            m.find_by_alias("modem"),
            Err(ManagerError::UnknownAlias(_))
        ));
    }

    #[test]
    fn unknown_ids_are_reported() {
        let (m, _d) = manager();
        let id = SessionId(42);
        assert!(matches!(m.get(id), Err(ManagerError::UnknownSession(_))));
        assert!(matches!(m.close(id), Err(ManagerError::UnknownSession(_))));
        assert!(matches!(m.remove(id), Err(ManagerError::UnknownSession(_))));
        assert!(matches!(
            m.set_alias(id, None),
            Err(ManagerError::UnknownSession(_))
        ));
    }

    #[test]
    fn close_keeps_the_session_listed_and_remove_forgets_it() {
        let (m, _d) = manager();
        let a = m.open(&cfg("COM3"), None).unwrap();
        m.close(a.id()).unwrap();
        assert_eq!(m.list()[0].state, SessionState::Closed);
        m.remove(a.id()).unwrap();
        assert!(m.list().is_empty());
    }

    #[test]
    fn close_all_closes_every_session() {
        let (m, _d) = manager();
        m.open(&cfg("COM3"), None).unwrap();
        m.open(&cfg("COM5"), None).unwrap();
        m.close_all();
        assert!(m.list().iter().all(|s| s.state == SessionState::Closed));
    }

    #[test]
    fn concurrent_opens_of_one_port_yield_exactly_one_session() {
        let (m, _d) = manager();
        let m = Arc::new(m);
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let m = Arc::clone(&m);
                std::thread::spawn(move || m.open(&cfg("COM3"), None).is_ok())
            })
            .collect();
        let opened = handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|ok| *ok)
            .count();
        assert_eq!(opened, 1);
    }

    #[test]
    fn listing_does_not_wait_for_a_slow_open() {
        use std::sync::mpsc;
        // The opener reports that it was entered, then blocks until released.
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let entered_tx = Mutex::new(entered_tx);
        let release_rx = Mutex::new(release_rx);
        let opener = move |c: &SerialConfig| {
            entered_tx.lock().unwrap().send(()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            Ok(mock::connection(&c.path, Duration::from_millis(5)).0)
        };
        let m = Arc::new(SessionManager::new(
            Box::new(opener),
            Arc::new(ManualClock::new(0)),
            SessionOptions::default(),
        ));
        let opening = {
            let m = Arc::clone(&m);
            std::thread::spawn(move || m.open(&cfg("COM9"), Some("bt".into())).map(|s| s.id()))
        };
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        // The first open is now blocked inside the opener with its
        // reservations held. None of these calls may block.
        assert!(m.list().is_empty());
        assert!(matches!(
            m.open(&cfg("COM9"), None),
            Err(ManagerError::PortOpening(ref p)) if p == "COM9"
        ));
        assert!(matches!(
            m.open(&cfg("COM1"), Some("bt".into())),
            Err(ManagerError::AliasReserved(ref a)) if a == "bt"
        ));

        release_tx.send(()).unwrap();
        let id = opening.join().unwrap().unwrap();
        assert_eq!(m.get(id).unwrap().alias().as_deref(), Some("bt"));
    }

    #[test]
    fn a_failed_open_releases_its_reservations() {
        let (m, _d) = manager();
        for _ in 0..2 {
            // A leaked reservation would turn the second attempt into
            // PortOpening / AliasReserved.
            assert!(matches!(
                m.open(&cfg("missing"), Some("x".into())),
                Err(ManagerError::Session(_))
            ));
        }
        assert!(m.open(&cfg("COM3"), Some("x".into())).is_ok());
    }

    #[test]
    fn real_serial_manager_reports_missing_ports() {
        let m = SessionManager::with_serial_ports();
        let path = if cfg!(windows) {
            "COM250"
        } else {
            "/dev/serialbot-does-not-exist"
        };
        assert!(matches!(
            m.open(&cfg(path), None),
            Err(ManagerError::Session(SessionError::Transport(
                TransportError::NotFound(_)
            )))
        ));
    }

    #[test]
    fn transport_errors_convert_into_manager_errors() {
        let e: ManagerError = TransportError::Disconnected.into();
        assert!(e.to_string().contains("disconnected"));
    }
}
