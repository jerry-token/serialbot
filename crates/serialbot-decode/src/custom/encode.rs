// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Building frames: the same description that decodes a protocol puts a
//! frame together from field values, with the length and the checksum
//! worked out.
//!
//! What a value may be, as text:
//!
//! - a number: `12`, `-3`, `0x1F`, `0b101`; for a field with `scale` or
//!   `add`, a decimal number is the value shown (23.1 for 23.1 °C) and a
//!   `0x` number is the raw one;
//! - one of the field's named `values` (`Read temperature`);
//! - for an array (`count`), numbers separated by spaces or commas;
//! - for `bytes`, hex (`01 02 FF`); for `ascii`, text, with `\r`, `\n`,
//!   `\t`, `\0`, `\\` and `\xNN`.
//!
//! Left empty, a number is 0 and bytes or text are empty, except for
//! fields SerialBot fills in ([`Fill`]): the length field, and a field
//! that gives a later field's `len` or `count`.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{Check, Counts, Custom, FieldDef, Framing, Len, MAX_FRAME, Ty};
use crate::Lang;

/// One input of a form for building a frame.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormField {
    /// The field's name, the key of its value in [`Custom::encode`].
    pub name: String,
    /// What it takes.
    pub kind: FormKind,
    /// Named values to pick from (raw value, name).
    pub values: Vec<(i64, String)>,
    /// Shown after the input (`°C`).
    pub unit: Option<String>,
    /// Filled in by SerialBot when left empty.
    pub fill: Option<Fill>,
    /// Only used when these earlier fields hold one of these values.
    pub when: Vec<(String, Vec<i64>)>,
    /// Several numbers (`count`).
    pub array: bool,
}

/// The kind of input a field takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FormKind {
    /// A whole number (also bit fields).
    Integer,
    /// A number with a fraction (floats, scaled fields).
    Decimal,
    /// Hex bytes.
    Bytes,
    /// Text.
    Text,
}

/// Why a field may be left empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "of")]
pub enum Fill {
    /// The frame's length field.
    Length,
    /// The number of items or bytes of the named later field.
    CountOf(String),
}

/// An earlier integer field, for `when`, `len`, `count` and bit fields.
#[derive(Clone, Copy)]
struct Placed {
    value: i64,
    at: usize,
    size: usize,
    big: bool,
    given: bool,
}

impl Custom {
    /// The inputs of a form for building this protocol's frames, in order.
    #[must_use]
    pub fn form(&self) -> Vec<FormField> {
        let length_field = self.length_field();
        self.fields
            .iter()
            .map(|def| {
                let fill = if length_field.as_deref() == Some(def.name.as_str()) {
                    Some(Fill::Length)
                } else {
                    self.fields
                        .iter()
                        .find(|later| {
                            [&later.len, &later.count]
                                .into_iter()
                                .any(|l| matches!(l, Some(Len::Field(n)) if *n == def.name))
                        })
                        .map(|later| Fill::CountOf(later.name.clone()))
                };
                let kind = match def.ty {
                    Ty::Bytes => FormKind::Bytes,
                    Ty::Ascii => FormKind::Text,
                    Ty::Float { .. } => FormKind::Decimal,
                    Ty::Int { .. } if def.scale.is_some() || def.add.is_some() => FormKind::Decimal,
                    Ty::Int { .. } | Ty::Bits => FormKind::Integer,
                };
                FormField {
                    name: def.name.clone(),
                    kind,
                    values: def.values.clone(),
                    unit: def.unit.clone(),
                    fill,
                    when: def.when.clone(),
                    array: def.count.is_some(),
                }
            })
            .collect()
    }

