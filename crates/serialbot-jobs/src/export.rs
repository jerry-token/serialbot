// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Saving a session's log to a file: a one-off export of what the log holds
//! now, or a live capture that keeps appending new entries.
//!
//! Formats:
//! - `raw`: received bytes exactly as they arrived (sent data and markers
//!   are left out), e.g. to diff a device's output or keep a binary dump.
//! - `hex`: one line per received or sent chunk, with the local date and
//!   time, the direction and every byte in hex: lossless, for binary
//!   protocols.
//! - `log`: one line per line of text, as the app's text view shows it,
//!   with the local date and time it started, the direction and the text.
//!   Received and sent bytes are put together into lines separately,
//!   however the port split them into chunks; `\r\n`, `\n` and a lone `\r`
//!   end a line. Text is decoded in the session's encoding (UTF-8, GBK,
//!   GB18030, Big5, `Shift_JIS`…) and written as UTF-8. Colors and other
//!   escape sequences are left out; other control characters are written
//!   as `\xNN`.
//! - `terminal`: like `log`, but each line is written as a terminal shows
//!   it, for shells (the app's TTY mode). Only `\n` or `\r\n` ends a
//!   received line (a sent one also ends at a lone `\r`, the Enter key);
//!   within it `\r`, backspace, erasing (`ESC[K`, `ESC[J`) and cursor
//!   moves left and right act as on a screen, so a shell's line editing
//!   leaves only the text it shows.
//!
//! In `log` and `terminal`, a line without an ending is written once no
//! data has come for about a second (and when the export or capture ends),
//! and a line longer than 4096 bytes is cut. Markers and notes of dropped
//! entries end the unfinished lines before them. A line that looks like
//! binary data (bytes that do not decode in the encoding, or control
//! characters text does not use) is written with every byte escaped (`\r`, `\n`, `\t`,
//! `\\`, `\xNN`) instead, so no byte is acted on or lost.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use encoding_rs::{DecoderResult, Encoding, UTF_8};
use serde::{Deserialize, Serialize};
use serialbot_core::{Cursor, Direction, Entry, EntryKind, Session};
use unicode_width::UnicodeWidthChar;

/// File format of an export or capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    /// Received bytes only, unchanged.
    Raw,
    /// One line per text line as the text view shows it, with timestamp
    /// and direction.
    Log,
    /// One line per text line as a terminal shows it, with timestamp and
    /// direction.
    Terminal,
    /// One line per chunk in hex, with timestamp and direction.
    Hex,
}

/// Payload read from the session per step.
const READ_BYTES: usize = 1024 * 1024;
/// How often a capture looks for new entries.
const CAPTURE_POLL: Duration = Duration::from_millis(100);
/// How long a capture waits for the rest of an unfinished line.
const LINE_IDLE: Duration = Duration::from_secs(1);
/// Longest line in a `log` file, in bytes of content; longer ones are cut.
pub const MAX_LINE: usize = 4096;

/// Formats microseconds since the Unix epoch as local
/// `YYYY-MM-DD HH:MM:SS.uuuuuu`, `utc_offset_min` minutes east of UTC.
pub fn format_timestamp(timestamp_us: u64, utc_offset_min: i32) -> String {
    let local_us = i128::from(timestamp_us) + i128::from(utc_offset_min) * 60_000_000;
    let micros = local_us.rem_euclid(1_000_000);
    let secs = local_us.div_euclid(1_000_000);
    let day_secs = secs.rem_euclid(86_400);
    let days = secs.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}.{micros:06}",
        day_secs / 3600,
        day_secs % 3600 / 60,
        day_secs % 60
    )
}

/// Days since 1970-01-01 to a proleptic Gregorian date (H. Hinnant).
fn civil_from_days(days: i128) -> (i128, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i128::from(m <= 2);
    // The values are in range by construction (1..=31, 1..=12).
    (
        y,
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

/// Escapes bytes for a `log` line: valid UTF-8 text is kept, controls and
/// invalid bytes become `\r`, `\n`, `\t`, `\\` or `\xNN`.
pub fn escape(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '\r' => out.push_str("\\r"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\\' => out.push_str("\\\\"),
                c if c.is_control() => {
                    // Controls are single bytes below 0x80 or C1 (two bytes).
                    let mut buf = [0u8; 4];
                    for b in c.encode_utf8(&mut buf).bytes() {
                        let _ = write!(out, "\\x{b:02x}");
                    }
                }
                c => out.push(c),
            }
        }
        for b in chunk.invalid() {
            let _ = write!(out, "\\x{b:02x}");
        }
    }
    out
}

/// One cell of a rendered line: the text drawn there, empty for the right
/// half of a wide character.
type Cell = String;

/// A line being drawn as a terminal would: its cells and the cursor.
#[derive(Debug, Default)]
struct Screen {
    cells: Vec<Cell>,
    col: usize,
}

impl Screen {
    /// Draws `text` of `width` columns at the cursor and moves past it.
    fn put(&mut self, text: String, width: usize) {
        if width == 0 {
            // A combining mark joins the character before it.
            match self.col.checked_sub(1).and_then(|i| self.cells.get_mut(i)) {
                Some(cell) => cell.push_str(&text),
                None => self.put(text, 1),
            }
            return;
        }
        if self.cells.len() < self.col + width {
            self.cells.resize(self.col + width, " ".to_string());
        }
        // Half of a wide character that is drawn over becomes a space.
        if self.cells[self.col].is_empty() && self.col > 0 {
            self.cells[self.col - 1] = " ".to_string();
        }
        if self
            .cells
            .get(self.col + width)
            .is_some_and(String::is_empty)
        {
            self.cells[self.col + width] = " ".to_string();
        }
        self.cells[self.col] = text;
        for cell in &mut self.cells[self.col + 1..self.col + width] {
            cell.clear();
        }
        self.col += width;
    }

    /// Erases from the cursor to the end of the line.
    fn erase_right(&mut self) {
        self.cells.truncate(self.col);
    }

    /// Erases from the start of the line to the cursor.
    fn erase_left(&mut self) {
        let end = (self.col + 1).min(self.cells.len());
        for cell in &mut self.cells[..end] {
            *cell = " ".to_string();
        }
    }

    /// Applies a CSI sequence with `params` and `final_byte`; ones that do
    /// not change the text on the line (colors, modes…) are ignored.
    fn csi(&mut self, params: &str, final_byte: char) {
        let first = params.split(';').next().unwrap_or("");
        let n = first.parse::<usize>().unwrap_or(0);
        let count = n.max(1);
        match final_byte {
            'K' | 'J' => match n {
                0 => self.erase_right(),
                1 => self.erase_left(),
                _ => self.cells.clear(),
            },
            'C' => self.col += count,
            'D' => self.col = self.col.saturating_sub(count),
            'G' => self.col = count - 1,
            _ => {}
        }
    }

    fn text(self) -> String {
        self.cells.concat()
    }
}

/// Whether a line's bytes look like binary data rather than text: bytes
/// that are not valid UTF-8, or control characters other than tab, line
/// endings, backspace, bell, escape and delete.
pub fn looks_binary(bytes: &[u8], encoding: &'static Encoding) -> bool {
    has_binary_controls(bytes)
        || tokens(bytes, encoding)
            .iter()
            .any(|t| matches!(t, Tok::Byte(_)))
}

