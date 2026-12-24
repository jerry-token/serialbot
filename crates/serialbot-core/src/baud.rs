// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Finding out a device's baud rate by listening to it.
//!
//! [`detect`] listens at one common rate after another and judges what
//! arrives: at the right rate it is readable text (ASCII, UTF-8 or GBK) or
//! valid Modbus RTU frames, at a wrong one it is noise. Nothing is ever
//! sent, so a device that only answers questions stays silent and cannot be
//! detected. It never decides for the user either: it reports what it
//! heard, and whoever asked picks the rate.
//!
//! Only the baud rate is tried; data bits, parity and stop bits stay as the
//! port has them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The rates tried after the current one, most common first.
pub const RATES: &[u32] = &[
    115_200, 9600, 921_600, 57_600, 38_400, 19_200, 460_800, 230_400, 1_500_000, 2_000_000,
    1_000_000, 74_880, 4800, 2400, 1200, 500_000, 250_000, 3_000_000,
];

/// How long [`detect`] listens in total unless told otherwise.
pub const DEFAULT_LIMIT: Duration = Duration::from_secs(30);

/// At most this many guesses are reported.
const MAX_GUESSES: usize = 3;
/// A sample this long is judged at once.
const ENOUGH: usize = 256;
/// Readable text shorter than this is only a possibility: at rates close to
/// the right one, noise can be readable for a dozen bytes.
const SURE_BYTES: usize = 24;
/// Characters shown of what was heard.
const PREVIEW_CHARS: usize = 80;

/// How long to listen. The defaults suit real devices; tests shorten them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// The whole search ends after this long.
    pub limit: Duration,
    /// Bytes arriving this soon after a rate change are ignored: the
    /// adapter may have received them at the old rate.
    pub settle: Duration,
    /// How long to stay at a rate where nothing convincing arrives.
    pub dwell: Duration,
    /// How long to stay at a rate that looks right but has sent too little
    /// to be sure.
    pub promising: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            limit: DEFAULT_LIMIT,
            settle: Duration::from_millis(60),
            dwell: Duration::from_millis(1200),
            promising: Duration::from_secs(3),
        }
    }
}

/// A line whose baud rate can be changed while listening.
pub trait Line {
    /// Why listening failed.
    type Error;
    /// Changes the rate and forgets everything received so far. `false`
    /// when the port cannot do this rate, which is then skipped.
    fn set_rate(&mut self, baud_rate: u32) -> Result<bool, Self::Error>;
    /// Bytes received since the last call, waiting up to `wait` for some.
    fn listen(&mut self, wait: Duration) -> Result<Vec<u8>, Self::Error>;
}

/// Where a running search is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// The rate being listened at.
    pub baud_rate: u32,
    /// Bytes received so far, at all rates.
    pub heard: usize,
}

/// One rate that made sense of what the device sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guess {
    /// The rate.
    pub baud_rate: u32,
    /// Whether it is all but certain: enough data, nearly all of it
    /// readable. Otherwise it is only a possibility.
    pub sure: bool,
    /// Share of the data that made sense, 0 to 100.
    pub score: u8,
    /// The start of what was received at this rate: text, or hex bytes for
    /// Modbus frames.
    pub sample: String,
}

/// What a search found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The rates that made sense, best first; empty if none did.
    pub guesses: Vec<Guess>,
    /// Bytes received in total. With no guesses, 0 means the device was
    /// silent, and more means that every rate gave noise.
    pub heard: usize,
    /// Whether the search was cancelled.
    pub cancelled: bool,
}

impl Report {
    /// The rate that is all but certain, if there is one.
    pub fn sure(&self) -> Option<&Guess> {
        self.guesses.first().filter(|g| g.sure)
    }
}