    /// The field that sits where `frame.length` is, if one does: an
    /// integer of the length's size, after fixed-size fields only.
    fn length_field(&self) -> Option<String> {
        let Framing::Length { at, size, .. } = self.framing else {
            return None;
        };
        let mut pos = self.header.len();
        for def in &self.fields {
            if !def.when.is_empty() || def.count.is_some() {
                return None;
            }
            let width = match def.ty {
                Ty::Int { size, .. } | Ty::Float { size, .. } => size,
                Ty::Bits => continue,
                Ty::Bytes | Ty::Ascii => match def.len {
                    Some(Len::Fixed(n)) => n,
                    _ => return None,
                },
            };
            if pos == at {
                return (width == size && matches!(def.ty, Ty::Int { .. }))
                    .then(|| def.name.clone());
            }
            if pos > at {
                return None;
            }
            pos += width;
        }
        None
    }

    /// Puts a frame together from `values` (field name to text, see the
    /// module docs): header, fields in order (those whose `when` does not
    /// hold are left out), the length and the checksum worked out, the end
    /// bytes. A fixed-size frame is padded with zeros up to its size.
    ///
    /// # Errors
    /// A value that is not valid for its field or does not fit, a value for
    /// a field the protocol does not have, or a frame larger than the
    /// protocol allows; the message names the field, in `lang`.
    pub fn encode(&self, values: &BTreeMap<String, String>, lang: Lang) -> Result<Vec<u8>, String> {
        let t = |en: String, zh: String| match lang {
            Lang::En => en,
            Lang::Zh => zh,
        };
        if let Some(name) = values
            .keys()
            .find(|k| !self.fields.iter().any(|f| f.name == **k))
        {
            return Err(t(
                format!("there is no field \"{name}\""),
                format!("没有名为 \"{name}\" 的字段"),
            ));
        }
        let mut b = Builder {
            out: self.header.clone(),
            placed: BTreeMap::new(),
            length_field: self.length_field(),
        };
        for def in &self.fields {
            let applies = def.when.iter().all(|(name, wanted)| {
                b.placed
                    .get(name.as_str())
                    .is_some_and(|p| wanted.contains(&p.value))
            });
            if !applies {
                continue;
            }
            // Text keeps its spaces; everything else is read trimmed.
            let given = values.get(&def.name).map_or("", String::as_str);
            let text = if def.ty == Ty::Ascii {
                given
            } else {
                given.trim()
            };
            let fail = |why: String, zh: String| {
                t(
                    format!("field \"{}\": {why}", def.name),
                    format!("字段 \"{}\"：{zh}", def.name),
                )
            };
            match def.ty {
                Ty::Bits => b.bits(def, text, &fail)?,
                Ty::Bytes | Ty::Ascii => b.text(def, text, &fail)?,
                Ty::Int { size, signed, big } => b.ints(def, text, (size, signed, big), &fail)?,
                Ty::Float { size, big } => b.floats(def, text, (size, big), &fail)?,
            }
        }
        self.finish(b.out, lang)
    }

    /// Pads, writes the length, appends checksum and end.
    fn finish(&self, mut out: Vec<u8>, lang: Lang) -> Result<Vec<u8>, String> {
        let check_len = self.check_len();
        let tail = check_len + self.end.len();
        if let Framing::Size(size) = self.framing {
            let body = size.saturating_sub(tail);
            if out.len() > body {
                return Err(match lang {
                    Lang::En => format!(
                        "{} bytes, more than the frame size {size}",
                        out.len() + tail
                    ),
                    Lang::Zh => format!("{} 个字节，超过了帧长 {size}", out.len() + tail),
                });
            }
            out.resize(body, 0);
        }
        let total = out.len() + tail;
        if total > MAX_FRAME {
            return Err(match lang {
                Lang::En => format!("{total} bytes, more than {MAX_FRAME}"),
                Lang::Zh => format!("{total} 个字节，超过了 {MAX_FRAME}"),
            });
        }
        if let Framing::Length {
            at,
            size,
            big,
            counts,
            add,
        } = self.framing
        {
            let base = match counts {
                Counts::All => 0,
                Counts::Rest => at + size,
                Counts::Body => at + size + tail,
            };
            let value = i64::try_from(total).unwrap_or(i64::MAX)
                - i64::try_from(base).unwrap_or(i64::MAX)
                - add;
            if out.len() < at + size || !fits(value, size, false) {
                return Err(match lang {
                    Lang::En => format!("the length {value} does not fit its field"),
                    Lang::Zh => format!("长度 {value} 放不进长度字段"),
                });
            }
            write_uint(&mut out[at..at + size], value.cast_unsigned(), big);
        }
        if let Some(Check { from, big, .. }) = self.checksum {
            let check = self
                .checksum
                .map_or(0, |c| c.compute(out.get(from..).unwrap_or(&[])));
            let start = out.len();
            out.resize(start + check_len, 0);
            write_uint(&mut out[start..], check, big);
        }
        out.extend_from_slice(&self.end);
        Ok(out)
    }
}