/// The encoding named `label` (a WHATWG label such as `utf-8`, `gbk`,
/// `gb18030`, `big5` or `shift_jis`, case-insensitive) for decoding saved
/// text. UTF-16 and the "replacement" encoding are read as UTF-8, because
/// saved lines are found byte by byte.
pub fn text_encoding(label: &str) -> Result<&'static Encoding, String> {
    let encoding = Encoding::for_label(label.trim().as_bytes())
        .ok_or_else(|| format!("unknown encoding {label:?}"))?;
    Ok(if encoding.output_encoding() == encoding {
        encoding
    } else {
        UTF_8
    })
}

/// A decoded character, or a byte that does not decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    Char(char),
    Byte(u8),
}

/// Decodes `bytes` as `encoding`, keeping each byte that does not decode.
fn tokens(bytes: &[u8], encoding: &'static Encoding) -> Vec<Tok> {
    let mut toks = Vec::with_capacity(bytes.len());
    if encoding == UTF_8 {
        for chunk in bytes.utf8_chunks() {
            toks.extend(chunk.valid().chars().map(Tok::Char));
            toks.extend(chunk.invalid().iter().map(|&b| Tok::Byte(b)));
        }
        return toks;
    }
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut pos = 0;
    loop {
        let mut text = String::with_capacity((bytes.len() - pos) * 3 + 16);
        let (result, read) =
            decoder.decode_to_string_without_replacement(&bytes[pos..], &mut text, true);
        toks.extend(text.chars().map(Tok::Char));
        pos += read;
        match result {
            DecoderResult::InputEmpty => return toks,
            DecoderResult::OutputFull => {}
            DecoderResult::Malformed(bad, extra) => {
                // The bytes read after the bad ones come out next time.
                let end = pos - usize::from(extra);
                let start = end - usize::from(bad);
                toks.extend(bytes[start..end].iter().map(|&b| Tok::Byte(b)));
            }
        }
    }
}

/// Whether `bytes` hold control bytes that text does not use: below 0x20
/// other than tab, line endings, backspace, bell and escape. (A chunk can
/// end inside a character, so only these tell a chunk of binary data.)
fn has_binary_controls(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .any(|&b| b < 0x20 && !matches!(b, b'\t' | b'\r' | b'\n' | 0x08 | 0x07 | 0x1b))
}

