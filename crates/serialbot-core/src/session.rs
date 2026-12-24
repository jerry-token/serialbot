// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! A session owns one open connection.
//!
//! A dedicated reader thread reads every chunk as soon as it arrives and
//! hands it, timestamped, to a second thread that writes it into the
//! session's [`LogBuffer`]: the reader never waits for the log's lock, and
//! on serial ports it runs at a raised priority ([`crate::priority`]).
//! Writes go straight to the transport and are logged as well. The UI, scripts and MCP tools are all readers of the same log, so
//! they see exactly the same bytes and timestamps.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bytes::Bytes;
use regex::bytes::Regex;

use crate::baud::{self, Progress, Report, Timing};
use crate::clock::Clock;
use crate::log::{Actor, Cursor, Direction, EntryKind, LogBuffer, LogError, ReadResult};
use crate::priority::{ReadPriority, raise_current_thread};
use crate::transport::{
    Connection, LineStates, TransportControl, TransportError, TransportInfo, TransportKind,
    TransportReader,
};

/// Identifier of a session, unique within one [`crate::SessionManager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u32);

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "s{}", self.0)
    }
}

/// Lifecycle state of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    /// The connection is open and being read.
    Open,
    /// The device went away; the log is kept.
    Disconnected,
    /// Reading failed with an error other than a disconnect.
    Failed(String),
    /// The session was closed on request.
    Closed,
}

/// Errors returned by session operations.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// The transport failed.
    #[error(transparent)]
    Transport(#[from] TransportError),
    /// A read used an invalid cursor.
    #[error(transparent)]
    Log(#[from] LogError),
    /// The session is no longer open.
    #[error("session is {0:?}")]
    NotOpen(SessionState),
    /// The baud rate is being detected ([`Session::detect_baud`]): nothing
    /// can be sent, and the rate not changed, until that ends.
    #[error("the baud rate is being detected; cancel that or wait for it to end")]
    Detecting,
}

impl SessionError {
    /// Whether this error means the device is gone (unplugged, peer closed)
    /// or the session was closed, rather than a refused request on a port
    /// that is still there (a DTR change on a port without modem lines, a
    /// setting the driver rejected). Front ends use it to choose between
    /// "the device went away" and "the port refused this".
    ///
    /// Every variant is named, so a new one cannot be added without
    /// deciding which it is.
    #[must_use]
    pub fn is_device_gone(&self) -> bool {
        match self {
            Self::NotOpen(_) | Self::Transport(TransportError::Disconnected) => true,
            Self::Log(_)
            | Self::Detecting
            | Self::Transport(
                TransportError::NotFound(_)
                | TransportError::Busy(_)
                | TransportError::PermissionDenied(_)
                | TransportError::Unsupported(_)
                | TransportError::DriverRejected { .. }
                | TransportError::InvalidConfig(_)
                | TransportError::Io(_),
            ) => false,
        }
    }
}

/// Tunable session settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionOptions {
    /// Byte budget of the session log.
    pub log_capacity: usize,
    /// Size of the reader thread's buffer, i.e. the largest single chunk.
    pub read_chunk: usize,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            log_capacity: 64 * 1024 * 1024,
            read_chunk: 64 * 1024,
        }
    }
}

/// A successful [`Session::wait_for`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitMatch {
    /// The bytes the pattern matched.
    pub matched: Vec<u8>,
    /// Sequence number of the entry where the match ends.
    pub seq: u64,
    /// Cursor just past that entry; pass it to the next wait or read.
    pub next: Cursor,
}

struct Inner {
    log: LogBuffer,
    state: SessionState,
    /// Set while the baud rate is being detected.
    probe: Option<Probe>,
    /// Number of the newest probe.
    probes: u64,
}

/// Takes received bytes instead of the log while the baud rate is being
/// detected: at the wrong rates they are noise.
struct Probe {
    /// Tells this probe from one started after the connection was lost.
    number: u64,
    bytes: Vec<u8>,
}

struct Shared {
    inner: Mutex<Inner>,
    changed: Condvar,
    stop: AtomicBool,
    clock: Arc<dyn Clock>,
    /// The reader thread's [`ReadPriority`], as `to_u8` gives it.
    priority: AtomicU8,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Back to `Open` after a reconnect, unless the session was closed.
    /// Returns whether it reopened.
    fn reopen(&self) -> bool {
        let mut inner = self.lock();
        let reopened = matches!(
            inner.state,
            SessionState::Disconnected | SessionState::Failed(_)
        );
        if reopened {
            inner.state = SessionState::Open;
        }
        drop(inner);
        self.changed.notify_all();
        reopened
    }

    /// Marks the session closed whatever its state (a lost or failed
    /// session too), and wakes waiters.
    fn set_closed(&self) {
        let mut inner = self.lock();
        inner.state = SessionState::Closed;
        inner.probe = None;
        drop(inner);
        self.changed.notify_all();
    }

    /// Sets a terminal state unless one is already set, and wakes waiters.
    fn finish(&self, state: SessionState) {
        let mut inner = self.lock();
        if inner.state == SessionState::Open {
            inner.state = state;
        }
        // A probe ends with its connection, so it never touches the next.
        inner.probe = None;
        drop(inner);
        self.changed.notify_all();
    }
}

/// Levels last driven on the output lines; `None` until first set in this
/// session (the level the OS chose at open is not known).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OutputSignals {
    /// Data Terminal Ready.
    pub dtr: Option<bool>,
    /// Request To Send.
    pub rts: Option<bool>,
}