type Problem = (String, String);

/// A frame being put together, with the integer fields placed so far.
struct Builder<'a> {
    out: Vec<u8>,
    placed: BTreeMap<&'a str, Placed>,
    length_field: Option<String>,
}

type Fail<'f> = &'f dyn Fn(String, String) -> String;

impl<'a> Builder<'a> {
    /// Sets bits of an earlier field.
    fn bits(&mut self, def: &'a FieldDef, text: &str, fail: Fail<'_>) -> Result<(), String> {
        let Some(parent_name) = def.of.as_deref() else {
            return Ok(());
        };
        let Some(parent) = self.placed.get(parent_name).copied() else {
            return Ok(());
        };
        if text.is_empty() {
            return Ok(());
        }
        let (a, b) = def.bits.unwrap_or((0, 0));
        let width = b - a + 1;
        let v = integer(def, text).map_err(|e| fail(e.0, e.1))?;
        let max = if width >= 63 {
            i64::MAX
        } else {
            (1i64 << width) - 1
        };
        if !(0..=max).contains(&v) {
            return Err(fail(
                format!("{v} does not fit in {width} bits"),
                format!("{v} 超出 {width} 位的范围"),
            ));
        }
        let mask = max.cast_unsigned() << a;
        let raw = (parent.value.cast_unsigned() & !mask) | (v.cast_unsigned() << a);
        write_uint(
            &mut self.out[parent.at..parent.at + parent.size],
            raw,
            parent.big,
        );
        if let Some(p) = self.placed.get_mut(parent_name) {
            p.value = raw.cast_signed();
        }
        Ok(())
    }

    /// Appends `bytes` (hex) or `ascii` (text) and fills in their length.
    fn text(&mut self, def: &'a FieldDef, text: &str, fail: Fail<'_>) -> Result<(), String> {
        let bytes = if def.ty == Ty::Bytes {
            hex(text).map_err(|e| fail(e.0, e.1))?
        } else {
            unescape(text)
        };
        let n = bytes.len();
        match &def.len {
            Some(Len::Fixed(want)) if *want != n => {
                return Err(fail(
                    format!("{n} bytes, the protocol says {want}"),
                    format!("{n} 个字节，协议规定为 {want} 个"),
                ));
            }
            Some(Len::Field(count)) => self.set_count(count, n, fail)?,
            _ => {}
        }
        self.out.extend_from_slice(&bytes);
        Ok(())
    }

    /// Appends one whole number, or several for an array.
    fn ints(
        &mut self,
        def: &'a FieldDef,
        text: &str,
        (size, signed, big): (usize, bool, bool),
        fail: Fail<'_>,
    ) -> Result<(), String> {
        let mut items = numbers_of(def, text, |s| integer(def, s)).map_err(|e| fail(e.0, e.1))?;
        if def.count.is_none() && items.is_empty() {
            items.push(0);
        }
        self.check_count(def, items.len(), fail)?;
        if let Some(v) = items.iter().find(|v| !fits(**v, size, signed)) {
            return Err(fail(
                format!("{v} does not fit in {size} bytes"),
                format!("{v} 超出 {size} 个字节的范围"),
            ));
        }
        if def.count.is_none() {
            let given = !text.is_empty() && self.length_field.as_deref() != Some(def.name.as_str());
            self.placed.insert(
                &def.name,
                Placed {
                    value: items[0],
                    at: self.out.len(),
                    size,
                    big,
                    given,
                },
            );
        }
        for v in items {
            self.push(v.cast_unsigned(), size, big);
        }
        Ok(())
    }