/// Listens to `line` at `current` and then at each of [`RATES`] until one is
/// all but certain, every rate has been judged, `timing.limit` is over or
/// `cancel` is set. `progress` is called whenever the rate changes.
///
/// Rates at which nothing arrived are tried again while time remains, so a
/// device that sends now and then, or only at boot, can still be caught.
/// The line is left at the last rate tried; the caller restores it.
pub fn detect<L: Line>(
    line: &mut L,
    current: u32,
    timing: &Timing,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Report, L::Error> {
    struct Trial {
        baud_rate: u32,
        bytes: Vec<u8>,
        /// Visits at which nothing arrived although the device was heard
        /// at other rates.
        silent: u8,
        done: bool,
    }
    let mut trials: Vec<Trial> = std::iter::once(&current)
        .chain(RATES.iter().filter(|r| **r != current))
        .map(|&baud_rate| Trial {
            baud_rate,
            bytes: Vec::new(),
            silent: 0,
            done: false,
        })
        .collect();
    let started = Instant::now();
    let mut heard = 0;
    let mut cancelled = false;
    let stop = || cancel.load(Ordering::SeqCst);
    'search: while trials.iter().any(|t| !t.done) {
        for trial in trials.iter_mut().filter(|t| !t.done) {
            cancelled = stop();
            if cancelled || started.elapsed() >= timing.limit {
                break 'search;
            }
            if !line.set_rate(trial.baud_rate)? {
                trial.done = true;
                continue;
            }
            progress(Progress {
                baud_rate: trial.baud_rate,
                heard,
            });
            let arrived = Instant::now();
            while arrived.elapsed() < timing.settle {
                line.listen(timing.settle.saturating_sub(arrived.elapsed()))?;
            }
            let before = trial.bytes.len();
            loop {
                let stay = if judge(&trial.bytes).is_some() {
                    timing.promising
                } else {
                    timing.dwell
                };
                let left = stay.saturating_sub(arrived.elapsed());
                if left.is_zero() || stop() {
                    break;
                }
                // Short waits, so a cancel is noticed soon.
                let new = line.listen(left.min(Duration::from_millis(50)))?;
                heard += new.len();
                trial.bytes.extend(new);
                if trial.bytes.len() >= ENOUGH || judge(&trial.bytes).is_some_and(|v| v.sure) {
                    break;
                }
            }
            if judge(&trial.bytes).is_some_and(|v| v.sure) {
                break 'search;
            }
            trial.silent += u8::from(trial.bytes.len() == before && heard > 0);
            trial.done = trial.bytes.len() >= 32 || trial.silent >= 2;
        }
    }
    let mut guesses: Vec<Guess> = trials
        .iter()
        .filter_map(|t| {
            judge(&t.bytes).map(|v| Guess {
                baud_rate: t.baud_rate,
                sure: v.sure,
                score: v.score,
                sample: v.sample,
            })
        })
        .collect();
    // Stable: among equals the more common rate stays first.
    guesses.sort_by_key(|g| std::cmp::Reverse((g.sure, g.score)));
    guesses.truncate(MAX_GUESSES);
    Ok(Report {
        guesses,
        heard,
        cancelled: cancelled || stop(),
    })
}

/// How well a sample makes sense.
struct Verdict {
    sure: bool,
    score: u8,
    sample: String,
}

/// Judges `bytes` as text and as Modbus RTU; `None` when it is neither.
fn judge(bytes: &[u8]) -> Option<Verdict> {
    let modbus = modbus_frames(bytes);
    if modbus.count >= 2 {
        return Some(Verdict {
            sure: true,
            score: 100,
            sample: hex_preview(&bytes[modbus.first..]),
        });
    }
    // The first bytes after a rate change may be cut in the middle, so the
    // sample is also judged without its first quarter.
    let whole = Text::of(bytes);
    let rest = Text::of(&bytes[bytes.len() / 4..]);
    let text = if rest.readable() > whole.readable() {
        rest
    } else {
        whole
    };
    if text.sure() || text.possible() {
        return Some(Verdict {
            sure: text.sure(),
            score: percent(text.good, text.total),
            sample: text_preview(bytes),
        });
    }
    (modbus.count == 1).then(|| Verdict {
        sure: false,
        score: 50,
        sample: hex_preview(&bytes[modbus.first..]),
    })
}

/// A sample seen as text.
struct Text {
    /// Bytes in all.
    total: usize,
    /// Bytes that belong to readable characters.
    good: usize,
    /// Bytes of letters, digits, spaces and Chinese characters; real text
    /// has many, noise that happens to be printable has few.
    wordy: usize,
    /// Different byte values.
    distinct: usize,
    /// Whether there is a line end. Output has one sooner or later.
    lines: bool,
    /// Bytes that are digits or spaces. Noise can be all letters and even
    /// keep the line ends when the rate is only some 8% off (230400 read at
    /// 250000), but hardly any digits and spaces survive that.
    digits_and_spaces: usize,
}

