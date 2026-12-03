// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Scheduling of the threads that read serial ports.
//!
//! A USB-serial adapter keeps only a small FIFO, and the operating system's
//! driver a buffer of a few kilobytes: at 2 Mbit/s (about 200 KB/s) a
//! reader that is not scheduled for a few tens of milliseconds loses data.
//! The reader thread therefore asks for a higher priority. It only reads
//! and hands the bytes on (the log is written by another thread), and it
//! blocks in the read between chunks, so it never keeps the CPU from
//! anything else for long.

use thread_priority::ThreadPriority;

/// How a session's reader thread got scheduled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReadPriority {
    /// The operating system's normal priority: not a serial port, or the
    /// system refused a higher one.
    Normal,
    /// Above normal threads: Windows' time-critical thread priority, the
    /// highest priority of the normal policy on Linux (needs `CAP_SYS_NICE`
    /// or an `RLIMIT_NICE`), or the highest of the default policy on macOS.
    High,
    /// Linux real-time scheduling (`SCHED_FIFO`): needs `CAP_SYS_NICE` or an
    /// `rtprio` limit for the user (`/etc/security/limits.conf`).
    Realtime,
}

impl ReadPriority {
    /// `normal`, `high` or `realtime`, as tools report it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::High => "high",
            Self::Realtime => "realtime",
        }
    }

    pub(crate) fn from_u8(value: u8) -> Self {
        match value {
            2 => Self::Realtime,
            1 => Self::High,
            _ => Self::Normal,
        }
    }

    pub(crate) fn to_u8(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::High => 1,
            Self::Realtime => 2,
        }
    }
}

/// The `SCHED_FIFO` priority asked for on Linux: above ordinary real-time
/// helpers, below the kernel's interrupt threads (50), which deliver the
/// USB data in the first place.
#[cfg(target_os = "linux")]
const FIFO_PRIORITY: u8 = 30;

/// Raises the calling thread's priority as far as the system allows, best
/// first: real-time on Linux, then the highest normal priority. Returns
/// what it got; a refusal leaves the thread as it was.
pub fn raise_current_thread() -> ReadPriority {
    #[cfg(target_os = "linux")]
    {
        use thread_priority::unix::{
            RealtimeThreadSchedulePolicy, ThreadSchedulePolicy, set_thread_priority_and_policy,
            thread_native_id,
        };
        let realtime = set_thread_priority_and_policy(
            thread_native_id(),
            ThreadPriority::Crossplatform(FIFO_PRIORITY.try_into().unwrap_or_default()),
            ThreadSchedulePolicy::Realtime(RealtimeThreadSchedulePolicy::Fifo),
        );
        if realtime.is_ok() {
            return ReadPriority::Realtime;
        }
    }
    #[cfg(windows)]
    let highest = ThreadPriority::Crossplatform(99u8.try_into().unwrap_or_default());
    #[cfg(not(windows))]
    let highest = ThreadPriority::Max;
    if thread_priority::set_current_thread_priority(highest).is_ok() {
        ReadPriority::High
    } else {
        ReadPriority::Normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priorities_round_trip_and_name_themselves() {
        for p in [
            ReadPriority::Normal,
            ReadPriority::High,
            ReadPriority::Realtime,
        ] {
            assert_eq!(ReadPriority::from_u8(p.to_u8()), p);
        }
        assert_eq!(ReadPriority::from_u8(9), ReadPriority::Normal);
        assert_eq!(ReadPriority::Realtime.as_str(), "realtime");
        assert_eq!(ReadPriority::High.as_str(), "high");
        assert_eq!(ReadPriority::Normal.as_str(), "normal");
    }

    #[test]
    fn raising_never_fails_loudly() {
        // On a thread of its own: whatever the system grants stays there.
        let got = std::thread::spawn(raise_current_thread).join().unwrap();
        assert!(matches!(
            got,
            ReadPriority::Normal | ReadPriority::High | ReadPriority::Realtime
        ));
    }
}