    /// Appends one float, or several for an array.
    fn floats(
        &mut self,
        def: &'a FieldDef,
        text: &str,
        (size, big): (usize, bool),
        fail: Fail<'_>,
    ) -> Result<(), String> {
        let mut items = numbers_of(def, text, |s| decimal(def, s)).map_err(|e| fail(e.0, e.1))?;
        if def.count.is_none() && items.is_empty() {
            items.push(0.0);
        }
        self.check_count(def, items.len(), fail)?;
        for x in items {
            #[allow(clippy::cast_possible_truncation, reason = "an f32 field")]
            let raw = if size == 4 {
                u64::from((x as f32).to_bits())
            } else {
                x.to_bits()
            };
            self.push(raw, size, big);
        }
        Ok(())
    }

    /// An array's item count against its `count`.
    fn check_count(&mut self, def: &FieldDef, n: usize, fail: Fail<'_>) -> Result<(), String> {
        match &def.count {
            Some(Len::Field(count)) => self.set_count(count, n, fail),
            Some(Len::Fixed(want)) if *want != n => Err(fail(
                format!("{n} numbers, the protocol says {want}"),
                format!("{n} 个数，协议规定为 {want} 个"),
            )),
            _ => Ok(()),
        }
    }

    fn push(&mut self, v: u64, size: usize, big: bool) {
        let start = self.out.len();
        self.out.resize(start + size, 0);
        write_uint(&mut self.out[start..], v, big);
    }

    /// Sets the earlier field `count` to `n`, unless it was given; then it
    /// must say `n`.
    fn set_count(&mut self, count: &str, n: usize, fail: Fail<'_>) -> Result<(), String> {
        let Some(p) = self.placed.get_mut(count) else {
            return Ok(());
        };
        let n = i64::try_from(n).unwrap_or(i64::MAX);
        if p.given {
            if p.value != n {
                return Err(fail(
                    format!("{n} items, but \"{count}\" says {}", p.value),
                    format!("有 {n} 项，但 \"{count}\" 写的是 {}", p.value),
                ));
            }
            return Ok(());
        }
        if !fits(n, p.size, false) {
            return Err(fail(
                format!("{n} items do not fit in \"{count}\""),
                format!("{n} 项放不进 \"{count}\""),
            ));
        }
        p.value = n;
        write_uint(&mut self.out[p.at..p.at + p.size], n.cast_unsigned(), p.big);
        Ok(())
    }
}

fn numbers_of<T>(
    def: &FieldDef,
    text: &str,
    one: impl Fn(&str) -> Result<T, Problem>,
) -> Result<Vec<T>, Problem> {
    if def.count.is_none() {
        return if text.is_empty() {
            Ok(Vec::new())
        } else {
            one(text).map(|v| vec![v])
        };
    }
    text.split([',', ' ', '\t', ';'])
        .filter(|s| !s.is_empty())
        .map(one)
        .collect()
}

/// A whole number for `def`: a named value, `0x`/`0b` raw, or decimal
/// (shown units when the field is scaled).
fn integer(def: &FieldDef, text: &str) -> Result<i64, Problem> {
    if let Some((v, _)) = def
        .values
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(text))
    {
        return Ok(*v);
    }
    let scaled = def.scale.is_some() || def.add.is_some();
    if let Some(v) = raw_number(text)
        && (!scaled || prefixed(text))
    {
        return Ok(v);
    }
    let x: f64 = text.parse().map_err(|_| not_a_number(text))?;
    if !scaled && def.add.is_none() && x.fract() != 0.0 {
        return Err((
            format!("{text} is not a whole number"),
            format!("{text} 不是整数"),
        ));
    }
    let raw = (x - def.add.unwrap_or(0.0)) / def.scale.unwrap_or(1.0);
    if !raw.is_finite() || raw.abs() > 9.0e18 {
        return Err(not_a_number(text));
    }
    #[allow(clippy::cast_possible_truncation, reason = "checked to be in range")]
    Ok(raw.round() as i64)
}

