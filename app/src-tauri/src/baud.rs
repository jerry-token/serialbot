// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Baud rate searches the user started, one per session.
//!
//! A search runs in the background, so the window stays usable (to reset
//! the board with DTR / RTS, for example) and reads its progress. It ends
//! with a list of guesses; the port is back at its own rate, and only the
//! user changes it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use serde::Serialize;
use serialbot_core::baud::{Report, Timing};
use serialbot_core::log::Actor;
use serialbot_core::{SessionId, SessionManager};

/// One rate that made sense of what the device sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuessDto {
    /// The rate.
    pub baud_rate: u32,
    /// Whether it is all but certain.
    pub sure: bool,
    /// Share of the data that made sense, 0 to 100.
    pub score: u8,
    /// The start of what was received at this rate.
    pub sample: String,
}

/// A session's search: where it is, or how it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BaudStatus {
    /// Whether it is still listening.
    pub running: bool,
    /// Whether it ended with a result; `guesses` and `heard` are then final.
    /// `false` when it was cancelled or failed.
    pub finished: bool,
    /// The rate the port had when the search began, and has again after it.
    pub current: u32,
    /// The rate being listened at.
    pub trying: Option<u32>,
    /// Bytes received so far, at all rates.
    pub heard: usize,
    /// The rates that made sense, best first; empty until the search ends.
    pub guesses: Vec<GuessDto>,
    /// Why it failed, e.g. because the device went away.
    pub error: Option<String>,
}

impl BaudStatus {
    fn finish(&mut self, report: Report) {
        self.finished = !report.cancelled;
        self.heard = report.heard;
        // Whoever cancels a search does not want its half of an answer.
        if report.cancelled {
            return;
        }
        self.guesses = report
            .guesses
            .into_iter()
            .map(|g| GuessDto {
                baud_rate: g.baud_rate,
                sure: g.sure,
                score: g.score,
                sample: g.sample,
            })
            .collect();
    }
}

#[derive(Debug)]
struct Search {
    cancel: Arc<AtomicBool>,
    status: Arc<Mutex<BaudStatus>>,
    thread: Option<JoinHandle<()>>,
}

impl Search {
    /// Ends the search and waits until the port has its rate back.
    fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The searches, by session id.
#[derive(Debug, Default)]
pub struct BaudSearches {
    searches: Mutex<HashMap<u32, Search>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl BaudSearches {
    /// Starts listening on session `id`, replacing what its last search
    /// found. Fails when the session does not exist or is being searched
    /// already; anything that goes wrong later is in
    /// [`BaudStatus::error`].
    pub fn start(
        &self,
        id: u32,
        manager: &Arc<SessionManager>,
        timing: Timing,
    ) -> Result<(), String> {
        let current = manager
            .baud_rate(SessionId(id))
            .map_err(|e| e.to_string())?;
        let mut searches = lock(&self.searches);
        if searches.get(&id).is_some_and(|s| lock(&s.status).running) {
            return Err("the baud rate is being detected already".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(BaudStatus {
            running: true,
            current,
            ..BaudStatus::default()
        }));
        let thread = {
            let (manager, cancel, status) = (
                Arc::clone(manager),
                Arc::clone(&cancel),
                Arc::clone(&status),
            );
            std::thread::spawn(move || {
                let mut progress = |p: serialbot_core::baud::Progress| {
                    let mut s = lock(&status);
                    s.trying = Some(p.baud_rate);
                    s.heard = p.heard;
                };
                let result = manager.detect_baud(
                    SessionId(id),
                    &timing,
                    &cancel,
                    &mut progress,
                    Actor::User,
                );
                let mut s = lock(&status);
                s.running = false;
                s.trying = None;
                match result {
                    Ok(report) => s.finish(report),
                    Err(e) => s.error = Some(e.to_string()),
                }
            })
        };
        searches.insert(
            id,
            Search {
                cancel,
                status,
                thread: Some(thread),
            },
        );
        Ok(())
    }

    /// Cancels the session's search, if one runs, and waits until the port
    /// has its rate back. The status stays readable.
    pub fn stop(&self, id: u32) {
        if let Some(search) = lock(&self.searches).get_mut(&id) {
            search.stop();
        }
    }

    /// Cancels the session's search and forgets its result.
    pub fn remove(&self, id: u32) {
        let search = lock(&self.searches).remove(&id);
        if let Some(mut search) = search {
            search.stop();
        }
    }

    /// The session's current or last search; all empty without one.
    pub fn status(&self, id: u32) -> BaudStatus {
        lock(&self.searches)
            .get(&id)
            .map(|s| lock(&s.status).clone())
            .unwrap_or_default()
    }

    /// Cancels every search (on app exit).
    pub fn stop_all(&self) {
        let searches: Vec<Search> = lock(&self.searches).drain().map(|(_, s)| s).collect();
        for mut search in searches {
            search.stop();
        }
    }
}