/// Renders a line's bytes (without its ending), decoded as `encoding`,
/// for `log` or, with `terminal`, as a terminal shows them; see the module
/// documentation.
pub fn render_text(bytes: &[u8], encoding: &'static Encoding, terminal: bool) -> String {
    let toks = tokens(bytes, encoding);
    let mut screen = Screen::default();
    let mut i = 0;
    let next = |i: usize| match toks.get(i) {
        Some(Tok::Char(c)) => Some(*c),
        _ => None,
    };
    while let Some(&tok) = toks.get(i) {
        i += 1;
        let c = match tok {
            Tok::Byte(b) => {
                screen.put(format!("\\x{b:02x}"), 1);
                continue;
            }
            Tok::Char(c) => c,
        };
        match c {
            '\x1b' => match next(i) {
                Some('[') => {
                    i += 1;
                    let mut params = String::new();
                    while let Some(p) = next(i).filter(|p| ('\x20'..='\x3f').contains(p)) {
                        params.push(p);
                        i += 1;
                    }
                    if let Some(f) = next(i).filter(|f| ('\x40'..='\x7e').contains(f)) {
                        i += 1;
                        if terminal {
                            screen.csi(&params, f);
                        }
                    }
                }
                Some(']') => {
                    // An OSC string (a window title…) ends with BEL or ESC \.
                    i += 1;
                    while let Some(&t) = toks.get(i) {
                        i += 1;
                        match t {
                            Tok::Char('\x07') => break,
                            Tok::Char('\x1b') if next(i) == Some('\\') => {
                                i += 1;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
                Some(_) => {
                    // ESC, any intermediates, then one final character.
                    while next(i).is_some_and(|p| ('\x20'..='\x2f').contains(&p)) {
                        i += 1;
                    }
                    i += 1;
                }
                None => {}
            },
            '\r' if terminal => screen.col = 0,
            '\x08' if terminal => screen.col = screen.col.saturating_sub(1),
            '\x7f' if terminal => {
                screen.col = screen.col.saturating_sub(1);
                screen.erase_right();
            }
            '\x07' if terminal => {}
            '\t' => screen.put("\t".to_string(), 1),
            c if c.is_control() => {
                let mut buf = [0u8; 4];
                screen.put(escape(c.encode_utf8(&mut buf).as_bytes()), 1);
            }
            c => screen.put(c.to_string(), UnicodeWidthChar::width(c).unwrap_or(0)),
        }
    }
    screen.text()
}

/// A line being put together: when it started and its bytes so far.
#[derive(Debug)]
struct Partial {
    start_us: u64,
    bytes: Vec<u8>,
    /// Some of it came in a chunk that looks like binary data.
    binary: bool,
}

/// Turns log entries into the bytes of a file of one format. For `log` it
/// keeps the unfinished received and sent lines between calls.
#[derive(Debug)]
pub struct Writer {
    format: ExportFormat,
    encoding: &'static Encoding,
    utc_offset_min: i32,
    /// Unfinished lines: received, then sent.
    partial: [Option<Partial>; 2],
    /// The last received / sent line ended with a lone `\r`, so a `\n`
    /// right after it belongs to that ending.
    after_cr: [bool; 2],
}

/// Length of a line's content, without its `\n`, `\r\n` or `\r` ending.
fn content_len(line: &[u8]) -> usize {
    match line {
        [rest @ .., b'\r', b'\n'] | [rest @ .., b'\n' | b'\r'] => rest.len(),
        _ => line.len(),
    }
}

/// Splits `bytes` after each line ending: `\n` or `\r\n`, and with
/// `cr_ends` also a lone `\r`. The last piece may have no ending.
fn split_lines(bytes: &[u8], cr_ends: bool) -> Vec<&[u8]> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let end = match bytes[i] {
            b'\n' => Some(i),
            b'\r' if cr_ends => Some(if bytes.get(i + 1) == Some(&b'\n') {
                i + 1
            } else {
                i
            }),
            _ => None,
        };
        if let Some(end) = end {
            pieces.push(&bytes[start..=end]);
            start = end + 1;
            i = end;
        }
        i += 1;
    }
    if start < bytes.len() {
        pieces.push(&bytes[start..]);
    }
    pieces
}

/// Where to cut a line that is too long: at most `MAX_LINE` bytes, moved
/// back to the start of a character of `encoding` when one is split.
fn cut_at(line: &[u8], encoding: &'static Encoding) -> usize {
    if encoding != UTF_8 {
        // Characters are at most four bytes; the first cut that leaves the
        // head whole is the one. (A head that never decodes is cut as is.)
        return (MAX_LINE - 3..=MAX_LINE)
            .rev()
            .find(|&at| {
                encoding
                    .decode_without_bom_handling_and_without_replacement(&line[..at])
                    .is_some()
            })
            .unwrap_or(MAX_LINE);
    }
    let mut at = MAX_LINE;
    while at > MAX_LINE - 3 && line.get(at).is_some_and(|b| b & 0xc0 == 0x80) {
        at -= 1;
    }
    if line.get(at).is_some_and(|b| b & 0xc0 == 0x80) {
        MAX_LINE
    } else {
        at
    }
}

impl Writer {
    /// A writer for a new file of `format`, with local times
    /// `utc_offset_min` minutes east of UTC.
    pub fn new(format: ExportFormat, utc_offset_min: i32) -> Self {
        Self::with_encoding(format, UTF_8, utc_offset_min)
    }

    /// A writer whose text is decoded as `encoding` (see [`text_encoding`]).
    pub fn with_encoding(
        format: ExportFormat,
        encoding: &'static Encoding,
        utc_offset_min: i32,
    ) -> Self {
        Self {
            format,
            encoding,
            utc_offset_min,
            partial: [None, None],
            after_cr: [false; 2],
        }
    }

    /// Whether a line is waiting for more data (only in `log` and
    /// `terminal`).
    pub fn has_partial(&self) -> bool {
        self.partial.iter().any(Option::is_some)
    }

    fn line(&self, p: &Partial, dir: &str, out: &mut Vec<u8>) {
        let time = format_timestamp(p.start_us, self.utc_offset_min);
        let content = &p.bytes[..content_len(&p.bytes)];
        let text = if p.binary || looks_binary(content, self.encoding) {
            escape(&p.bytes)
        } else {
            render_text(
                content,
                self.encoding,
                self.format == ExportFormat::Terminal,
            )
        };
        let line = if text.is_empty() {
            format!("{time} {dir}\n")
        } else {
            format!("{time} {dir} {text}\n")
        };
        out.extend(line.into_bytes());
    }

    /// Bytes `entry` adds to the file. In `log` and `terminal`, finished
    /// lines only; the rest waits for more data or [`Writer::finish`].
    pub fn push(&mut self, entry: &Entry) -> Vec<u8> {
        let mut out = Vec::new();
        match (self.format, &entry.kind) {
            (
                ExportFormat::Raw,
                EntryKind::Data {
                    direction: Direction::Rx,
                    bytes,
                },
            ) => out.extend_from_slice(bytes),
            (ExportFormat::Raw, _) => {}
            (ExportFormat::Hex, EntryKind::Data { direction, bytes }) => {
                let time = format_timestamp(entry.timestamp_us, self.utc_offset_min);
                let dir = match direction {
                    Direction::Rx => "RX",
                    Direction::Tx => "TX",
                };
                // A long chunk is cut into lines of MAX_LINE bytes.
                for part in bytes.chunks(MAX_LINE) {
                    let mut line = format!("{time} {dir}");
                    for b in part {
                        let _ = write!(line, " {b:02X}");
                    }
                    line.push('\n');
                    out.extend(line.into_bytes());
                }
            }
            (ExportFormat::Log | ExportFormat::Terminal, EntryKind::Data { direction, bytes }) => {
                let (slot, dir) = match direction {
                    Direction::Rx => (0, "RX"),
                    Direction::Tx => (1, "TX"),
                };
                // A chunk of binary data is escaped whole, its \r and \n kept.
                let binary = has_binary_controls(bytes);
                // A lone \r ends a line in `log`, and a sent one in `terminal`.
                let cr_ends =
                    !binary && (self.format == ExportFormat::Log || *direction == Direction::Tx);
                let mut bytes: &[u8] = bytes;
                if self.after_cr[slot] && !binary && bytes.first() == Some(&b'\n') {
                    bytes = &bytes[1..];
                }
                if !bytes.is_empty() {
                    self.after_cr[slot] = false;
                }
                let mut current = self.partial[slot].take().unwrap_or(Partial {
                    start_us: entry.timestamp_us,
                    bytes: Vec::new(),
                    binary,
                });
                for piece in split_lines(bytes, cr_ends) {
                    current.bytes.extend_from_slice(piece);
                    current.binary |= binary;
                    while content_len(&current.bytes) > MAX_LINE {
                        let at = cut_at(&current.bytes, self.encoding);
                        let rest = current.bytes.split_off(at);
                        self.line(&current, dir, &mut out);
                        current = Partial {
                            start_us: entry.timestamp_us,
                            bytes: rest,
                            binary: current.binary,
                        };
                    }
                    if current.bytes.ends_with(b"\n") || (cr_ends && current.bytes.ends_with(b"\r"))
                    {
                        self.after_cr[slot] = current.bytes.ends_with(b"\r");
                        self.line(&current, dir, &mut out);
                        current = Partial {
                            start_us: entry.timestamp_us,
                            bytes: Vec::new(),
                            binary,
                        };
                    }
                }
                if !current.bytes.is_empty() {
                    self.partial[slot] = Some(current);
                }
            }
            (_, EntryKind::Marker { label }) => {
                out = self.finish();
                let time = format_timestamp(entry.timestamp_us, self.utc_offset_min);
                out.extend(format!("{time} -- {}\n", escape(label.as_bytes())).into_bytes());
            }
        }
        out
    }

    /// Bytes noting `missed` entries dropped from the log before they were
    /// saved (after the unfinished lines, which they would have continued).
    pub fn missed(&mut self, missed: u64) -> Vec<u8> {
        match self.format {
            ExportFormat::Raw => Vec::new(),
            ExportFormat::Log | ExportFormat::Terminal | ExportFormat::Hex => {
                let mut out = self.finish();
                out.extend(
                    format!("-- {missed} entries were dropped before they could be saved\n")
                        .into_bytes(),
                );
                out
            }
        }
    }

    /// Writes out the unfinished lines, oldest first (nothing in `raw`).
    pub fn finish(&mut self) -> Vec<u8> {
        let mut waiting: Vec<(Partial, &str)> = Vec::new();
        if let Some(p) = self.partial[0].take() {
            waiting.push((p, "RX"));
        }
        if let Some(p) = self.partial[1].take() {
            waiting.push((p, "TX"));
        }
        waiting.sort_by_key(|(p, _)| p.start_us);
        let mut out = Vec::new();
        for (p, dir) in waiting {
            self.line(&p, dir, &mut out);
        }
        out
    }
}

/// Appends entries from `cursor` to `out`; returns the next cursor and the
/// bytes written. Unfinished lines stay in `writer`.
fn copy_new(
    session: &Session,
    cursor: Cursor,
    out: &mut impl Write,
    writer: &mut Writer,
) -> Result<(Cursor, u64), String> {
    let mut cursor = cursor;
    let mut written = 0u64;
    loop {
        let chunk = session
            .read(cursor, READ_BYTES)
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        if chunk.missed > 0 {
            bytes.extend(writer.missed(chunk.missed));
        }
        for entry in &chunk.entries {
            bytes.extend(writer.push(entry));
        }
        out.write_all(&bytes).map_err(|e| e.to_string())?;
        written += bytes.len() as u64;
        let done = chunk.next == cursor || chunk.entries.is_empty();
        cursor = chunk.next;
        if done || cursor >= session.end() {
            return Ok((cursor, written));
        }
    }
}

/// Writes `bytes` to `out`; returns how many.
fn put(out: &mut impl Write, bytes: &[u8]) -> Result<u64, String> {
    out.write_all(bytes).map_err(|e| e.to_string())?;
    Ok(bytes.len() as u64)
}

fn create(path: &Path) -> Result<BufWriter<File>, String> {
    File::create(path)
        .map(BufWriter::new)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Result of an export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSummary {
    /// Bytes written to the file.
    pub bytes: u64,
}

/// Writes everything the session's log holds now to `path` (replacing it),
/// decoding text as `encoding` (see [`text_encoding`]).
pub fn export(
    session: &Session,
    path: &Path,
    format: ExportFormat,
    encoding: &str,
    utc_offset_min: i32,
) -> Result<ExportSummary, String> {
    let encoding = text_encoding(encoding)?;
    let mut out = create(path)?;
    let mut writer = Writer::with_encoding(format, encoding, utc_offset_min);
    let (_, mut bytes) = copy_new(session, Cursor(0), &mut out, &mut writer)?;
    bytes += put(&mut out, &writer.finish())?;
    out.flush().map_err(|e| e.to_string())?;
    Ok(ExportSummary { bytes })
}

/// State of a session's live capture.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStatus {
    /// Whether entries are still being saved.
    pub active: bool,
    /// The file being written.
    pub path: Option<String>,
    /// Bytes written so far.
    pub bytes: u64,
    /// Why the capture stopped early.
    pub error: Option<String>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Capture {
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<CaptureStatus>>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    fn stop_and_join(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // A panicked capture has nothing left to clean up.
            let _ = thread.join();
        }
    }
}

/// Live captures of all sessions.
#[derive(Default)]
pub struct Captures {
    jobs: Mutex<HashMap<u32, Capture>>,
}

impl std::fmt::Debug for Captures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Captures")
            .field("jobs", &lock(&self.jobs).len())
            .finish()
    }
}