/// One open connection with its log and reader thread.
pub struct Session {
    id: SessionId,
    alias: Mutex<Option<String>>,
    outputs: Mutex<OutputSignals>,
    info: Mutex<TransportInfo>,
    shared: Arc<Shared>,
    control: Mutex<Box<dyn TransportControl>>,
    reader: Mutex<Option<JoinHandle<()>>>,
    read_chunk: usize,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("id", &self.id)
            .field("info", &self.info())
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Starts a session over `connection` and spawns its reader thread.
    pub fn start(
        id: SessionId,
        connection: Connection,
        clock: Arc<dyn Clock>,
        options: SessionOptions,
    ) -> Result<Self, SessionError> {
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                log: LogBuffer::new(options.log_capacity)?,
                state: SessionState::Open,
                probe: None,
                probes: 0,
            }),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
            clock,
            priority: AtomicU8::new(ReadPriority::Normal.to_u8()),
        });
        let thread_shared = Arc::clone(&shared);
        let reader = connection.reader;
        let chunk = options.read_chunk.max(1);
        let raise = connection.info.kind == TransportKind::Serial;
        let handle = std::thread::Builder::new()
            .name(format!("serialbot-rx-{id}"))
            .spawn(move || read_loop(&thread_shared, reader, chunk, raise, id))
            .map_err(TransportError::Io)?;
        Ok(Self {
            id,
            alias: Mutex::new(None),
            outputs: Mutex::new(OutputSignals::default()),
            info: Mutex::new(connection.info),
            shared,
            control: Mutex::new(connection.control),
            reader: Mutex::new(Some(handle)),
            read_chunk: chunk,
        })
    }

    /// Session identifier.
    pub fn id(&self) -> SessionId {
        self.id
    }

    /// How the reader thread is scheduled: raised for serial ports, as far
    /// as the system allows ([`crate::priority`]); `Normal` for network and
    /// other connections, and until the reader has started.
    pub fn read_priority(&self) -> ReadPriority {
        ReadPriority::from_u8(self.shared.priority.load(Ordering::SeqCst))
    }

    /// Description of the underlying connection (since the last
    /// [`Session::reattach`], which may have found the device under
    /// another port name).
    pub fn info(&self) -> TransportInfo {
        lock(&self.info).clone()
    }

    /// User-chosen name such as "main board", if any.
    pub fn alias(&self) -> Option<String> {
        lock(&self.alias).clone()
    }

    /// Sets or clears the user-chosen name.
    pub fn set_alias(&self, alias: Option<String>) {
        *lock(&self.alias) = alias;
    }

    /// Current lifecycle state.
    pub fn state(&self) -> SessionState {
        self.shared.lock().state.clone()
    }

    /// Cursor just past the newest log entry.
    pub fn end(&self) -> Cursor {
        self.shared.lock().log.end()
    }

    /// Reads log entries from `cursor`; see [`LogBuffer::read`].
    pub fn read(&self, cursor: Cursor, max_payload: usize) -> Result<ReadResult, SessionError> {
        Ok(self.shared.lock().log.read(cursor, max_payload)?)
    }

    /// Inserts a marker (for example "reset") and returns its sequence
    /// number. Works in any state so markers can annotate a dead session.
    pub fn mark(&self, label: &str) -> u64 {
        self.mark_as(label, Actor::User)
    }

    /// Like [`Session::mark`], recording who set the marker.
    pub fn mark_as(&self, label: &str, actor: Actor) -> u64 {
        let now = self.shared.clock.now_us();
        let seq = self.shared.lock().log.push_as(
            now,
            EntryKind::Marker {
                label: label.to_owned(),
            },
            actor,
        );
        self.shared.changed.notify_all();
        seq
    }

    /// Sends `data` and logs it; returns the sequence number of the entry.
    ///
    /// The TX entry is logged *before* the bytes are written, stamped with
    /// the time sending started, so a reply that arrives while the write is
    /// still in progress always follows its command in the log. If the
    /// write then fails, a `TX failed: …` marker is logged after the entry
    /// and the error is returned.
    pub fn write(&self, data: &[u8]) -> Result<u64, SessionError> {
        self.write_as(data, Actor::User)
    }

    /// Like [`Session::write`], recording who sent the data.
    pub fn write_as(&self, data: &[u8], actor: Actor) -> Result<u64, SessionError> {
        self.ensure_open()?;
        // Holding the control lock keeps concurrent writers' entries in the
        // order their bytes go out.
        let mut control = lock(&self.control);
        // Under the lock, so no byte goes out at a rate being tried.
        self.ensure_not_detecting()?;
        let now = self.shared.clock.now_us();
        let seq = self.shared.lock().log.push_as(
            now,
            EntryKind::Data {
                direction: Direction::Tx,
                bytes: Bytes::copy_from_slice(data),
            },
            actor,
        );
        self.shared.changed.notify_all();
        if let Err(e) = control.write_all(data) {
            drop(control);
            self.mark_as(&format!("TX failed: {e}"), actor);
            return Err(e.into());
        }
        Ok(seq)
    }

    /// Drives DTR. On success the level is remembered and a `DTR=0`/`DTR=1`
    /// marker is logged, so resets are visible in the timeline.
    pub fn set_dtr(&self, level: bool) -> Result<(), SessionError> {
        self.set_dtr_as(level, Actor::User)
    }

    /// Like [`Session::set_dtr`], recording who changed the line.
    pub fn set_dtr_as(&self, level: bool, actor: Actor) -> Result<(), SessionError> {
        self.with_control(|c| c.set_dtr(level))?;
        lock(&self.outputs).dtr = Some(level);
        self.mark_as(&format!("DTR={}", u8::from(level)), actor);
        Ok(())
    }

    /// Drives RTS; remembered and logged like [`Session::set_dtr`].
    ///
    /// Refused with [`TransportError::Unsupported`] while hardware flow
    /// control owns RTS (see [`Capabilities::manual_rts`]); the driver is not
    /// asked.
    ///
    /// [`Capabilities::manual_rts`]: crate::transport::Capabilities::manual_rts
    pub fn set_rts(&self, level: bool) -> Result<(), SessionError> {
        self.set_rts_as(level, Actor::User)
    }

    /// Like [`Session::set_rts`], recording who changed the line.
    pub fn set_rts_as(&self, level: bool, actor: Actor) -> Result<(), SessionError> {
        if !self.info().capabilities.manual_rts {
            return Err(SessionError::Transport(TransportError::Unsupported(
                "setting RTS while RTS/CTS hardware flow control is on",
            )));
        }
        self.with_control(|c| c.set_rts(level))?;
        lock(&self.outputs).rts = Some(level);
        self.mark_as(&format!("RTS={}", u8::from(level)), actor);
        Ok(())
    }

    /// Levels last set with [`Session::set_dtr`] / [`Session::set_rts`].
    pub fn output_signals(&self) -> OutputSignals {
        *lock(&self.outputs)
    }

    /// Reads CTS/DSR/RI/CD.
    pub fn line_states(&self) -> Result<LineStates, SessionError> {
        self.with_control(|c| c.line_states())
    }

    /// Holds a BREAK for `duration` and logs a `BREAK <ms> ms` marker once
    /// it is over (nothing is logged if it fails).
    pub fn send_break(&self, duration: Duration) -> Result<(), SessionError> {
        self.send_break_as(duration, Actor::User)
    }

    /// Like [`Session::send_break`], recording who sent the BREAK.
    pub fn send_break_as(&self, duration: Duration, actor: Actor) -> Result<(), SessionError> {
        self.with_control(|c| c.send_break(duration))?;
        self.mark_as(&format!("BREAK {} ms", duration.as_millis()), actor);
        Ok(())
    }

    /// Changes the baud rate without closing the port.
    ///
    /// Refused with [`SessionError::Detecting`] while the rate is being
    /// detected.
    pub fn set_baud_rate(&self, baud_rate: u32) -> Result<(), SessionError> {
        self.ensure_open()?;
        let mut control = lock(&self.control);
        self.ensure_not_detecting()?;
        Ok(control.set_baud_rate(baud_rate)?)
    }

    /// Finds the device's baud rate by listening at `current` and the common
    /// rates (see [`baud::detect`]); the port is back at `current` when this
    /// returns, whatever the outcome. Only the caller changes the rate.
    ///
    /// Nothing is sent, and [`Session::write`] is refused meanwhile; DTR, RTS
    /// and BREAK still work, so a board can be reset to make it talk. What is
    /// received during the search does not go into the log; a marker says
    /// how it ended.
    ///
    /// Blocks for up to `timing.limit`; setting `cancel` ends it within a
    /// fraction of a second. Fails when the session is not open or is lost
    /// or closed meanwhile, when a search is already running, and with
    /// [`TransportError::Unsupported`] on connections without a baud rate.
    pub fn detect_baud(
        &self,
        current: u32,
        timing: &Timing,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
        actor: Actor,
    ) -> Result<Report, SessionError> {
        if !self.info().capabilities.live_baud_rate {
            return Err(TransportError::Unsupported("a baud rate").into());
        }
        let mut listener = Listener::start(self, current, timing.settle)?;
        let report = baud::detect(&mut listener, current, timing, cancel, progress)?;
        // Restores the rate and hands received data back to the log.
        drop(listener);
        self.ensure_open()?;
        self.mark_as(&detection_label(&report), actor);
        Ok(report)
    }

    /// Waits until received bytes after `from` match `pattern`.
    ///
    /// Only received (RX) data is searched; the bytes of consecutive chunks
    /// are concatenated, so a match may span chunks, within the last
    /// `match_window` bytes. Returns `Ok(None)` on
    /// timeout. If the session stops being open while waiting, data already
    /// received is still searched and then [`SessionError::NotOpen`] is
    /// returned.
    pub fn wait_for(
        &self,
        pattern: &Regex,
        from: Cursor,
        timeout: Duration,
        match_window: usize,
    ) -> Result<Option<WaitMatch>, SessionError> {
        let deadline = Instant::now() + timeout;
        let mut window = MatchWindow::new(match_window.max(1));
        let mut cursor = from;
        let mut inner = self.shared.lock();
        loop {
            let batch = inner.log.read(cursor, usize::MAX)?;
            cursor = batch.next;
            for entry in &batch.entries {
                if let EntryKind::Data {
                    direction: Direction::Rx,
                    bytes,
                } = &entry.kind
                {
                    window.push(entry.seq, bytes);
                }
            }
            if let Some(found) = window.find(pattern) {
                return Ok(Some(found));
            }
            if inner.state != SessionState::Open {
                return Err(SessionError::NotOpen(inner.state.clone()));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            inner = self
                .shared
                .changed
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Sends `data`, then waits for `pattern` in what is received from the
    /// moment of sending (including replies that arrive before the write
    /// call returns).
    pub fn send_and_expect(
        &self,
        data: &[u8],
        pattern: &Regex,
        timeout: Duration,
        match_window: usize,
    ) -> Result<Option<WaitMatch>, SessionError> {
        self.send_and_expect_as(data, pattern, timeout, match_window, Actor::User)
    }

    /// Like [`Session::send_and_expect`], recording who sent the data.
    pub fn send_and_expect_as(
        &self,
        data: &[u8],
        pattern: &Regex,
        timeout: Duration,
        match_window: usize,
        actor: Actor,
    ) -> Result<Option<WaitMatch>, SessionError> {
        // Take the cursor *before* writing: a fast device can answer before
        // the TX entry is logged, giving the reply a smaller sequence number
        // than the command. Only RX data is matched, so starting here never
        // matches the command itself.
        let from = self.end();
        self.write_as(data, actor)?;
        self.wait_for(pattern, from, timeout, match_window)
    }

    /// Continues a disconnected or failed session over a new connection to
    /// the same device (after an unplug, a reset that re-enumerates USB, or
    /// a driver error), keeping the session id, alias and log, so cursors
    /// held by the UI and agents stay valid.
    ///
    /// A `reconnected` marker is logged. DTR and RTS are driven again to
    /// the levels last set, so a board held in reset or boot mode by them
    /// stays there (see `restore_outputs`); lines never set keep the port's
    /// default.
    /// Fails with [`SessionError::NotOpen`] unless the session is
    /// disconnected or failed; a closed session stays closed.
    pub fn reattach(&self, connection: Connection) -> Result<(), SessionError> {
        let mut reader = lock(&self.reader);
        match self.state() {
            SessionState::Disconnected | SessionState::Failed(_) => {}
            other => return Err(SessionError::NotOpen(other)),
        }
        if let Some(old) = reader.take() {
            // The old reader already returned (that is what ended the
            // session); a panicked one has nothing left to clean up.
            let _ = old.join();
        }
        let kept = std::mem::take(&mut *lock(&self.outputs));
        let manual_rts = connection.info.capabilities.manual_rts;
        let raise = connection.info.kind == TransportKind::Serial;
        *lock(&self.info) = connection.info;
        *lock(&self.control) = connection.control;
        // Reopen before the new reader runs: a reader that fails at once
        // must find the session open, or its end would be lost.
        if !self.shared.reopen() {
            // Closed meanwhile; the connection is dropped unused.
            return Err(SessionError::NotOpen(self.state()));
        }
        self.mark("reconnected");
        self.restore_outputs(kept, manual_rts);
        let thread_shared = Arc::clone(&self.shared);
        let chunk = self.read_chunk;
        let source = connection.reader;
        let id = self.id;
        match std::thread::Builder::new()
            .name(format!("serialbot-rx-{id}"))
            .spawn(move || read_loop(&thread_shared, source, chunk, raise, id))
        {
            Ok(handle) => {
                *reader = Some(handle);
                Ok(())
            }
            Err(e) => {
                let e = TransportError::Io(e);
                self.shared.finish(SessionState::Failed(e.to_string()));
                Err(e.into())
            }
        }
    }

    /// Drives DTR and RTS again to the levels the user last set (`kept`) on
    /// a new connection, so a board held in reset or boot mode by them stays
    /// there across a reconnect. Lines never set are left to the port's
    /// default; RTS is left to hardware flow control when it owns RTS
    /// (`manual_rts` false); a line the port cannot drive is skipped. What
    /// was driven is remembered and logged as one `… restored` marker.
    fn restore_outputs(&self, kept: OutputSignals, manual_rts: bool) {
        let mut now = OutputSignals::default();
        let mut restored = Vec::new();
        let mut control = lock(&self.control);
        if let Some(level) = kept.dtr
            && control.set_dtr(level).is_ok()
        {
            now.dtr = Some(level);
            restored.push(format!("DTR={}", u8::from(level)));
        }
        if let Some(level) = kept.rts
            && manual_rts
            && control.set_rts(level).is_ok()
        {
            now.rts = Some(level);
            restored.push(format!("RTS={}", u8::from(level)));
        }
        drop(control);
        *lock(&self.outputs) = now;
        if !restored.is_empty() {
            self.mark(&format!("{} restored", restored.join(" ")));
        }
    }

    /// Gives the port back to the operating system so another program (a
    /// flashing tool, say) can use it, keeping the session, its id, alias
    /// and log. The session becomes [`SessionState::Disconnected`], a
    /// `released` marker is logged, and [`Session::reattach`] continues it
    /// later.
    ///
    /// Works on open, disconnected and failed sessions (a lost device may
    /// still hold a handle); fails with [`SessionError::NotOpen`] on a
    /// closed one.
    pub fn release(&self) -> Result<(), SessionError> {
        let mut reader = lock(&self.reader);
        if self.state() == SessionState::Closed {
            return Err(SessionError::NotOpen(SessionState::Closed));
        }
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = reader.take() {
            // Returns within one read timeout; the reader half closes with it.
            let _ = handle.join();
        }
        self.shared.stop.store(false, Ordering::SeqCst);
        *lock(&self.control) = Box::new(Released);
        *lock(&self.outputs) = OutputSignals::default();
        self.shared.finish(SessionState::Disconnected);
        self.mark("released");
        Ok(())
    }

    /// Stops the reader thread and closes the port. Idempotent; the log
    /// stays readable afterwards.
    pub fn close(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = lock(&self.reader).take() {
            // The reader returns within one read timeout. A panicked reader
            // has nothing left to clean up.
            let _ = handle.join();
        }
        // Also a lost session: closed means nothing reconnects it.
        self.shared.set_closed();
    }

    fn ensure_open(&self) -> Result<(), SessionError> {
        match self.state() {
            SessionState::Open => Ok(()),
            other => Err(SessionError::NotOpen(other)),
        }
    }

    fn ensure_not_detecting(&self) -> Result<(), SessionError> {
        if self.shared.lock().probe.is_some() {
            return Err(SessionError::Detecting);
        }
        Ok(())
    }

    fn with_control<T>(
        &self,
        f: impl FnOnce(&mut dyn TransportControl) -> Result<T, TransportError>,
    ) -> Result<T, SessionError> {
        self.ensure_open()?;
        Ok(f(lock(&self.control).as_mut())?)
    }
}

/// The marker logged when a search ends.
fn detection_label(report: &Report) -> String {
    let outcome = if report.cancelled {
        "cancelled".to_owned()
    } else if let Some(best) = report.guesses.first() {
        let doubt = if best.sure { "" } else { "?" };
        format!("{}{doubt}", best.baud_rate)
    } else if report.heard == 0 {
        "nothing received".to_owned()
    } else {
        "no rate fits".to_owned()
    };
    format!("baud rate detection: {outcome}")
}

/// A session listened to at changing rates. While it exists, received bytes
/// come here instead of the log; dropping it restores the rate.
struct Listener<'a> {
    session: &'a Session,
    number: u64,
    original: u32,
    settle: Duration,
}

impl<'a> Listener<'a> {
    fn start(session: &'a Session, original: u32, settle: Duration) -> Result<Self, SessionError> {
        session.ensure_open()?;
        // A write that is under way finishes at the original rate.
        let _control = lock(&session.control);
        let mut inner = session.shared.lock();
        if inner.probe.is_some() {
            return Err(SessionError::Detecting);
        }
        inner.probes += 1;
        let number = inner.probes;
        inner.probe = Some(Probe {
            number,
            bytes: Vec::new(),
        });
        Ok(Self {
            session,
            number,
            original,
            settle,
        })
    }

    /// The bytes received so far; `None` once the connection was lost.
    fn take(&self, inner: &mut Inner) -> Option<Vec<u8>> {
        inner
            .probe
            .as_mut()
            .filter(|p| p.number == self.number)
            .map(|p| std::mem::take(&mut p.bytes))
    }

    /// Changes the rate, if the connection is still the one listened to.
    fn change(&self, baud_rate: u32) -> Result<(), SessionError> {
        let mut control = lock(&self.session.control);
        if self.take(&mut self.session.shared.lock()).is_none() {
            return Err(SessionError::NotOpen(self.session.state()));
        }
        Ok(control.set_baud_rate(baud_rate)?)
    }
}

impl baud::Line for Listener<'_> {
    type Error = SessionError;

    fn set_rate(&mut self, baud_rate: u32) -> Result<bool, SessionError> {
        match self.change(baud_rate) {
            Ok(()) => {
                let _ = self.take(&mut self.session.shared.lock());
                Ok(true)
            }
            Err(e) if e.is_device_gone() => Err(e),
            // The adapter or its driver cannot do this rate.
            Err(_) => Ok(false),
        }
    }

    fn listen(&mut self, wait: Duration) -> Result<Vec<u8>, SessionError> {
        let deadline = Instant::now() + wait;
        let shared = &self.session.shared;
        let mut inner = shared.lock();
        loop {
            let Some(bytes) = self.take(&mut inner) else {
                return Err(SessionError::NotOpen(inner.state.clone()));
            };
            let left = deadline.saturating_duration_since(Instant::now());
            if !bytes.is_empty() || left.is_zero() {
                return Ok(bytes);
            }
            inner = shared
                .changed
                .wait_timeout(inner, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Drop for Listener<'_> {
    fn drop(&mut self) {
        // Fails only when the port is gone; reopening it uses the original
        // rate anyway.
        if self.change(self.original).is_ok() {
            // The adapter may still hold bytes received at the last rate.
            std::thread::sleep(self.settle);
        }
        let mut inner = self.session.shared.lock();
        if inner
            .probe
            .as_ref()
            .is_some_and(|p| p.number == self.number)
        {
            inner.probe = None;
        }
    }
}

/// Control half left in place of a released port; never reached, because
/// a released session is not open.
struct Released;

impl TransportControl for Released {
    fn write_all(&mut self, _: &[u8]) -> Result<(), TransportError> {
        Err(TransportError::Disconnected)
    }
    fn set_dtr(&mut self, _: bool) -> Result<(), TransportError> {
        Err(TransportError::Disconnected)
    }
    fn set_rts(&mut self, _: bool) -> Result<(), TransportError> {
        Err(TransportError::Disconnected)
    }
    fn line_states(&mut self) -> Result<LineStates, TransportError> {
        Err(TransportError::Disconnected)
    }
    fn send_break(&mut self, _: Duration) -> Result<(), TransportError> {
        Err(TransportError::Disconnected)
    }
    fn set_baud_rate(&mut self, _: u32) -> Result<(), TransportError> {
        Err(TransportError::Disconnected)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the reader thread hands the log thread, in arrival order.
enum Received {
    Data(u64, Bytes),
    Marker(u64, String),
    /// The connection ended; the session's final state.
    End(SessionState),
}

/// Writes one [`Received`] into the session.
fn deliver(shared: &Shared, received: Received) {
    match received {
        Received::Data(at, bytes) => {
            let mut inner = shared.lock();
            if let Some(probe) = &mut inner.probe {
                probe.bytes.extend_from_slice(&bytes);
            } else {
                inner.log.push_data(at, Direction::Rx, bytes);
            }
            drop(inner);
            shared.changed.notify_all();
        }
        Received::Marker(at, label) => {
            shared.lock().log.push_marker(at, &label);
            shared.changed.notify_all();
        }
        Received::End(state) => shared.finish(state),
    }
}

/// The reader thread: reads and timestamps chunks, and leaves writing them
/// into the log to a thread of its own, so a slow log user (a window
/// reading a large range, a decoder) never delays the next read. Serial
/// readers (`raise`) ask for a higher priority first. When the log thread
/// cannot start, the reader writes the log itself.
fn read_loop(
    shared: &Arc<Shared>,
    mut reader: Box<dyn TransportReader>,
    chunk: usize,
    raise: bool,
    id: SessionId,
) {
    let (tx, rx) = std::sync::mpsc::channel::<Received>();
    let log_shared = Arc::clone(shared);
    let logger = std::thread::Builder::new()
        .name(format!("serialbot-log-{id}"))
        .spawn(move || {
            for received in rx {
                deliver(&log_shared, received);
            }
        })
        .ok();
    // Raised only now: threads started from a raised one would inherit it.
    let priority = if raise {
        raise_current_thread()
    } else {
        ReadPriority::Normal
    };
    shared.priority.store(priority.to_u8(), Ordering::SeqCst);
    let hand_on = |received: Received| {
        if logger.is_some() {
            // The log thread only stops once this sender is gone.
            let _ = tx.send(received);
        } else {
            deliver(shared, received);
        }
    };
    let mut buf = vec![0u8; chunk];
    while !shared.stop.load(Ordering::SeqCst) {
        let result = reader.read(&mut buf);
        while let Some(event) = reader.take_event() {
            hand_on(Received::Marker(shared.clock.now_us(), event));
        }
        match result {
            Ok(0) => {}
            Ok(n) => hand_on(Received::Data(
                shared.clock.now_us(),
                Bytes::copy_from_slice(&buf[..n]),
            )),
            Err(TransportError::Disconnected) => {
                hand_on(Received::End(SessionState::Disconnected));
                break;
            }
            Err(e) => {
                hand_on(Received::End(SessionState::Failed(e.to_string())));
                break;
            }
        }
    }
    // Everything read is in the log before the reader counts as finished.
    drop(tx);
    if let Some(logger) = logger {
        let _ = logger.join();
    }
}

/// Recent received bytes with the sequence number each byte came from.
struct MatchWindow {
    bytes: Vec<u8>,
    /// `(offset in bytes, seq)` for the start of every chunk in `bytes`.
    starts: Vec<(usize, u64)>,
    limit: usize,
}

impl MatchWindow {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            starts: Vec::new(),
            limit,
        }
    }

    fn push(&mut self, seq: u64, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        self.starts.push((self.bytes.len(), seq));
        self.bytes.extend_from_slice(data);
        self.trim();
    }

    /// Drops the oldest bytes beyond the limit, keeping offsets consistent.
    fn trim(&mut self) {
        let excess = self.bytes.len().saturating_sub(self.limit);
        if excess == 0 {
            return;
        }
        self.bytes.drain(..excess);
        // Chunks that end before the cut disappear; the first surviving
        // chunk is clamped to start at offset 0.
        let first_kept = self
            .starts
            .iter()
            .rposition(|&(off, _)| off <= excess)
            .unwrap_or(0);
        self.starts.drain(..first_kept);
        for start in &mut self.starts {
            start.0 = start.0.saturating_sub(excess);
        }
    }

    fn find(&self, pattern: &Regex) -> Option<WaitMatch> {
        let m = pattern.find(&self.bytes)?;
        // The entry containing the last matched byte (or the match start
        // for an empty match).
        let last = m.end().saturating_sub(1).max(m.start());
        let idx = self.starts.partition_point(|&(off, _)| off <= last);
        let seq = self.starts[idx.saturating_sub(1)].1;
        Some(WaitMatch {
            matched: m.as_bytes().to_vec(),
            seq,
            next: Cursor(seq + 1),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;
    use crate::transport::mock::{self, MockDevice};

    const T: Duration = Duration::from_millis(5);
    const LONG: Duration = Duration::from_secs(5);
    const WIN: usize = 64 * 1024;

    fn session() -> (Session, MockDevice, Arc<ManualClock>) {
        let (conn, dev) = mock::connection("mock0", T);
        let clock = Arc::new(ManualClock::new(1_000));
        let s =
            Session::start(SessionId(1), conn, clock.clone(), SessionOptions::default()).unwrap();
        (s, dev, clock)
    }

    fn re(p: &str) -> Regex {
        Regex::new(p).unwrap()
    }

    fn rx_bytes(s: &Session) -> Vec<u8> {
        let r = s.read(Cursor(0), usize::MAX).unwrap();
        r.entries
            .iter()
            .filter_map(|e| match &e.kind {
                EntryKind::Data {
                    direction: Direction::Rx,
                    bytes,
                } => Some(bytes.to_vec()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn id_displays_with_prefix_and_debug_shows_state() {
        let (s, _d, _c) = session();
        assert_eq!(s.id().to_string(), "s1");
        assert_eq!(s.info().name, "mock0");
        assert!(format!("{s:?}").contains("Open"));
    }

    #[test]
    fn received_bytes_land_in_the_log_with_timestamps() {
        let (s, d, _c) = session();
        d.send(b"boot ok\r\n");
        let m = s.wait_for(&re("ok"), Cursor(0), LONG, WIN).unwrap();
        assert!(m.is_some());
        let r = s.read(Cursor(0), usize::MAX).unwrap();
        assert_eq!(r.entries[0].timestamp_us, 1_000);
        assert_eq!(rx_bytes(&s), b"boot ok\r\n");
    }

    #[test]
    fn writes_reach_the_device_and_are_logged_as_tx() {
        let (s, d, clock) = session();
        clock.advance(42);
        let seq = s.write(b"AT\r\n").unwrap();
        assert_eq!(d.take_written(), b"AT\r\n");
        let r = s.read(Cursor(seq), usize::MAX).unwrap();
        assert_eq!(r.entries[0].timestamp_us, 1_042);
        assert_eq!(
            r.entries[0].kind,
            EntryKind::Data {
                direction: Direction::Tx,
                bytes: Bytes::from_static(b"AT\r\n"),
            }
        );
    }

    #[test]
    fn wait_for_matches_across_chunk_boundaries() {
        let (s, d, _c) = session();
        let from = s.end();
        // Make sure the two halves become separate log entries: a reader
        // that finds both queued would merge them into one chunk.
        d.send(b"rst:0x1 (POWERON),boot:0x13 (SPI_FA");
        s.wait_for(&re("SPI_FA"), from, LONG, WIN).unwrap().unwrap();
        d.send(b"ST_FLASH_BOOT)\r\nready");
        let m = s
            .wait_for(&re(r"SPI_FAST_FLASH_BOOT"), from, LONG, WIN)
            .unwrap()
            .unwrap();
        assert_eq!(m.matched, b"SPI_FAST_FLASH_BOOT");
        let entries = s.read(from, usize::MAX).unwrap().entries;
        assert_eq!(entries.len(), 2, "the halves were logged separately");
        assert_eq!(m.seq, entries[1].seq, "the match ends in the second chunk");
    }

    #[test]
    fn wait_for_ignores_sent_bytes_and_data_before_the_cursor() {
        let (s, d, _c) = session();
        d.send(b"OK old\r\n");
        assert!(
            s.wait_for(&re("old"), Cursor(0), LONG, WIN)
                .unwrap()
                .is_some()
        );
        let from = s.end();
        s.write(b"OK echo of tx").unwrap();
        assert_eq!(
            s.wait_for(&re("OK"), from, Duration::from_millis(30), WIN)
                .unwrap(),
            None
        );
    }

    #[test]
    fn wait_for_returns_none_on_timeout() {
        let (s, _d, _c) = session();
        let started = Instant::now();
        let r = s
            .wait_for(&re("never"), s.end(), Duration::from_millis(30), WIN)
            .unwrap();
        assert_eq!(r, None);
        assert!(started.elapsed() >= Duration::from_millis(30));
    }

    #[test]
    fn wait_for_wakes_up_when_data_arrives_later() {
        let (s, d, _c) = session();
        let from = s.end();
        let feeder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            d.send(b"+CSQ: 23,99\r\nOK\r\n");
            d
        });
        let m = s
            .wait_for(&re(r"\+CSQ: (\d+)"), from, LONG, WIN)
            .unwrap()
            .unwrap();
        assert_eq!(m.matched, b"+CSQ: 23");
        drop(feeder.join().unwrap());
    }

    #[test]
    fn next_cursor_lets_consecutive_waits_see_later_matches_only() {
        let (s, d, _c) = session();
        d.send(b"A1\r\n");
        let first = s
            .wait_for(&re(r"A\d"), Cursor(0), LONG, WIN)
            .unwrap()
            .unwrap();
        assert_eq!(first.matched, b"A1");
        d.send(b"A2\r\n");
        let second = s
            .wait_for(&re(r"A\d"), first.next, LONG, WIN)
            .unwrap()
            .unwrap();
        assert_eq!(second.matched, b"A2");
    }

    #[test]
    fn send_and_expect_matches_only_the_reply() {
        let (s, d, _c) = session();
        d.send(b"OK stale\r\n");
        assert!(
            s.wait_for(&re("stale"), Cursor(0), LONG, WIN)
                .unwrap()
                .is_some()
        );
        let replier = std::thread::spawn(move || {
            while d.take_written().is_empty() {
                std::thread::sleep(Duration::from_millis(1));
            }
            d.send(b"\r\nOK\r\n");
            d
        });
        let m = s
            .send_and_expect(b"AT\r\n", &re(r"OK\r\n"), LONG, WIN)
            .unwrap()
            .unwrap();
        assert_eq!(m.matched, b"OK\r\n");
        drop(replier.join().unwrap());
    }

    /// Control half that makes the device answer *inside* `write_all`, and
    /// waits until the reader has logged the answer before returning, so the
    /// reply is logged before the command.
    struct InstantReply {
        inner: Box<dyn TransportControl>,
        device: MockDevice,
        reply: &'static [u8],
        logged: Arc<Shared>,
    }

    impl TransportControl for InstantReply {
        fn write_all(&mut self, data: &[u8]) -> Result<(), TransportError> {
            self.inner.write_all(data)?;
            let before = self.logged.lock().log.end();
            self.device.send(self.reply);
            while self.logged.lock().log.end() == before {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        }
        fn set_dtr(&mut self, l: bool) -> Result<(), TransportError> {
            self.inner.set_dtr(l)
        }
        fn set_rts(&mut self, l: bool) -> Result<(), TransportError> {
            self.inner.set_rts(l)
        }
        fn line_states(&mut self) -> Result<LineStates, TransportError> {
            self.inner.line_states()
        }
        fn send_break(&mut self, d: Duration) -> Result<(), TransportError> {
            self.inner.send_break(d)
        }
        fn set_baud_rate(&mut self, b: u32) -> Result<(), TransportError> {
            self.inner.set_baud_rate(b)
        }
    }

    /// Puts `control` in place of the session's control half, which is
    /// returned so a wrapper can forward to it.
    fn swap_control(s: &Session, control: Box<dyn TransportControl>) -> Box<dyn TransportControl> {
        std::mem::replace(&mut *lock(&s.control), control)
    }

    #[test]
    fn a_reply_during_the_write_is_logged_after_the_command() {
        // Regression: the TX entry was logged after write_all returned, so a
        // device answering within the write showed its reply before the
        // command (seen in the app with a fast PTY device).
        let (s, d, _c) = session();
        let original = swap_control(&s, mock::connection("unused", T).0.control);
        swap_control(
            &s,
            Box::new(InstantReply {
                inner: original,
                device: d,
                reply: b"OK\r\n",
                logged: Arc::clone(&s.shared),
            }),
        );

        let m = s
            .send_and_expect(b"AT\r\n", &re(r"OK"), Duration::from_millis(200), WIN)
            .unwrap();
        assert!(m.is_some(), "the reply was found");
        let entries = s.read(Cursor(0), usize::MAX).unwrap().entries;
        let directions: Vec<Direction> = entries
            .iter()
            .map(|e| match &e.kind {
                EntryKind::Data { direction, .. } => *direction,
                EntryKind::Marker { .. } => panic!("unexpected marker"),
            })
            .collect();
        assert_eq!(directions, [Direction::Tx, Direction::Rx]);
    }

    /// A control half whose writes fail.
    struct FailingWrite;

    impl TransportControl for FailingWrite {
        fn write_all(&mut self, _: &[u8]) -> Result<(), TransportError> {
            Err(TransportError::Io(std::io::Error::other("cable cut")))
        }
        fn set_dtr(&mut self, _: bool) -> Result<(), TransportError> {
            Ok(())
        }
        fn set_rts(&mut self, _: bool) -> Result<(), TransportError> {
            Ok(())
        }
        fn line_states(&mut self) -> Result<LineStates, TransportError> {
            Ok(LineStates::default())
        }
        fn send_break(&mut self, _: Duration) -> Result<(), TransportError> {
            Ok(())
        }
        fn set_baud_rate(&mut self, _: u32) -> Result<(), TransportError> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_write_is_marked_in_the_log() {
        let (s, _d, _c) = session();
        swap_control(&s, Box::new(FailingWrite));
        let err = s.write(b"AT\r\n").unwrap_err();
        assert!(err.to_string().contains("cable cut"), "{err}");
        let entries = s.read(Cursor(0), usize::MAX).unwrap().entries;
        assert_eq!(entries.len(), 2, "the attempt and its failure");
        assert!(matches!(
            entries[0].kind,
            EntryKind::Data {
                direction: Direction::Tx,
                ..
            }
        ));
        assert!(matches!(
            &entries[1].kind,
            EntryKind::Marker { label } if label == "TX failed: I/O error: cable cut"
        ));
    }

    #[test]
    fn disconnect_wakes_waiters_and_blocks_writes() {
        let (s, d, _c) = session();
        let from = s.end();
        let unplug = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            d.send(b"last");
            d.disconnect();
        });
        let r = s.wait_for(&re("never"), from, LONG, WIN);
        assert!(matches!(
            r,
            Err(SessionError::NotOpen(SessionState::Disconnected))
        ));
        unplug.join().unwrap();
        assert_eq!(s.state(), SessionState::Disconnected);
        assert_eq!(rx_bytes(&s), b"last", "data before unplug is kept");
        assert!(matches!(s.write(b"x"), Err(SessionError::NotOpen(_))));
        assert!(matches!(s.set_dtr(true), Err(SessionError::NotOpen(_))));
        // Markers still work on a dead session.
        s.mark("unplugged");
    }

    #[test]
    fn data_received_before_disconnect_still_matches() {
        let (s, d, _c) = session();
        let from = s.end();
        d.send(b"panic'ed (LoadProhibited)");
        d.disconnect();
        // Give the reader time to see the disconnect.
        while s.state() == SessionState::Open {
            std::thread::sleep(Duration::from_millis(1));
        }
        let m = s.wait_for(&re("LoadProhibited"), from, LONG, WIN).unwrap();
        assert!(m.is_some());
    }

    #[test]
    fn control_calls_pass_through_while_open() {
        let (s, d, _c) = session();
        s.set_dtr(true).unwrap();
        s.set_rts(true).unwrap();
        s.send_break(Duration::from_millis(1)).unwrap();
        s.set_baud_rate(921_600).unwrap();
        let lines = s.line_states().unwrap();
        assert_eq!(lines, LineStates::default());
        assert!(d.dtr() && d.rts());
        assert_eq!(d.baud_rate(), 921_600);
        assert_eq!(d.breaks().len(), 1);
    }

    #[test]
    fn output_signals_are_remembered_and_logged() {
        let (s, d, _c) = session();
        assert_eq!(s.output_signals(), OutputSignals::default());
        s.set_dtr(false).unwrap();
        s.set_rts(true).unwrap();
        assert_eq!(
            s.output_signals(),
            OutputSignals {
                dtr: Some(false),
                rts: Some(true)
            }
        );
        assert!(!d.dtr() && d.rts());
        let labels: Vec<String> = s
            .read(Cursor(0), usize::MAX)
            .unwrap()
            .entries
            .into_iter()
            .map(|e| match e.kind {
                EntryKind::Marker { label } => label,
                other @ EntryKind::Data { .. } => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(labels, ["DTR=0", "RTS=1"]);
    }

    #[test]
    fn rts_is_refused_under_hardware_flow_control() {
        let (mut conn, dev) = mock::connection("mock0", T);
        conn.info.capabilities.manual_rts = false;
        let s = Session::start(
            SessionId(1),
            conn,
            Arc::new(ManualClock::new(0)),
            SessionOptions::default(),
        )
        .unwrap();
        let before = dev.rts();
        let err = s.set_rts(!before).unwrap_err();
        assert!(err.to_string().contains("hardware flow control"), "{err}");
        assert_eq!(dev.rts(), before, "the driver was not asked");
        assert_eq!(s.output_signals().rts, None);
        assert_eq!(s.end(), Cursor(0), "nothing logged");
        // DTR is unaffected.
        s.set_dtr(false).unwrap();
        assert!(!dev.dtr());
    }

    #[test]
    fn failed_signal_changes_are_not_remembered() {
        let (s, d, _c) = session();
        d.disconnect();
        while s.state() == SessionState::Open {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(s.set_dtr(true).is_err());
        assert_eq!(s.output_signals(), OutputSignals::default());
        assert_eq!(s.end(), Cursor(0), "nothing logged");
    }

    #[test]
    fn reattach_reports_a_device_that_drops_again_at_once() {
        let (s, d, _c) = session();
        d.disconnect();
        while s.state() == SessionState::Open {
            std::thread::sleep(Duration::from_millis(1));
        }
        let (conn, d2) = mock::connection("mock0", T);
        d2.disconnect();
        s.reattach(conn).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while s.state() == SessionState::Open {
            assert!(std::time::Instant::now() < deadline, "second drop lost");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(s.state(), SessionState::Disconnected);
    }

    #[test]
    fn reattach_continues_a_disconnected_session() {
        let (s, d, _c) = session();
        s.set_dtr(true).unwrap();
        s.set_rts(false).unwrap();
        d.send(b"before");
        d.disconnect();
        while s.state() == SessionState::Open {
            std::thread::sleep(Duration::from_millis(1));
        }
        let before = s.end();
        let (conn, d2) = mock::connection("mock0", T);
        assert!(!d2.dtr());
        s.reattach(conn).unwrap();
        assert_eq!(s.state(), SessionState::Open);
        // The lines the user set are driven again on the new connection.
        assert_eq!(
            s.output_signals(),
            OutputSignals {
                dtr: Some(true),
                rts: Some(false)
            }
        );
        assert!(d2.dtr() && !d2.rts());
        let markers: Vec<String> = s
            .read(before, usize::MAX)
            .unwrap()
            .entries
            .into_iter()
            .filter_map(|e| match e.kind {
                EntryKind::Marker { label } => Some(label),
                EntryKind::Data { .. } => None,
            })
            .collect();
        assert_eq!(markers, ["reconnected", "DTR=1 RTS=0 restored"]);
        d2.send(b"after");
        let m = s
            .wait_for(&re("after"), Cursor(0), Duration::from_secs(5), WIN)
            .unwrap();
        assert!(m.is_some(), "the new reader logs into the same log");
        s.write(b"hi").unwrap();
        assert_eq!(d2.take_written(), b"hi");
        assert!(rx_bytes(&s).starts_with(b"before"), "the history is kept");
    }

    #[test]
    fn reattach_restores_only_the_lines_that_were_set() {
        let (s, d, _c) = session();
        d.disconnect();
        while s.state() == SessionState::Open {
            std::thread::sleep(Duration::from_millis(1));
        }
        let before = s.end();
        let (conn, d2) = mock::connection("mock0", T);
        s.reattach(conn).unwrap();
        assert_eq!(s.output_signals(), OutputSignals::default());
        assert!(!d2.dtr() && !d2.rts());
        let entries = s.read(before, usize::MAX).unwrap().entries;
        assert_eq!(entries.len(), 1, "only `reconnected`, nothing restored");

        // With hardware flow control on the new connection, RTS is its own.
        s.set_dtr(false).unwrap();
        s.set_rts(true).unwrap();
        d2.disconnect();
        while s.state() == SessionState::Open {
            std::thread::sleep(Duration::from_millis(1));
        }
        let before = s.end();
        let (mut conn, d3) = mock::connection("mock0", T);
        conn.info.capabilities.manual_rts = false;
        s.reattach(conn).unwrap();
        assert!(!d3.dtr() && !d3.rts());
        assert_eq!(
            s.output_signals(),
            OutputSignals {
                dtr: Some(false),
                rts: None
            }
        );
        let labels: Vec<String> = s
            .read(before, usize::MAX)
            .unwrap()
            .entries
            .into_iter()
            .filter_map(|e| match e.kind {
                EntryKind::Marker { label } => Some(label),
                EntryKind::Data { .. } => None,
            })
            .collect();
        assert_eq!(labels, ["reconnected", "DTR=0 restored"]);
    }

    #[test]
    fn entries_record_who_caused_them() {
        let (s, d, _c) = session();
        s.write(b"user").unwrap();
        s.write_as(b"agent", Actor::Ai).unwrap();
        s.set_dtr_as(true, Actor::Ai).unwrap();
        s.set_rts(false).unwrap();
        s.mark_as("checkpoint", Actor::Ai);
        s.send_break_as(Duration::from_millis(5), Actor::Ai)
            .unwrap();
        s.send_break(Duration::from_millis(5)).unwrap();
        let re = regex::bytes::Regex::new("OK").unwrap();
        d.send(b"OK");
        s.send_and_expect_as(b"AT", &re, Duration::from_secs(5), 64, Actor::Ai)
            .unwrap();
        let actors: Vec<Actor> = s
            .read(Cursor(0), usize::MAX)
            .unwrap()
            .entries
            .iter()
            .filter(|e| {
                !matches!(
                    e.kind,
                    EntryKind::Data {
                        direction: Direction::Rx,
                        ..
                    }
                )
            })
            .map(|e| e.actor)
            .collect();
        assert_eq!(
            actors,
            [
                Actor::User,
                Actor::Ai,
                Actor::Ai,
                Actor::User,
                Actor::Ai,
                Actor::Ai,
                Actor::User,
                Actor::Ai
            ]
        );
        assert!(
            s.read(Cursor(0), usize::MAX)
                .unwrap()
                .entries
                .iter()
                .filter(|e| matches!(
                    e.kind,
                    EntryKind::Data {
                        direction: Direction::Rx,
                        ..
                    }
                ))
                .all(|e| e.actor == Actor::User),
            "received data belongs to the device"
        );
    }

    #[test]
    fn closing_a_lost_session_marks_it_closed() {
        let (s, d, _c) = session();
        d.disconnect();
        while s.state() == SessionState::Open {
            std::thread::sleep(Duration::from_millis(1));
        }
        s.close();
        assert_eq!(s.state(), SessionState::Closed);
        let (conn, _d2) = mock::connection("mock0", T);
        assert!(s.reattach(conn).is_err(), "closed stays closed");
    }

    #[test]
    fn reattach_needs_a_lost_session() {
        let (s, _d, _c) = session();
        let err = s.reattach(mock::connection("x", T).0).unwrap_err();
        assert!(matches!(err, SessionError::NotOpen(SessionState::Open)));
        s.close();
        let err = s.reattach(mock::connection("x", T).0).unwrap_err();
        assert!(matches!(err, SessionError::NotOpen(SessionState::Closed)));
    }

    #[test]
    fn close_is_prompt_idempotent_and_keeps_the_log() {
        let (s, d, _c) = session();
        d.send(b"keep me");
        s.wait_for(&re("keep me"), Cursor(0), LONG, WIN).unwrap();
        let started = Instant::now();
        s.close();
        s.close();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(s.state(), SessionState::Closed);
        assert_eq!(rx_bytes(&s), b"keep me");
        assert!(matches!(
            s.write(b"x"),
            Err(SessionError::NotOpen(SessionState::Closed))
        ));
    }

    #[test]
    fn markers_are_logged_and_wake_readers() {
        let (s, _d, clock) = session();
        clock.advance(7);
        let seq = s.mark("reset");
        let r = s.read(Cursor(seq), usize::MAX).unwrap();
        assert_eq!(r.entries[0].timestamp_us, 1_007);
        assert_eq!(
            r.entries[0].kind,
            EntryKind::Marker {
                label: "reset".into()
            }
        );
    }

    #[test]
    fn alias_can_be_set_and_cleared() {
        let (s, _d, _c) = session();
        assert_eq!(s.alias(), None);
        s.set_alias(Some("main board".into()));
        assert_eq!(s.alias().as_deref(), Some("main board"));
        s.set_alias(None);
        assert_eq!(s.alias(), None);
    }

    #[test]
    fn invalid_cursor_is_reported() {
        let (s, _d, _c) = session();
        assert!(matches!(
            s.read(Cursor(99), 1),
            Err(SessionError::Log(LogError::CursorAhead { .. }))
        ));
    }

    #[test]
    fn zero_log_capacity_is_rejected() {
        let (conn, _d) = mock::connection("m", T);
        let opts = SessionOptions {
            log_capacity: 0,
            ..SessionOptions::default()
        };
        let r = Session::start(SessionId(1), conn, Arc::new(ManualClock::new(0)), opts);
        assert!(matches!(r, Err(SessionError::Log(LogError::ZeroCapacity))));
    }

    #[test]
    fn match_window_trims_old_bytes_but_keeps_seq_mapping() {
        let mut w = MatchWindow::new(8);
        w.push(1, b"abcdef");
        w.push(2, b"ghij");
        w.push(3, b"");
        // Only the last 8 bytes remain: "cdefghij".
        assert_eq!(w.bytes, b"cdefghij");
        let m = w.find(&re("fgh")).unwrap();
        assert_eq!(m.seq, 2, "match ends in the second chunk");
        let m = w.find(&re("cde")).unwrap();
        assert_eq!(m.seq, 1);
        assert!(w.find(&re("ab")).is_none(), "trimmed bytes are gone");
        w.push(4, b"0123456789");
        assert_eq!(w.bytes, b"23456789");
        assert_eq!(w.find(&re("2")).unwrap().seq, 4);
    }

    #[test]
    fn empty_match_maps_to_its_entry() {
        let mut w = MatchWindow::new(16);
        w.push(5, b"xy");
        let m = w.find(&re("^")).unwrap();
        assert_eq!((m.seq, m.matched.len()), (5, 0));
    }

    /// Short enough for a test, long enough for the mock's 5 ms reads.
    const QUICK: Timing = Timing {
        limit: Duration::from_secs(8),
        settle: Duration::from_millis(10),
        dwell: Duration::from_millis(60),
        promising: Duration::from_millis(200),
    };

    /// A device printing at `rate` until dropped.
    struct Chatter {
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Chatter {
        fn start(device: &MockDevice, rate: u32) -> Self {
            let (device, stop) = (device.clone(), Arc::new(AtomicBool::new(false)));
            let flag = Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                while !flag.load(Ordering::SeqCst) {
                    device.send_at(b"temp=24.31 hum=51.8 ok\r\n", rate);
                    std::thread::sleep(Duration::from_millis(4));
                }
            });
            Self {
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for Chatter {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            self.thread.take().unwrap().join().unwrap();
        }
    }

    fn markers(s: &Session) -> Vec<(String, Actor)> {
        let r = s.read(Cursor(0), usize::MAX).unwrap();
        r.entries
            .into_iter()
            .filter_map(|e| match e.kind {
                EntryKind::Marker { label } => Some((label, e.actor)),
                EntryKind::Data { .. } => None,
            })
            .collect()
    }

    fn detect(s: &Session) -> Result<Report, SessionError> {
        let go = AtomicBool::new(false);
        s.detect_baud(115_200, &QUICK, &go, &mut |_| {}, Actor::User)
    }

    #[test]
    fn detection_reports_the_rate_and_leaves_the_port_and_log_alone() {
        let (s, d, _c) = session();
        let chatter = Chatter::start(&d, 38_400);
        let mut rates = Vec::new();
        let go = AtomicBool::new(false);
        let report = s
            .detect_baud(
                115_200,
                &QUICK,
                &go,
                &mut |p| rates.push(p.baud_rate),
                Actor::Ai,
            )
            .unwrap();
        drop(chatter);
        assert_eq!(
            report.sure().map(|g| g.baud_rate),
            Some(38_400),
            "{report:?}"
        );
        assert_eq!(rates[..2], [115_200, 9600]);
        // The user has not chosen yet: the port is as it was.
        assert_eq!(d.baud_rate(), 115_200);
        let marker = ("baud rate detection: 38400".to_owned(), Actor::Ai);
        assert_eq!(markers(&s), [marker]);
        // Nothing heard during the search is in the log before its marker.
        let first = s.read(Cursor(0), usize::MAX).unwrap().entries.remove(0);
        assert!(matches!(first.kind, EntryKind::Marker { .. }), "{first:?}");
        assert!(d.take_written().is_empty(), "nothing is ever sent");
        // Afterwards everything works as before.
        s.set_baud_rate(38_400).unwrap();
        let from = s.end();
        d.send_at(b"hello again\r\n", 38_400);
        assert!(
            s.wait_for(&re("hello again"), from, LONG, WIN)
                .unwrap()
                .is_some()
        );
        s.write(b"AT").unwrap();
        assert_eq!(d.take_written(), b"AT");
    }

    #[test]
    fn the_app_recognises_the_refusal_to_send() {
        // `sendError` in app/src/App.tsx translates it by how it starts.
        let text = SessionError::Detecting.to_string();
        assert!(text.starts_with("the baud rate is being detected"));
    }

    #[test]
    fn silence_noise_and_doubt_are_told_apart_in_the_log() {
        let quick = Timing {
            limit: Duration::from_millis(100),
            ..QUICK
        };
        let go = AtomicBool::new(false);
        let (s, _d, _c) = session();
        let report = s
            .detect_baud(9600, &quick, &go, &mut |_| {}, Actor::User)
            .unwrap();
        assert_eq!(report, Report::default());
        assert_eq!(markers(&s)[0].0, "baud rate detection: nothing received");
        let label = |report: &Report| detection_label(report);
        let noise = Report {
            heard: 90,
            ..Report::default()
        };
        assert_eq!(label(&noise), "baud rate detection: no rate fits");
        let doubt = Report {
            guesses: vec![baud::Guess {
                baud_rate: 9600,
                sure: false,
                score: 90,
                sample: "ready".into(),
            }],
            ..noise
        };
        assert_eq!(label(&doubt), "baud rate detection: 9600?");
    }

    #[test]
    fn while_detecting_nothing_is_sent_but_the_board_can_be_reset() {
        let (s, d, _c) = session();
        let s = Arc::new(s);
        let cancel = Arc::new(AtomicBool::new(false));
        let (started, at_work) = std::sync::mpsc::channel();
        let search = {
            let (s, cancel) = (Arc::clone(&s), Arc::clone(&cancel));
            std::thread::spawn(move || {
                let mut tell = |_| {
                    let _ = started.send(());
                };
                s.detect_baud(9600, &QUICK, &cancel, &mut tell, Actor::User)
            })
        };
        at_work.recv().unwrap();
        for refused in [
            s.write(b"AT").map(drop),
            s.set_baud_rate(57_600),
            detect(&s).map(drop),
        ] {
            let error = refused.unwrap_err();
            assert!(matches!(error, SessionError::Detecting), "{error:?}");
            assert!(!error.is_device_gone());
        }
        s.set_dtr(true).unwrap();
        s.set_rts(false).unwrap();
        s.send_break(Duration::from_millis(1)).unwrap();
        assert!(d.dtr());
        cancel.store(true, Ordering::SeqCst);
        let asked = Instant::now();
        let report = search.join().unwrap().unwrap();
        assert!(report.cancelled);
        assert!(asked.elapsed() < Duration::from_secs(1), "cancels promptly");
        assert_eq!(d.baud_rate(), 9600);
        assert!(d.take_written().is_empty());
        assert_eq!(
            markers(&s).last().unwrap().0,
            "baud rate detection: cancelled"
        );
        s.write(b"AT").unwrap();
    }

    #[test]
    fn losing_or_closing_the_port_ends_detection() {
        // Unplugged.
        let (s, d, _c) = session();
        let unplug = {
            let d = d.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(80));
                d.disconnect();
            })
        };
        let lost = detect(&s).unwrap_err();
        assert!(lost.is_device_gone(), "{lost:?}");
        unplug.join().unwrap();
        // The session continues over a new connection, logging again.
        let (again, d) = mock::connection("mock0", T);
        s.reattach(again).unwrap();
        d.send(b"back\r\n");
        assert!(
            s.wait_for(&re("back"), Cursor(0), LONG, WIN)
                .unwrap()
                .is_some()
        );
        s.write(b"AT").unwrap();
        // Closed on request.
        let s = Arc::new(s);
        let closer = {
            let s = Arc::clone(&s);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(80));
                s.close();
            })
        };
        assert!(detect(&s).unwrap_err().is_device_gone());
        closer.join().unwrap();
        assert!(matches!(detect(&s), Err(SessionError::NotOpen(_))));
    }

    #[test]
    fn a_search_cut_off_by_a_reconnect_does_not_touch_the_new_connection() {
        let (s, old, _c) = session();
        let stale = Listener::start(&s, 9600, Duration::ZERO).unwrap();
        old.disconnect();
        while s.state() == SessionState::Open {
            std::thread::sleep(T);
        }
        let (again, new) = mock::connection("mock0", T);
        s.reattach(again).unwrap();
        let fresh = Listener::start(&s, 57_600, Duration::ZERO).unwrap();
        drop(stale);
        assert_eq!(
            new.baud_rate(),
            115_200,
            "the old search restores nothing here"
        );
        assert!(matches!(s.write(b"x"), Err(SessionError::Detecting)));
        drop(fresh);
        assert_eq!(new.baud_rate(), 57_600);
        s.write(b"x").unwrap();
    }

    #[test]
    fn connections_without_a_baud_rate_are_refused() {
        let mut capabilities = mock::connection("x", T).0.info.capabilities;
        capabilities.live_baud_rate = false;
        let (conn, _d) = mock::connection_with("net", T, capabilities);
        let clock = Arc::new(ManualClock::new(0));
        let s = Session::start(SessionId(2), conn, clock, SessionOptions::default()).unwrap();
        assert!(matches!(
            detect(&s),
            Err(SessionError::Transport(TransportError::Unsupported(_)))
        ));
        assert!(markers(&s).is_empty());
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;
    use crate::clock::ManualClock;
    use crate::transport::mock;
    use std::sync::atomic::AtomicUsize;

    /// A device that always has the next byte ready, like a port at full
    /// speed, and counts how often it was read.
    struct Busy {
        next: u8,
        reads: Arc<AtomicUsize>,
    }

    impl TransportReader for Busy {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1));
            buf[0] = self.next;
            self.next = self.next.wrapping_add(1);
            Ok(1)
        }
    }

    fn rx(s: &Session) -> Vec<u8> {
        s.read(Cursor(0), usize::MAX)
            .unwrap()
            .entries
            .iter()
            .filter_map(|e| match &e.kind {
                EntryKind::Data { bytes, .. } => Some(bytes.to_vec()),
                EntryKind::Marker { .. } => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn reading_goes_on_while_the_log_is_busy() {
        let (mut conn, _dev) = mock::connection("busy", Duration::from_millis(5));
        let reads = Arc::new(AtomicUsize::new(0));
        conn.reader = Box::new(Busy {
            next: 0,
            reads: Arc::clone(&reads),
        });
        let clock = Arc::new(ManualClock::new(0));
        let s = Session::start(SessionId(7), conn, clock, SessionOptions::default()).unwrap();
        std::thread::sleep(Duration::from_millis(20));

        // Someone holds the log for a while: the port is still read.
        let before;
        {
            let _busy = s.shared.lock();
            before = reads.load(Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(200));
            let during = reads.load(Ordering::SeqCst) - before;
            assert!(during >= 20, "only {during} reads while the log was held");
        }
        std::thread::sleep(Duration::from_millis(20));
        s.close();
        // Nothing read was lost or reordered on the way into the log.
        let got = rx(&s);
        assert!(got.len() > before + 20);
        assert!(
            got.iter()
                .zip((0..=255u8).cycle())
                .all(|(&b, want)| b == want)
        );
        // Not a serial port: the reader keeps the normal priority.
        assert_eq!(s.read_priority(), ReadPriority::Normal);
    }

    #[test]
    fn serial_readers_ask_for_a_higher_priority() {
        let (mut conn, _dev) = mock::connection("ttyS9", Duration::from_millis(5));
        conn.info.kind = TransportKind::Serial;
        let expected = std::thread::spawn(raise_current_thread).join().unwrap();
        let s = Session::start(
            SessionId(8),
            conn,
            Arc::new(ManualClock::new(0)),
            SessionOptions::default(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while s.read_priority() != expected && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        // Whatever this machine grants a thread, the reader got it too.
        assert_eq!(s.read_priority(), expected);
        // The thread writing the log keeps the normal policy.
        #[cfg(target_os = "linux")]
        {
            // The reader starts it; wait for it to show up.
            let mut log = linux_policy("serialbot-log-s8");
            while log.is_none() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
                log = linux_policy("serialbot-log-s8");
            }
            assert_eq!(log, Some(0));
            if expected == ReadPriority::Realtime {
                assert_eq!(linux_policy("serialbot-rx-s8"), Some(1));
            }
        }
        s.close();
    }

    /// The scheduling policy (0 is `SCHED_OTHER`, 1 `SCHED_FIFO`) of this
    /// process's thread called `name`, from `/proc`.
    #[cfg(target_os = "linux")]
    fn linux_policy(name: &str) -> Option<u32> {
        // `comm` holds at most 15 bytes of the name.
        let short = &name[..name.len().min(15)];
        std::fs::read_dir("/proc/self/task")
            .ok()?
            .flatten()
            .find_map(|task| {
                let comm = std::fs::read_to_string(task.path().join("comm")).ok()?;
                if comm.trim() != short {
                    return None;
                }
                let stat = std::fs::read_to_string(task.path().join("stat")).ok()?;
                // Fields after the parenthesised name; the policy is field 41.
                let rest = &stat[stat.rfind(')')? + 2..];
                rest.split(' ').nth(38)?.parse().ok()
            })
    }

    #[test]
    fn the_end_of_a_connection_comes_after_its_data() {
        let (conn, dev) = mock::connection("gone", Duration::from_millis(5));
        let s = Session::start(
            SessionId(9),
            conn,
            Arc::new(ManualClock::new(0)),
            SessionOptions::default(),
        )
        .unwrap();
        dev.send(b"last words");
        dev.disconnect();
        let deadline = Instant::now() + Duration::from_secs(5);
        while s.state() == SessionState::Open && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.state(), SessionState::Disconnected);
        assert_eq!(rx(&s), b"last words");
    }
}
