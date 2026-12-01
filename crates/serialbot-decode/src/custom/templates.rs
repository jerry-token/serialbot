// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Ready-made descriptions to start a protocol from: common frame shapes,
//! each with values that build a sample frame.

/// A description to start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Template {
    /// Short id, also a good file name (`modbus-requests`).
    pub id: &'static str,
    /// What it is, in English.
    pub name_en: &'static str,
    /// What it is, in Chinese.
    pub name_zh: &'static str,
    /// The TOML description.
    pub text: &'static str,
    /// Field values that build a sample frame of it.
    pub sample: &'static [(&'static str, &'static str)],
}

/// The templates, in the order to offer them.
pub const TEMPLATES: &[Template] = &[
    Template {
        id: "example",
        name_en: "Header, length, command, CRC-16 (the example)",
        name_zh: "帧头、长度、命令、CRC-16（示例）",
        text: super::EXAMPLE,
        sample: &[("cmd", "Temperature"), ("temp", "23.1")],
    },
    Template {
        id: "modbus-requests",
        name_en: "Modbus RTU requests: read registers, write one register",
        name_zh: "Modbus RTU 请求：读寄存器、写单个寄存器",
        text: MODBUS_REQUESTS,
        sample: &[
            ("slave", "1"),
            ("function", "Read holding registers"),
            ("register", "0"),
            ("count or value", "2"),
        ],
    },
    Template {
        id: "stx-etx-bcc",
        name_en: "Text between STX and ETX, with an XOR check (BCC)",
        name_zh: "STX 和 ETX 之间的文本，带异或校验（BCC）",
        text: STX_ETX,
        sample: &[("text", "R01")],
    },
    Template {
        id: "fixed-sum",
        name_en: "Fixed 8-byte frames with a sum check",
        name_zh: "固定 8 字节帧，带累加和校验",
        text: FIXED_SUM,
        sample: &[("id", "3"), ("value", "12.5"), ("alarm", "1")],
    },
    Template {
        id: "length-ccitt",
        name_en: "Big-endian 16-bit length, command and data, CRC-16 CCITT",
        name_zh: "16 位大端长度、命令和数据，CRC-16 CCITT",
        text: LENGTH_CCITT,
        sample: &[("cmd", "Write"), ("data", "01 02 03")],
    },
];

const MODBUS_REQUESTS: &str = r#"# Modbus RTU requests with two 16-bit numbers after the function code:
# read holding / input registers (register, count) and write one register
# (register, value). The frames window decodes Modbus RTU itself; this
# description is for building such requests.

name = "Modbus RTU requests"
endian = "be"

[frame]
size = 8
checksum = { kind = "crc16-modbus" }   # low byte first, as Modbus sends it

[[field]]
name = "slave"
type = "u8"

[[field]]
name = "function"
type = "u8"
values = { "0x03" = "Read holding registers", "0x04" = "Read input registers", "0x06" = "Write one register" }

[[field]]
name = "register"
type = "u16"
summary = true

[[field]]
name = "count or value"
type = "u16"
summary = true
"#;

const STX_ETX: &str = r#"# Text between STX (02) and ETX (03). Just before ETX sits one byte, the
# XOR of the text (a block check character, BCC).

name = "STX/ETX text"

[frame]
header = "02"
end = "03"
checksum = { kind = "xor", from = 1 }

[[field]]
name = "text"
type = "ascii"
summary = true
"#;

const FIXED_SUM: &str = r#"# Frames of exactly 8 bytes: 5A, a sensor id, a value in hundredths,
# a status byte with flags, padding, and an 8-bit sum of the bytes before it.

name = "Fixed sensor frames"
endian = "be"

[frame]
header = "5A"
size = 8
checksum = { kind = "sum8" }

[[field]]
name = "id"
type = "u8"
summary = true

[[field]]
name = "value"
type = "i16"
scale = 0.01
summary = true

[[field]]
name = "status"
type = "u8"

[[field]]
name = "alarm"
type = "bits"
of = "status"
bits = "0"
values = { "0" = "Off", "1" = "On" }

[[field]]
name = "channel"
type = "bits"
of = "status"
bits = "4..7"
"#;

const LENGTH_CCITT: &str = r#"# 7E, a 16-bit big-endian length of what follows it (CRC included),
# a command byte, data, and a CRC-16 CCITT, high byte first.

name = "Length and CRC-16 CCITT"
endian = "be"

[frame]
header = "7E"
length = { at = 1, size = 2, counts = "rest" }
checksum = { kind = "crc16-ccitt" }

[[field]]
name = "len"
type = "u16"

[[field]]
name = "cmd"
type = "u8"
values = { "0x10" = "Read", "0x20" = "Write", "0x30" = "Reply" }

[[field]]
name = "data"
type = "bytes"
"#;