impl Captures {
    /// Starts saving the session's log to `path` (replacing the file):
    /// everything already in the log, then new entries as they arrive,
    /// until stopped. It goes on while the port is closed and after it is
    /// reopened or reconnected (same session, same file); it ends by itself
    /// only once nothing else holds the session (it was removed). Text is
    /// decoded as `encoding` (see [`text_encoding`]). Replaces a previous
    /// capture.
    pub fn start(
        &self,
        id: u32,
        session: &Arc<Session>,
        path: &Path,
        format: ExportFormat,
        encoding: &str,
        utc_offset_min: i32,
    ) -> Result<CaptureStatus, String> {
        let encoding = text_encoding(encoding)?;
        self.stop(id);
        let mut out = create(path)?;
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(CaptureStatus {
            active: true,
            path: Some(path.display().to_string()),
            bytes: 0,
            error: None,
        }));
        let thread = {
            let stop = Arc::clone(&stop);
            let status = Arc::clone(&status);
            // Only a weak link: a session that is closed and reopened (or
            // reconnected) keeps its capture; one that is gone ends it.
            let session = Arc::downgrade(session);
            std::thread::spawn(move || {
                let mut cursor = Cursor(0);
                let mut writer = Writer::with_encoding(format, encoding, utc_offset_min);
                let mut last_data = Instant::now();
                let mut failed = false;
                loop {
                    let stopping = stop.load(Ordering::Relaxed);
                    let Some(session) = session.upgrade() else {
                        break;
                    };
                    let saved = copy_new(&session, cursor, &mut out, &mut writer);
                    drop(session);
                    let saved = saved.and_then(|(next, mut bytes)| {
                        if next != cursor {
                            last_data = Instant::now();
                        } else if writer.has_partial() && last_data.elapsed() >= LINE_IDLE {
                            // The rest of the line is not coming soon.
                            bytes += put(&mut out, &writer.finish())?;
                        }
                        out.flush().map_err(|e| e.to_string())?;
                        Ok((next, bytes))
                    });
                    match saved {
                        Ok((next, bytes)) => {
                            cursor = next;
                            lock(&status).bytes += bytes;
                        }
                        Err(e) => {
                            lock(&status).error = Some(e);
                            failed = true;
                            break;
                        }
                    }
                    // Save what arrived before a stop, then finish.
                    if stopping {
                        break;
                    }
                    std::thread::sleep(CAPTURE_POLL);
                }
                if !failed {
                    let rest = writer.finish();
                    match put(&mut out, &rest).and_then(|n| {
                        out.flush().map_err(|e| e.to_string())?;
                        Ok(n)
                    }) {
                        Ok(n) => lock(&status).bytes += n,
                        Err(e) => lock(&status).error = Some(e),
                    }
                }
                lock(&status).active = false;
            })
        };
        let snapshot = lock(&status).clone();
        lock(&self.jobs).insert(
            id,
            Capture {
                stop,
                status,
                thread: Some(thread),
            },
        );
        Ok(snapshot)
    }

    /// Stops the session's capture after saving what has arrived; the
    /// final status stays readable until the next start.
    pub fn stop(&self, id: u32) {
        let capture = lock(&self.jobs).remove(&id);
        if let Some(capture) = capture {
            let status = Arc::clone(&capture.status);
            capture.stop_and_join();
            // Keep the final numbers visible.
            let finished = lock(&status).clone();
            lock(&self.jobs).insert(
                id,
                Capture {
                    stop: Arc::new(AtomicBool::new(true)),
                    status: Arc::new(Mutex::new(finished)),
                    thread: None,
                },
            );
        }
    }

    /// State of the session's capture (inactive and empty if none).
    pub fn status(&self, id: u32) -> CaptureStatus {
        lock(&self.jobs)
            .get(&id)
            .map(|c| lock(&c.status).clone())
            .unwrap_or_default()
    }

    /// Stops the capture and forgets it (when the session is closed).
    pub fn remove(&self, id: u32) {
        let capture = lock(&self.jobs).remove(&id);
        if let Some(capture) = capture {
            capture.stop_and_join();
        }
    }

    /// Stops every capture (on app exit).
    pub fn stop_all(&self) {
        let jobs: Vec<Capture> = lock(&self.jobs).drain().map(|(_, c)| c).collect();
        for capture in jobs {
            capture.stop_and_join();
        }
    }
}

#[cfg(test)]
mod tests {
    use serialbot_core::transport::mock::{self, MockDevice};
    use serialbot_core::{ManualClock, SessionId, SessionOptions, SessionState};

    use super::*;
    use crate::test_dir::TempDir;

    /// 2026-11-18 10:13:38.123456 UTC.
    const T0: u64 = 1_794_996_818_123_456;

    fn session() -> (Arc<Session>, MockDevice, Arc<ManualClock>) {
        let (connection, device) = mock::connection("mock0", Duration::from_millis(5));
        let clock = Arc::new(ManualClock::new(T0));
        let session = Session::start(
            SessionId(1),
            connection,
            Arc::clone(&clock) as Arc<dyn serialbot_core::Clock>,
            SessionOptions::default(),
        )
        .unwrap();
        (Arc::new(session), device, clock)
    }