/// A float field's value in shown units.
fn decimal(def: &FieldDef, text: &str) -> Result<f64, Problem> {
    #[allow(clippy::cast_precision_loss, reason = "a raw value typed as 0x…")]
    if prefixed(text)
        && let Some(v) = raw_number(text)
    {
        return Ok(v as f64);
    }
    let x: f64 = text.parse().map_err(|_| not_a_number(text))?;
    Ok((x - def.add.unwrap_or(0.0)) / def.scale.unwrap_or(1.0))
}

/// Whether `text` is written as `0x…` or `0b…` (a raw value).
fn prefixed(text: &str) -> bool {
    let body = text.strip_prefix('-').unwrap_or(text).to_ascii_lowercase();
    body.starts_with("0x") || body.starts_with("0b")
}

/// `0x1F`, `0b101` and plain whole numbers.
fn raw_number(text: &str) -> Option<i64> {
    let (neg, body) = text.strip_prefix('-').map_or((false, text), |b| (true, b));
    let lower = body.to_ascii_lowercase();
    let v = if let Some(h) = lower.strip_prefix("0x") {
        i64::from_str_radix(&h.replace('_', ""), 16).ok()?
    } else if let Some(b) = lower.strip_prefix("0b") {
        i64::from_str_radix(&b.replace('_', ""), 2).ok()?
    } else {
        return text.parse::<i64>().ok();
    };
    Some(if neg { -v } else { v })
}

fn not_a_number(text: &str) -> Problem {
    (
        format!("\"{text}\" is not a number or a named value"),
        format!("\"{text}\" 不是数字，也不是定义过的取值"),
    )
}

fn fits(v: i64, size: usize, signed: bool) -> bool {
    if size >= 8 {
        return true;
    }
    let bits = u32::try_from(size * 8).unwrap_or(64);
    let unsigned_max = (1i128 << bits) - 1;
    let v = i128::from(v);
    if signed {
        // Either signed or the same bits written as unsigned.
        v >= -(1i128 << (bits - 1)) && v <= unsigned_max
    } else {
        (0..=unsigned_max).contains(&v)
    }
}

fn hex(text: &str) -> Result<Vec<u8>, Problem> {
    let digits: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect();
    let digits = digits.replace("0x", "").replace("0X", "");
    if !digits.len().is_multiple_of(2) || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err((
            format!("\"{text}\" is not hex bytes such as 01 02 FF"),
            format!("\"{text}\" 不是 01 02 FF 这样的十六进制字节"),
        ));
    }
    Ok((0..digits.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(&digits[i..i + 2], 16).ok())
        .collect())
}

/// Text with `\r`, `\n`, `\t`, `\0`, `\\` and `\xNN`.
fn unescape(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match chars.next() {
            Some('r') => out.push(b'\r'),
            Some('n') => out.push(b'\n'),
            Some('t') => out.push(b'\t'),
            Some('0') => out.push(0),
            Some('x') => {
                let hi = chars.next();
                let lo = chars.next();
                match (hi, lo) {
                    (Some(h), Some(l)) => match u8::from_str_radix(&format!("{h}{l}"), 16) {
                        Ok(b) => out.push(b),
                        Err(_) => out.extend_from_slice(format!("\\x{h}{l}").as_bytes()),
                    },
                    _ => out.extend_from_slice(b"\\x"),
                }
            }
            Some(other) => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
            }
            None => out.push(b'\\'),
        }
    }
    out
}

fn write_uint(slot: &mut [u8], v: u64, big: bool) {
    let n = slot.len();
    for (i, byte) in slot.iter_mut().enumerate() {
        let shift = if big { (n - 1 - i) * 8 } else { i * 8 };
        *byte = if shift >= 64 {
            0
        } else {
            (v >> shift).to_le_bytes()[0]
        };
    }
}