impl Text {
    fn of(bytes: &[u8]) -> Self {
        let mut seen = [false; 256];
        let (mut good, mut wordy) = (0, 0);
        let mut rest = bytes;
        while let Some((&first, tail)) = rest.split_first() {
            seen[usize::from(first)] = true;
            let wide = wide_char(rest);
            let len = wide.max(1);
            if wide > 0 {
                good += len;
                wordy += len;
            } else if matches!(first, b' '..=b'~' | b'\r' | b'\n' | b'\t' | 0x1b) {
                good += 1;
                wordy += usize::from(first.is_ascii_alphanumeric() || first == b' ');
            }
            rest = if wide > 0 { &rest[len..] } else { tail };
        }
        let has = |any: &[u8]| any.iter().any(|c| seen[usize::from(*c)]);
        Self {
            total: bytes.len(),
            good,
            wordy,
            distinct: seen.iter().filter(|s| **s).count(),
            lines: has(b"\r\n"),
            digits_and_spaces: bytes
                .iter()
                .filter(|b| b.is_ascii_digit() || **b == b' ')
                .count(),
        }
    }

    fn readable(&self) -> u8 {
        percent(self.good, self.total)
    }

    fn sure(&self) -> bool {
        // A short sample must be readable throughout.
        let clean = self.good == self.total || (self.total >= 48 && self.readable() >= 97);
        self.total >= SURE_BYTES
            && clean
            && self.lines
            && percent(self.digits_and_spaces, self.total) >= 5
            && self.distinct >= 5
            && percent(self.wordy, self.total) >= 50
    }

    fn possible(&self) -> bool {
        self.total >= 6
            && self.readable() >= 80
            && self.distinct >= 4
            && percent(self.wordy, self.total) >= 40
    }
}

/// Bytes of the multi-byte UTF-8 character, or of the run of GB2312 Chinese
/// characters, at the start of `bytes`; 0 if there is none.
fn wide_char(bytes: &[u8]) -> usize {
    // The GB2312 characters in everyday use, two or more in a row: full GBK
    // covers so many byte pairs, and single pairs are so common in noise,
    // that wrong rates would pass.
    let pair = |b: &[u8]| matches!(b, [0xA3 | 0xB0..=0xD7, 0xA1..=0xFE, ..]);
    let run = bytes.chunks(2).take_while(|b| pair(b)).count();
    if run >= 2 {
        return run * 2;
    }
    for len in 2..=4 {
        if let Some(Ok(s)) = bytes.get(..len).map(std::str::from_utf8)
            && s.chars().count() == 1
        {
            return len;
        }
    }
    0
}

struct Frames {
    count: usize,
    /// Where the first one starts.
    first: usize,
}

/// Modbus RTU frames in `bytes`, by address, function code, length and CRC.
fn modbus_frames(bytes: &[u8]) -> Frames {
    let mut frames = Frames { count: 0, first: 0 };
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        let len = modbus_lengths(rest)
            .into_iter()
            .flatten()
            .find(|&len| len <= rest.len() && crc_holds(&rest[..len]));
        if let Some(len) = len {
            if frames.count == 0 {
                frames.first = at;
            }
            frames.count += 1;
            at += len;
        } else {
            at += 1;
        }
    }
    frames
}

/// The lengths a request and a response starting with `head` would have;
/// `None` where it cannot be one. Going by the CRC alone, noise passes now
/// and then.
fn modbus_lengths(head: &[u8]) -> [Option<usize>; 2] {
    let &[1..=247, function, count, ..] = head else {
        return [None; 2];
    };
    match function {
        // Reads: a fixed request; the response counts its bytes.
        1..=4 => [Some(8), (count > 0).then(|| 5 + usize::from(count))],
        // Single writes are echoed.
        5 | 6 => [Some(8), None],
        // Multiple writes: the request counts its bytes.
        15 | 16 => [Some(8), head.get(6).map(|n| 9 + usize::from(*n))],
        // Exceptions, with codes 1 to 11.
        0x81..=0x90 if matches!(count, 1..=11) => [Some(5), None],
        _ => [None; 2],
    }
}

/// Whether the last two bytes of `frame` are the CRC-16/Modbus of the rest.
fn crc_holds(frame: &[u8]) -> bool {
    let crc = frame.iter().fold(0xFFFF_u16, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte), |crc, _| {
            (crc >> 1) ^ if crc & 1 == 1 { 0xA001 } else { 0 }
        })
    });
    // Over the frame with its own CRC, the remainder is zero.
    crc == 0
}