    fn wait_until(check: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !check() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn timestamps_are_local_with_microseconds() {
        assert_eq!(format_timestamp(T0, 0), "2026-11-18 10:13:38.123456");
        assert_eq!(format_timestamp(T0, 480), "2026-11-18 18:13:38.123456");
        assert_eq!(format_timestamp(T0, -660), "2026-11-17 23:13:38.123456");
        assert_eq!(format_timestamp(0, 0), "1970-01-01 00:00:00.000000");
        assert_eq!(format_timestamp(0, -60), "1969-12-31 23:00:00.000000");
        // A leap day.
        assert_eq!(
            format_timestamp(1_709_164_800_000_000, 0),
            "2024-02-29 00:00:00.000000"
        );
    }

    #[test]
    fn escaping_is_lossless_and_readable() {
        assert_eq!(escape(b"OK\r\n"), "OK\\r\\n");
        assert_eq!(escape("温度 23\tC".as_bytes()), "温度 23\\tC");
        assert_eq!(escape(b"\x1b[32mA\\"), "\\x1b[32mA\\\\");
        assert_eq!(escape(&[0xff, 0x41, 0x00]), "\\xffA\\x00");
        assert_eq!(escape("\u{85}".as_bytes()), "\\xc2\\x85");
    }

    #[test]
    fn exports_raw_and_log_formats() {
        let (s, device, clock) = session();
        s.mark("reset");
        clock.advance(1_000);
        s.write(b"AT\r\n").unwrap();
        device.send(b"OK\r\n\xff");
        wait_until(|| s.end() == Cursor(3));
        let dir = TempDir::new("export");

        let raw = dir.0.join("out.bin");
        let summary = export(&s, &raw, ExportFormat::Raw, "utf-8", 0).unwrap();
        assert_eq!(std::fs::read(&raw).unwrap(), b"OK\r\n\xff");
        assert_eq!(summary.bytes, 5);

        let log = dir.0.join("out.log");
        export(&s, &log, ExportFormat::Log, "utf-8", 480).unwrap();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "2026-11-18 18:13:38.123456 -- reset\n\
             2026-11-18 18:13:38.124456 TX AT\n\
             2026-11-18 18:13:38.124456 RX OK\n\
             2026-11-18 18:13:38.124456 RX \\xff\n"
        );
        let hex = dir.0.join("out.txt");
        export(&s, &hex, ExportFormat::Hex, "utf-8", 480).unwrap();
        assert_eq!(
            std::fs::read_to_string(&hex).unwrap(),
            "2026-11-18 18:13:38.123456 -- reset\n\
             2026-11-18 18:13:38.124456 TX 41 54 0D 0A\n\
             2026-11-18 18:13:38.124456 RX 4F 4B 0D 0A FF\n"
        );
        assert!(
            export(
                &s,
                &dir.0.join("missing/dir/x.log"),
                ExportFormat::Log,
                "utf-8",
                0
            )
            .unwrap_err()
            .contains("cannot write")
        );
    }

    #[test]
    fn exports_large_logs_in_steps() {
        let (s, device, _clock) = session();
        let chunk = vec![b'x'; 300 * 1024];
        for _ in 0..5 {
            device.send(&chunk);
        }
        wait_until(|| {
            s.read(Cursor(0), usize::MAX)
                .unwrap()
                .entries
                .iter()
                .map(|e| match &e.kind {
                    EntryKind::Data { bytes, .. } => bytes.len(),
                    EntryKind::Marker { .. } => 0,
                })
                .sum::<usize>()
                == 5 * chunk.len()
        });
        let dir = TempDir::new("export-large");
        let path = dir.0.join("big.bin");
        assert_eq!(
            export(&s, &path, ExportFormat::Raw, "utf-8", 0)
                .unwrap()
                .bytes,
            5 * 300 * 1024
        );
    }

    #[test]
    fn captures_history_then_new_data_until_stopped() {
        let (s, device, _clock) = session();
        device.send(b"before\n");
        wait_until(|| s.end() == Cursor(1));
        let dir = TempDir::new("capture");
        let path = dir.0.join("live.bin");
        let captures = Captures::default();
        assert_eq!(captures.status(1), CaptureStatus::default());
        let started = captures
            .start(1, &s, &path, ExportFormat::Raw, "utf-8", 0)
            .unwrap();
        assert!(started.active);
        assert_eq!(
            started.path.as_deref(),
            Some(path.display().to_string().as_str())
        );
        device.send(b"after\n");
        wait_until(|| captures.status(1).bytes == 13);
        captures.stop(1);
        let done = captures.status(1);
        assert!(!done.active);
        assert_eq!(done.bytes, 13, "the final numbers stay visible");
        assert_eq!(std::fs::read(&path).unwrap(), b"before\nafter\n");
        device.send(b"ignored\n");
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(std::fs::read(&path).unwrap(), b"before\nafter\n");
        captures.remove(1);
        assert_eq!(captures.status(1), CaptureStatus::default());
    }

    #[test]
    fn capture_outlives_a_lost_port_and_ends_with_the_session() {
        let (s, device, _clock) = session();
        let dir = TempDir::new("capture-end");
        let captures = Captures::default();
        captures
            .start(1, &s, &dir.0.join("a.log"), ExportFormat::Log, "utf-8", 0)
            .unwrap();
        device.send(b"last\n");
        device.disconnect();
        wait_until(|| s.state() != SessionState::Open);
        std::thread::sleep(CAPTURE_POLL * 3);
        assert!(captures.status(1).active, "a lost port may come back");
        // Once nothing holds the session any more, the capture ends.
        drop(s);
        wait_until(|| !captures.status(1).active);
        let text = std::fs::read_to_string(dir.0.join("a.log")).unwrap();
        assert!(text.contains("RX last\n"), "{text}");
        let (s, _device, _clock) = session();
        assert!(
            captures
                .start(
                    1,
                    &s,
                    &dir.0.join("no/such/dir.log"),
                    ExportFormat::Log,
                    "utf-8",
                    0
                )
                .unwrap_err()
                .contains("cannot write")
        );
        assert!(format!("{captures:?}").contains("Captures"));
        captures.stop_all();
    }

    #[test]
    fn capture_continues_when_the_port_is_closed_and_reopened() {
        use serialbot_core::SessionManager;
        use serialbot_core::transport::serial::SerialConfig;

        let devices: Arc<Mutex<Vec<MockDevice>>> = Arc::default();
        let opened = Arc::clone(&devices);
        let manager = SessionManager::new(
            Box::new(move |config: &SerialConfig| {
                let (connection, device) = mock::connection(&config.path, Duration::from_millis(5));
                lock(&opened).push(device);
                Ok(connection)
            }),
            Arc::new(serialbot_core::SystemClock),
            SessionOptions::default(),
        );
        let config = SerialConfig::new("mock0", 115_200);
        let id = manager.open(&config, None).unwrap().id();
        let dir = TempDir::new("capture-reopen");
        let path = dir.0.join("live.bin");
        let captures = Captures::default();
        captures
            .start(
                1,
                &manager.get(id).unwrap(),
                &path,
                ExportFormat::Raw,
                "utf-8",
                0,
            )
            .unwrap();
        lock(&devices)[0].send(b"one ");
        wait_until(|| captures.status(1).bytes >= 4);

        manager.release(id).unwrap();
        std::thread::sleep(CAPTURE_POLL * 3);
        assert!(
            captures.status(1).active,
            "closing the port keeps the capture"
        );
        manager.reopen(id, &config).unwrap();
        lock(&devices)[1].send(b"two");
        wait_until(|| captures.status(1).bytes >= 7);
        captures.stop(1);
        assert_eq!(std::fs::read(&path).unwrap(), b"one two");
        manager.close_all();
    }

    #[test]
    fn dropped_entries_are_noted_in_logs() {
        let (s, device, _clock) = session();
        let options = SessionOptions {
            log_capacity: 200,
            ..SessionOptions::default()
        };
        let (connection, small_device) = mock::connection("mock1", Duration::from_millis(5));
        let small = Session::start(
            SessionId(2),
            connection,
            Arc::new(ManualClock::new(T0)),
            options,
        )
        .unwrap();
        for i in 0..20 {
            small_device.send(format!("line {i:02}\n").as_bytes());
            std::thread::sleep(Duration::from_millis(2));
        }
        wait_until(|| small.end().0 >= 5);
        let dir = TempDir::new("missed");
        let path = dir.0.join("m.log");
        export(&small, &path, ExportFormat::Log, "utf-8", 0).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("-- "), "{text}");
        assert!(text.contains("entries were dropped"));
        assert!(Writer::new(ExportFormat::Raw, 0).missed(3).is_empty());
        drop((s, device));
    }

    fn data(t: u64, direction: Direction, bytes: &[u8]) -> Entry {
        Entry {
            seq: 0,
            timestamp_us: t,
            kind: EntryKind::Data {
                direction,
                bytes: bytes.to_vec().into(),
            },
            actor: serialbot_core::Actor::User,
        }
    }

    fn render_text_t(bytes: &[u8]) -> String {
        render_text(bytes, UTF_8, true)
    }

    fn text(out: Vec<u8>) -> String {
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn log_lines_follow_the_devices_lines_not_its_chunks() {
        let mut w = Writer::new(ExportFormat::Log, 0);
        assert_eq!(text(w.push(&data(T0, Direction::Rx, b"boot: he"))), "");
        assert!(w.has_partial());
        assert_eq!(
            text(w.push(&data(T0 + 10, Direction::Rx, b"llo\r\nver 1.\xe6\xb8"))),
            "2026-11-18 10:13:38.123456 RX boot: hello\n",
            "a line keeps the time of its first byte"
        );
        // A character split across chunks is put back together.
        assert_eq!(
            text(w.push(&data(
                T0 + 20,
                Direction::Rx,
                b"\xa9\r\n\r\nok\n\tx\x1b\r\n"
            ))),
            "2026-11-18 10:13:38.123466 RX ver 1.温\n\
             2026-11-18 10:13:38.123476 RX\n\
             2026-11-18 10:13:38.123476 RX ok\n\
             2026-11-18 10:13:38.123476 RX \tx\n"
        );
        assert!(!w.has_partial());
        // A lone \r ends a line, as in the text view.
        assert_eq!(
            text(w.push(&data(T0, Direction::Rx, b"50%\r100%\n"))),
            "2026-11-18 10:13:38.123456 RX 50%\n2026-11-18 10:13:38.123456 RX 100%\n"
        );
        // In a terminal it goes back to the start: the line shows what is left.
        let mut t = Writer::new(ExportFormat::Terminal, 0);
        assert_eq!(
            text(t.push(&data(T0, Direction::Rx, b"50%\r100%\n"))),
            "2026-11-18 10:13:38.123456 RX 100%\n"
        );
    }

    #[test]
    fn sent_and_received_lines_are_kept_apart() {
        let mut w = Writer::new(ExportFormat::Log, 0);
        assert_eq!(text(w.push(&data(T0, Direction::Rx, b"tem"))), "");
        assert_eq!(text(w.push(&data(T0 + 1, Direction::Tx, b"AT"))), "");
        assert_eq!(
            text(w.push(&data(T0 + 2, Direction::Rx, b"p=23\n"))),
            "2026-11-18 10:13:38.123456 RX temp=23\n"
        );
        assert_eq!(
            text(w.push(&data(T0 + 3, Direction::Tx, b"\r\n"))),
            "2026-11-18 10:13:38.123457 TX AT\n"
        );
        // Unfinished lines come out oldest first.
        w.push(&data(T0 + 9, Direction::Rx, b"b"));
        w.push(&data(T0 + 8, Direction::Tx, b"a"));
        assert_eq!(
            text(w.finish()),
            "2026-11-18 10:13:38.123464 TX a\n2026-11-18 10:13:38.123465 RX b\n"
        );
        assert_eq!(text(w.finish()), "");
    }

    #[test]
    fn markers_and_dropped_entries_end_unfinished_lines() {
        let mut w = Writer::new(ExportFormat::Log, 0);
        w.push(&data(T0, Direction::Rx, b"half"));
        let marker = Entry {
            seq: 1,
            timestamp_us: T0 + 1,
            kind: EntryKind::Marker {
                label: "reset".into(),
            },
            actor: serialbot_core::Actor::User,
        };
        assert_eq!(
            text(w.push(&marker)),
            "2026-11-18 10:13:38.123456 RX half\n2026-11-18 10:13:38.123457 -- reset\n"
        );
        w.push(&data(T0, Direction::Rx, b"cut"));
        assert_eq!(
            text(w.missed(2)),
            "2026-11-18 10:13:38.123456 RX cut\n\
             -- 2 entries were dropped before they could be saved\n"
        );
    }

    #[test]
    fn long_lines_are_cut_at_a_character() {
        let mut w = Writer::new(ExportFormat::Log, 0);
        // Exactly MAX_LINE bytes of content and an ending: one line.
        let mut line = vec![b'a'; MAX_LINE];
        line.extend(b"\r\n");
        let out = text(w.push(&data(T0, Direction::Rx, &line)));
        assert_eq!(out.lines().count(), 1);
        // One byte more, ending in a three-byte character that would be split.
        let mut long = vec![b'b'; MAX_LINE - 2];
        long.extend("温".as_bytes());
        long.extend(b"cd\n");
        let out = text(w.push(&data(T0, Direction::Rx, &long)));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2, "{out}");
        assert!(lines[0].ends_with(&format!(" RX {}", "b".repeat(MAX_LINE - 2))));
        assert!(lines[1].ends_with(" RX 温cd"));
        // A flood without line endings comes out in pieces as it arrives.
        let out = text(w.push(&data(T0, Direction::Rx, &vec![b'x'; 3 * MAX_LINE + 5])));
        assert_eq!(out.lines().count(), 3);
        assert!(w.has_partial());
        assert_eq!(
            cut_at(&[0x80; MAX_LINE + 1], UTF_8),
            MAX_LINE,
            "no character start"
        );
    }

    #[test]
    fn capture_writes_an_unfinished_line_after_a_quiet_second() {
        let (s, device, _clock) = session();
        let dir = TempDir::new("capture-idle");
        let path = dir.0.join("live.log");
        let captures = Captures::default();
        captures
            .start(1, &s, &path, ExportFormat::Log, "utf-8", 0)
            .unwrap();
        device.send(b"login: ");
        wait_until(|| s.end() == Cursor(1));
        std::thread::sleep(CAPTURE_POLL * 3);
        assert_eq!(captures.status(1).bytes, 0, "the line may go on");
        wait_until(|| captures.status(1).bytes > 0);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with(" RX login: \n"), "{text}");
        // Stopping writes out what is left.
        device.send(b"root");
        wait_until(|| s.end() == Cursor(2));
        captures.stop(1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with(" RX root\n"), "{text}");
    }

    #[test]
    fn log_lines_show_what_a_terminal_shows() {
        // `ls` with colors (#179).
        assert_eq!(
            render_text_t(b"\x1b[1;34mbin\x1b[0m   \x1b[1;36minit\x1b[0m"),
            "bin   init"
        );
        // A shell redrawing its input line while a message arrives.
        let mut line = b"/c u\r/ #  cd /c usr/".to_vec();
        for _ in 0..11 {
            line.extend(b"\x1b[J\x08");
        }
        line.extend(b"\x1b[JcdP2P-DEVICE-FOUND");
        assert_eq!(render_text_t(&line), "/ # cdP2P-DEVICE-FOUND");
        // Tab completion: a bell, then the rest of the word.
        assert_eq!(
            render_text_t(b"/bin # ./ot\x07\r/bin # ./ota\x1b[Jd\x07"),
            "/bin # ./otad"
        );
        // Erasing to the start, cursor moves, a window title, a charset switch.
        assert_eq!(render_text_t(b"abcdef\x1b[3D\x1b[1KX"), "   Xef");
        assert_eq!(render_text_t(b"ab\x1b[2Kcd"), "  cd");
        assert_eq!(render_text_t(b"a\x1b[3Cb\x1b[2Gc"), "ac  b");
        assert_eq!(
            render_text_t(b"\x1b]0;title\x07x\x1b]2;t\x1b\\y\x1b(Bz"),
            "xyz"
        );
        assert_eq!(render_text_t(b"ab\x1b["), "ab", "a cut-off sequence");
        assert_eq!(render_text_t(b"\x1b"), "");
        // Wide characters and combining marks.
        assert_eq!(render_text_t("温度\x08\x08X".as_bytes()), "温X ");
        assert_eq!(render_text_t("温度\x08\x08\x08X".as_bytes()), " X度");
        assert_eq!(render_text_t("e\u{301}!".as_bytes()), "e\u{301}!");
        assert_eq!(render_text_t("\u{301}a".as_bytes()), "\u{301}a");
        // What a terminal does not show is still written.
        assert_eq!(render_text_t(b"a\x00\xff\\b"), "a\\x00\\xff\\b");
        assert_eq!(render_text_t("\u{85}".as_bytes()), "\\xc2\\x85");
        assert_eq!(render_text_t(b"lsx\x7f"), "ls");
    }

    #[test]
    fn keys_typed_in_a_terminal_make_sent_lines() {
        let mut w = Writer::new(ExportFormat::Terminal, 0);
        let mut out = String::new();
        // One key per write, as in TTY mode; Enter sends a lone \r.
        for (i, key) in ["l", "s", "x", "\x7f", "\r", "\n", "pwd\r\n", "\x1b[A\r"]
            .iter()
            .enumerate()
        {
            out += &text(w.push(&data(T0 + i as u64, Direction::Tx, key.as_bytes())));
        }
        assert_eq!(
            out,
            "2026-11-18 10:13:38.123456 TX ls\n\
             2026-11-18 10:13:38.123462 TX pwd\n\
             2026-11-18 10:13:38.123463 TX\n",
            "the \\n after a \\r belongs to it"
        );
        // Received data still ends lines at \n only.
        assert_eq!(text(w.push(&data(T0, Direction::Rx, b"50%\r"))), "");
        assert_eq!(
            split_lines(b"a\rb\r\nc\n", true),
            [&b"a\r"[..], b"b\r\n", b"c\n"]
        );
        assert_eq!(split_lines(b"a\rb", false), [&b"a\rb"[..]]);
    }

    #[test]
    fn log_keeps_every_line_of_a_device_that_ends_lines_with_cr() {
        let mut w = Writer::new(ExportFormat::Log, 0);
        let mut out = text(w.push(&data(T0, Direction::Rx, b"23.5\r24.1\r")));
        // A \r\n split across chunks is one ending.
        out += &text(w.push(&data(T0 + 1, Direction::Rx, b"24.3\r")));
        out += &text(w.push(&data(T0 + 2, Direction::Rx, b"\n\x1b[32mok\x1b[0m\x08!\n")));
        assert_eq!(
            out,
            "2026-11-18 10:13:38.123456 RX 23.5\n\
             2026-11-18 10:13:38.123456 RX 24.1\n\
             2026-11-18 10:13:38.123457 RX 24.3\n\
             2026-11-18 10:13:38.123458 RX ok\\x08!\n",
            "colors are left out, a backspace is shown, not acted on"
        );
        assert_eq!(
            render_text(b"a\rb\x07\x7f", UTF_8, false),
            "a\\rb\\x07\\x7f"
        );
    }

    #[test]
    fn binary_lines_are_escaped_not_acted_on() {
        // A Modbus frame with a CR, a backspace and an ESC byte in it.
        let frame = b"\x01\x03\x04\x00\x0d\x08\x2a\x5b\x1b\n";
        assert!(looks_binary(frame, UTF_8));
        assert!(looks_binary(b"\xff abc", UTF_8));
        assert!(!looks_binary(
            b"\x1b[1;34mbin\x1b[0m\t\x07\x08\x7f\r\n",
            UTF_8
        ));
        for format in [ExportFormat::Log, ExportFormat::Terminal] {
            let mut w = Writer::new(format, 0);
            // A text line that ends with \r, then the frame: its \n is kept.
            let mut out = text(w.push(&data(T0, Direction::Tx, b"go\r")));
            out += &text(w.push(&data(T0, Direction::Tx, b"\nx")));
            out += &text(w.finish());
            assert!(
                out.ends_with(" TX go\n2026-11-18 10:13:38.123456 TX x\n"),
                "{out}"
            );
            assert_eq!(
                text(w.push(&data(T0, Direction::Rx, b"ok\r"))),
                if format == ExportFormat::Log {
                    "2026-11-18 10:13:38.123456 RX ok\n"
                } else {
                    ""
                },
            );
            w.finish();
            let mut out = text(w.push(&data(T0, Direction::Rx, frame)));
            out += &text(w.push(&data(T0 + 1, Direction::Rx, b"\x08\n")));
            out += &text(w.finish());
            // The backspace after it is text: a terminal acts on it.
            let last = if format == ExportFormat::Log {
                " \\x08"
            } else {
                ""
            };
            assert_eq!(
                out,
                format!(
                    "2026-11-18 10:13:38.123456 RX \\x01\\x03\\x04\\x00\\r\\x08*[\\x1b\\n\n\
                     2026-11-18 10:13:38.123457 RX{last}\n"
                ),
                "{format:?}"
            );
        }
        // A text line with a binary chunk at its end is escaped whole.
        let mut w = Writer::new(ExportFormat::Log, 0);
        w.push(&data(T0, Direction::Rx, b"id="));
        assert_eq!(
            text(w.push(&data(T0, Direction::Rx, b"\x00\x01\n"))),
            "2026-11-18 10:13:38.123456 RX id=\\x00\\x01\\n\n"
        );
    }

    #[test]
    fn hex_has_every_byte_with_time_and_direction() {
        let mut w = Writer::new(ExportFormat::Hex, 480);
        assert_eq!(
            text(w.push(&data(T0, Direction::Tx, b"\x01\x03\x00\x00"))),
            "2026-11-18 18:13:38.123456 TX 01 03 00 00\n"
        );
        assert_eq!(
            text(w.push(&data(T0 + 1, Direction::Rx, b"\x0d\x0a\xff"))),
            "2026-11-18 18:13:38.123457 RX 0D 0A FF\n"
        );
        assert!(!w.has_partial());
        assert_eq!(text(w.finish()), "");
        assert!(text(w.missed(1)).contains("1 entries were dropped"));
        let long = text(w.push(&data(T0, Direction::Rx, &vec![0xab; MAX_LINE + 1])));
        let lines: Vec<&str> = long.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with(" RX AB"));
    }

    #[test]
    fn formats_have_lowercase_names() {
        for (name, format) in [
            ("raw", ExportFormat::Raw),
            ("log", ExportFormat::Log),
            ("terminal", ExportFormat::Terminal),
            ("hex", ExportFormat::Hex),
        ] {
            let json = format!("\"{name}\"");
            assert_eq!(serde_json::from_str::<ExportFormat>(&json).unwrap(), format);
            assert_eq!(serde_json::to_string(&format).unwrap(), json);
        }
    }

    /// "温度: 23" in GBK.
    const GBK_LINE: &[u8] = b"\xce\xc2\xb6\xc8: 23";

    #[test]
    fn text_is_decoded_in_the_sessions_encoding() {
        let gbk = text_encoding("GBK").unwrap();
        assert_eq!(text_encoding(" gb2312 ").unwrap(), gbk);
        assert_eq!(text_encoding("gb18030").unwrap().name(), "gb18030");
        assert_eq!(
            text_encoding("utf-16le").unwrap(),
            UTF_8,
            "found byte by byte"
        );
        assert!(
            text_encoding("klingon")
                .unwrap_err()
                .contains("unknown encoding")
        );
        for format in [ExportFormat::Log, ExportFormat::Terminal] {
            let mut w = Writer::with_encoding(format, gbk, 0);
            // A character split across chunks, with colors.
            let mut out = text(w.push(&data(T0, Direction::Rx, b"\x1b[32m\xce\xc2\xb6")));
            out += &text(w.push(&data(T0 + 1, Direction::Rx, b"\xc8: 23\x1b[0m\r\n")));
            assert_eq!(
                out, "2026-11-18 10:13:38.123456 RX 温度: 23\n",
                "{format:?}"
            );
        }
        // A terminal erases a wide character with two backspaces.
        assert_eq!(render_text(b"\xce\xc2\xb6\xc8\x08\x08X", gbk, true), "温X ");
        assert_eq!(render_text(GBK_LINE, gbk, false), "温度: 23");
        assert_eq!(
            render_text(b"\xa4\xa4", text_encoding("big5").unwrap(), false),
            "中"
        );
        assert_eq!(
            render_text(b"\x83\x41", text_encoding("shift_jis").unwrap(), false),
            "ア"
        );
        let euc_jp = text_encoding("euc-jp").unwrap();
        assert_eq!(render_text(b"\xa5\xc6", euc_jp, false), "テ");
        let euc_kr = text_encoding("euc-kr").unwrap();
        assert_eq!(render_text(b"\xc7\xd1", euc_kr, false), "한");
        // Read as UTF-8, the same bytes are not text.
        assert!(looks_binary(GBK_LINE, UTF_8));
        assert!(!looks_binary(GBK_LINE, gbk));
    }

    #[test]
    fn bytes_that_do_not_decode_are_kept() {
        let gbk = text_encoding("gbk").unwrap();
        assert_eq!(
            tokens(b"\xce\xc2\xff\x41", gbk),
            [Tok::Char('温'), Tok::Byte(0xff), Tok::Char('A')]
        );
        // GB18030 reads past a bad byte; what it read comes out after it.
        assert_eq!(
            tokens(b"\x81\x30\x81\x41", text_encoding("gb18030").unwrap()),
            [Tok::Byte(0x81), Tok::Char('0'), Tok::Char('丄')]
        );
        let mut w = Writer::with_encoding(ExportFormat::Log, gbk, 0);
        assert_eq!(
            text(w.push(&data(T0, Direction::Rx, b"\xce\xc2\xff\n"))),
            "2026-11-18 10:13:38.123456 RX \\xce\\xc2\\xff\\n\n",
            "a line with a byte that does not decode is escaped whole"
        );
    }

    #[test]
    fn long_lines_are_cut_at_a_character_of_the_encoding() {
        let gbk = text_encoding("gbk").unwrap();
        let mut line = vec![b'a'; MAX_LINE - 1];
        line.extend(b"\xce\xc2\xb6\xc8\n");
        assert_eq!(cut_at(&line, gbk), MAX_LINE - 1);
        let mut w = Writer::with_encoding(ExportFormat::Log, gbk, 0);
        let out = text(w.push(&data(T0, Direction::Rx, &line)));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2, "{out}");
        assert!(lines[1].ends_with(" RX 温度"), "{out}");
        // Bytes that never decode are cut where they are.
        assert_eq!(cut_at(&[0xff; MAX_LINE + 1], gbk), MAX_LINE);
    }

    #[test]
    fn exports_and_captures_take_an_encoding() {
        let (s, device, _clock) = session();
        device.send(b"\xce\xc2\xb6\xc8: 23\r\n");
        wait_until(|| s.end() == Cursor(1));
        let dir = TempDir::new("export-gbk");
        let path = dir.0.join("gbk.log");
        export(&s, &path, ExportFormat::Log, "gbk", 0).unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .ends_with(" RX 温度: 23\n")
        );
        assert!(
            export(&s, &path, ExportFormat::Log, "klingon", 0)
                .unwrap_err()
                .contains("unknown encoding")
        );
        let captures = Captures::default();
        let live = dir.0.join("live.log");
        assert!(
            captures
                .start(1, &s, &live, ExportFormat::Log, "nope", 0)
                .is_err()
        );
        captures
            .start(1, &s, &live, ExportFormat::Log, "gbk", 0)
            .unwrap();
        wait_until(|| captures.status(1).bytes > 0);
        captures.stop(1);
        assert!(
            std::fs::read_to_string(&live)
                .unwrap()
                .ends_with(" RX 温度: 23\n")
        );
    }
}