fn percent(part: usize, whole: usize) -> u8 {
    u8::try_from(part * 100 / whole.max(1)).unwrap_or(100)
}

/// The start of `bytes` as text: UTF-8, or GBK when that reads better.
/// Line ends become spaces, color codes go, and other bytes show as `·`.
fn text_preview(bytes: &[u8]) -> String {
    let utf8 = String::from_utf8_lossy(bytes);
    let gbk = encoding_rs::GBK.decode_without_bom_handling(bytes).0;
    let broken = |s: &str| s.matches('\u{FFFD}').count();
    let text = if broken(&gbk) < broken(&utf8) {
        gbk
    } else {
        utf8
    };
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {
                if chars.next_if_eq(&'[').is_some() {
                    while chars.next().is_some_and(|c| !c.is_ascii_alphabetic()) {}
                }
            }
            c if c.is_whitespace() => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c if c.is_control() || c == '\u{FFFD}' => out.push('·'),
            c => out.push(c),
        }
        if out.chars().count() >= PREVIEW_CHARS {
            break;
        }
    }
    out.trim_end().to_owned()
}

fn hex_preview(bytes: &[u8]) -> String {
    let shown: Vec<String> = bytes
        .iter()
        .take(PREVIEW_CHARS / 3)
        .map(|b| format!("{b:02X}"))
        .collect();
    shown.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::mock::uart_received;

    const QUICK: Timing = Timing {
        limit: Duration::from_secs(20),
        settle: Duration::ZERO,
        dwell: Duration::from_millis(3),
        promising: Duration::from_millis(6),
    };

    /// A device sending `says` over and over at `rate`; `None` is silent.
    struct Device {
        rate: u32,
        says: Option<Vec<u8>>,
        listening: u32,
        /// The adapter refuses faster rates.
        fastest: u32,
        tried: Vec<u32>,
    }

    impl Device {
        fn new(rate: u32, says: &[u8]) -> Self {
            Self {
                rate,
                says: Some(says.to_vec()),
                listening: 0,
                fastest: u32::MAX,
                tried: Vec::new(),
            }
        }
    }

    impl Line for Device {
        type Error = String;
        fn set_rate(&mut self, baud_rate: u32) -> Result<bool, String> {
            if baud_rate > self.fastest {
                return Ok(false);
            }
            self.listening = baud_rate;
            self.tried.push(baud_rate);
            Ok(true)
        }
        fn listen(&mut self, wait: Duration) -> Result<Vec<u8>, String> {
            if let Some(says) = &self.says {
                return Ok(uart_received(says, self.rate, self.listening));
            }
            std::thread::sleep(wait);
            Ok(Vec::new())
        }
    }

    fn find(device: &mut Device, current: u32) -> Report {
        let go = AtomicBool::new(false);
        detect(device, current, &QUICK, &go, &mut |_| {}).unwrap()
    }

    fn modbus() -> Vec<u8> {
        // Read two registers of slave 1, and its answer.
        vec![
            0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B, 0x01, 0x03, 0x04, 0x00, 0xEA, 0x01,
            0xA2, 0x1B, 0xF4,
        ]
    }

    fn talk() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            (
                "zephyr",
                b"[00:00:01.012,000] <inf> sensor: temp=24.31 hum=51.8\r\n".to_vec(),
            ),
            (
                "esp-idf",
                b"\x1b[0;32mI (326) cpu_start: Pro cpu up.\x1b[0m\r\n".to_vec(),
            ),
            (
                "nmea",
                b"$GPGGA,081200.00,0117.2010,N,10350.8456,E,1,09,0.9*5A\r\n".to_vec(),
            ),
            ("numbers", b"1023,512,88\r\n998,514,90\r\n".to_vec()),
            ("prompt", b"\r\nroot@board:~# ".to_vec()),
            ("utf-8", "温度: 24.3 湿度: 51% 启动完成\r\n".into()),
            (
                "gbk",
                encoding_rs::GBK
                    .encode("温度: 24.3 湿度: 51% 启动完成\r\n")
                    .0
                    .into_owned(),
            ),
            ("modbus", modbus()),
        ]
    }

    #[test]
    fn every_common_rate_is_found_for_every_kind_of_output() {
        for (kind, says) in talk() {
            for &rate in RATES {
                // Wherever the search starts, the answer is the same.
                for start in [115_200, 9600, 12_345] {
                    let mut device = Device::new(rate, &says);
                    let report = find(&mut device, start);
                    let first = report.guesses.first().map(|g| (g.baud_rate, g.sure));
                    assert_eq!(
                        first,
                        Some((rate, true)),
                        "{kind} at {rate} from {start}: {report:?}"
                    );
                }
            }
        }
    }

    /// Lines with varied words and numbers, as a device logs over time.
    fn varied() -> Vec<(&'static str, Vec<u8>)> {
        const WORDS: &[&str] = &[
            "wifi",
            "adc",
            "connected",
            "error",
            "0x3ffb",
            "timeout",
            "OK",
            "rssi=-67",
            "main",
            "state:",
            "[W]",
            "retry",
            "3.30V",
            "heap",
            "task",
            "温度",
            "电机",
            "启动",
            "tx",
            "ACK",
        ];
        let mut seed = 1u32;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n
        };
        (0..24)
            .map(|line| {
                let words: Vec<String> = (0..3 + next(6))
                    .map(|_| match next(3) {
                        0 => next(10_000).to_string(),
                        _ => WORDS[next(WORDS.len())].to_owned(),
                    })
                    .collect();
                let text = words.join(" ") + "\r\n";
                if line % 4 == 0 {
                    ("varied gbk", encoding_rs::GBK.encode(&text).0.into_owned())
                } else {
                    ("varied", text.into_bytes())
                }
            })
            .collect()
    }

    #[test]
    fn a_wrong_rate_never_looks_certain() {
        // The noise depends only on how the two rates relate, so each
        // relation is tried once.
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        for &rate in RATES {
            for &read_at in RATES.iter().filter(|r| **r != rate) {
                let same = |&(a, b): &(u32, u32)| {
                    u64::from(a) * u64::from(read_at) == u64::from(b) * u64::from(rate)
                };
                if !pairs.iter().any(same) {
                    pairs.push((rate, read_at));
                }
            }
        }
        let mut wrong = Vec::new();
        for (kind, says) in talk().into_iter().chain(varied()) {
            assert!(
                judge(&says.repeat(6)).is_some_and(|v| v.sure),
                "{kind} read right"
            );
            for &(rate, read_at) in &pairs {
                let noise = uart_received(&says.repeat(4), rate, read_at);
                let certain = (SURE_BYTES / 2..=noise.len().min(ENOUGH))
                    .step_by(3)
                    .find(|&end| judge(&noise[..end]).is_some_and(|v| v.sure));
                if let Some(end) = certain {
                    let text = text_preview(&noise[..end]);
                    wrong.push(format!(
                        "{kind} sent at {rate}, read at {read_at}: {text:?}"
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn an_unusual_current_rate_is_tried_first() {
        let mut device = Device::new(12_345, b"boot ok, waiting\r\n");
        let report = find(&mut device, 12_345);
        assert_eq!(report.sure().map(|g| g.baud_rate), Some(12_345));
        assert_eq!(device.tried, [12_345]);
        assert_eq!(
            report.guesses[0].sample,
            "boot ok, waiting boot ok, waiting"
        );
    }

    #[test]
    fn a_silent_device_is_tried_until_the_time_is_up() {
        let mut device = Device {
            says: None,
            ..Device::new(0, b"")
        };
        // Every rate, and then again: cancelled in the second round, as how
        // many rates fit into a fixed time depends on the machine.
        let go = AtomicBool::new(false);
        let mut seen = Vec::new();
        let report = detect(&mut device, 9600, &QUICK, &go, &mut |p| {
            seen.push(p);
            go.store(seen.len() > RATES.len(), Ordering::SeqCst);
        })
        .unwrap();
        assert!(report.cancelled && report.guesses.is_empty() && report.heard == 0);
        assert_eq!(seen[RATES.len()].baud_rate, 9600);
        // Left alone, it ends when the time is up.
        let timing = Timing {
            limit: Duration::from_millis(50),
            ..QUICK
        };
        let go = AtomicBool::new(false);
        let report = detect(&mut device, 9600, &timing, &go, &mut |_| {}).unwrap();
        assert_eq!(report, Report::default());
        assert_eq!(
            seen[0],
            Progress {
                baud_rate: 9600,
                heard: 0
            }
        );
    }

    #[test]
    fn noise_at_every_rate_gives_no_guess_and_ends_early() {
        // Bytes no rate makes sense of (a binary stream).
        let noise: Vec<u8> = (0..200u32)
            .map(|i| (i * 149 + i * i * 7).to_le_bytes()[0] | 0x80)
            .collect();
        let mut device = Device::new(115_200, &noise);
        let started = Instant::now();
        let report = find(&mut device, 115_200);
        assert_eq!(report.sure(), None, "{report:?}");
        assert!(report.heard > 0);
        assert!(started.elapsed() < QUICK.limit, "each rate is judged once");
    }

    #[test]
    fn rates_the_adapter_refuses_are_skipped() {
        let mut device = Device::new(74_880, b"ets Jan  8 2013,rst cause:1\r\n");
        device.fastest = 230_400;
        let report = find(&mut device, 9600);
        assert_eq!(report.sure().map(|g| g.baud_rate), Some(74_880));
        assert!(device.tried.iter().all(|r| *r <= 230_400));
        device.fastest = 0;
        assert_eq!(find(&mut device, 9600), Report::default());
    }

    #[test]
    fn a_cancelled_search_stops_and_says_so() {
        let mut device = Device {
            says: None,
            ..Device::new(0, b"")
        };
        let cancel = AtomicBool::new(false);
        let mut changes = 0;
        let report = detect(&mut device, 9600, &QUICK, &cancel, &mut |_| {
            changes += 1;
            cancel.store(changes == 3, Ordering::SeqCst);
        })
        .unwrap();
        assert!(report.cancelled);
        assert_eq!(device.tried.len(), 3);
    }

    #[test]
    fn a_failing_line_ends_the_search() {
        struct Gone;
        impl Line for Gone {
            type Error = &'static str;
            fn set_rate(&mut self, _: u32) -> Result<bool, Self::Error> {
                Ok(true)
            }
            fn listen(&mut self, _: Duration) -> Result<Vec<u8>, Self::Error> {
                Err("gone")
            }
        }
        let go = AtomicBool::new(false);
        let timing = Timing {
            settle: Duration::from_millis(1),
            ..QUICK
        };
        assert_eq!(
            detect(&mut Gone, 9600, &timing, &go, &mut |_| {}),
            Err("gone")
        );
    }

    #[test]
    fn little_or_dull_data_is_at_most_a_possibility() {
        assert!(judge(b"").is_none());
        assert!(judge(b"ok\r\n").is_none());
        assert!(
            judge(&[b'U'; 60]).is_none(),
            "one repeated byte says nothing"
        );
        let short = judge(b"ready\r\n").unwrap();
        assert!(!short.sure);
        let one_frame = judge(&modbus()[..8]).unwrap();
        assert!(!one_frame.sure);
        assert_eq!(one_frame.sample, "01 03 00 00 00 02 C4 0B");
        // Letters without a line end can be noise of a rate close by.
        assert!(!judge(b"qprsLuqrLxx yyxLuqtLyp qprsLuq").unwrap().sure);
        // Writes, their echoes and exceptions count as Modbus too.
        for frame in [
            &[0x01, 0x06, 0x00, 0x0A, 0x00, 0x08, 0xA8, 0x0E][..],
            &[0x01, 0x83, 0x02, 0xC0, 0xF1][..],
            &[
                0x01, 0x10, 0x00, 0x01, 0x00, 0x01, 0x02, 0x00, 0x0A, 0x27, 0x86,
            ][..],
        ] {
            assert_eq!(modbus_frames(&frame.repeat(2)).count, 2, "{frame:02X?}");
        }
        // Text with a cut first character is still certain.
        let mut cut = vec![0xF0, 0x82];
        cut.extend_from_slice(b"temp=24.31 hum=51.8 bat=3.30 ok\r\n");
        assert!(judge(&cut).unwrap().sure);
    }

    #[test]
    fn previews_are_short_plain_text() {
        assert_eq!(
            text_preview(b"\x1b[0;32mI (1) ok\x1b[0m\r\n\r\nnext\x01"),
            "I (1) ok next·"
        );
        assert_eq!(text_preview(&encoding_rs::GBK.encode("温度").0), "温度");
        assert_eq!(text_preview(&[b'x'; 500]).len(), PREVIEW_CHARS);
    }
}
