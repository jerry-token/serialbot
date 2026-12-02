// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Building frames from field values (`Custom::encode`), checked the strict
//! way: every frame built is decoded again by the same description.

#![allow(clippy::expect_used, reason = "test helpers outside #[test] functions")]

use std::collections::BTreeMap;

use proptest::prelude::*;
use serialbot_decode::custom::{self, Custom, Fill, FormKind};
use serialbot_decode::{Direction, Frame, Lang, Status, Value, decode_all};

fn spec(text: &str) -> Custom {
    custom::parse(text).expect("a valid description")
}

fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn decode(spec: &Custom, bytes: &[u8]) -> Vec<Frame> {
    decode_all(
        spec.decoder(Lang::En).as_mut(),
        [(Direction::Tx, 1_000, bytes)],
    )
}

fn field<'a>(frame: &'a Frame, name: &str) -> &'a Value {
    &frame
        .fields
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("no field {name} in {frame:?}"))
        .value
}

fn hex(bytes: &[u8]) -> String {
    serialbot_decode::hex(bytes)
}

#[test]
fn the_example_builds_both_its_frames() {
    let t = spec(custom::EXAMPLE);
    let reply = t
        .encode(
            &values(&[("cmd", "Temperature"), ("temp", "23.1")]),
            Lang::En,
        )
        .unwrap();
    // AA 55, length 5 (cmd, temp, CRC), 0x81, 231 little-endian, CRC low byte first.
    assert_eq!(hex(&reply[..6]), "AA 55 05 81 E7 00");
    let frames = decode(&t, &reply);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].status, Status::Ok);
    assert_eq!(frames[0].name, "Temperature");
    assert_eq!(field(&frames[0], "temp"), &Value::Float(23.1));

    // The request has no temperature: `when` leaves it out.
    let ask = t
        .encode(&values(&[("cmd", "read temperature")]), Lang::En)
        .unwrap();
    assert_eq!(hex(&ask[..4]), "AA 55 03 01");
    assert_eq!(ask.len(), 6);
    assert_eq!(decode(&t, &ask)[0].status, Status::Ok);

    // Raw values work as well as names and shown units.
    let raw = t
        .encode(&values(&[("cmd", "0x81"), ("temp", "0xE7")]), Lang::En)
        .unwrap();
    assert_eq!(raw, reply);
}

#[test]
fn the_form_says_what_each_field_takes() {
    let form = spec(custom::EXAMPLE).form();
    let names: Vec<&str> = form.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["len", "cmd", "temp", "data"]);
    assert_eq!(form[0].fill, Some(Fill::Length));
    assert_eq!(form[1].kind, FormKind::Integer);
    assert_eq!(form[1].values.len(), 2);
    assert_eq!(form[2].kind, FormKind::Decimal);
    assert_eq!(form[2].unit.as_deref(), Some("°C"));
    assert_eq!(form[2].when, [("cmd".to_owned(), vec![0x81])]);
    assert_eq!(form[3].kind, FormKind::Bytes);
    let json = serde_json::to_value(&form[0]).unwrap();
    assert_eq!(json["fill"], serde_json::json!({ "kind": "length" }));
}

const COUNTED: &str = r#"
name = "Counted"
endian = "be"
[frame]
header = "02"
length = { at = 1, size = 2, counts = "all" }
checksum = { kind = "xor", from = 1 }
[[field]]
name = "total"
type = "u16"
[[field]]
name = "n"
type = "u8"
[[field]]
name = "regs"
type = "u16"
count = "n"
[[field]]
name = "size"
type = "u8"
[[field]]
name = "label"
type = "ascii"
len = "size"
"#;

#[test]
fn counts_and_lengths_of_later_fields_are_filled_in() {
    let t = spec(COUNTED);
    let form = t.form();
    assert_eq!(form[0].fill, Some(Fill::Length));
    assert_eq!(form[1].fill, Some(Fill::CountOf("regs".into())));
    assert!(form[2].array);
    assert_eq!(form[4].kind, FormKind::Text);
    let frame = t
        .encode(
            &values(&[("regs", "1, 0x0203 4"), ("label", "ok\\r")]),
            Lang::En,
        )
        .unwrap();
    assert_eq!(
        hex(&frame[..14]),
        "02 00 0F 03 00 01 02 03 00 04 03 6F 6B 0D"
    );
    assert_eq!(frame.len(), 15);
    let decoded = decode(&t, &frame);
    assert_eq!(decoded[0].status, Status::Ok, "{decoded:?}");
    assert_eq!(field(&decoded[0], "regs"), &Value::List(vec![1, 0x0203, 4]));
    // A count given by hand must agree.
    let err = t
        .encode(&values(&[("n", "2"), ("regs", "1 2 3")]), Lang::En)
        .unwrap_err();
    assert!(err.contains("\"regs\"") && err.contains("says 2"), "{err}");
}

#[test]
fn fixed_frames_are_padded_and_bits_set() {
    let t = spec(
        r#"
name = "Fixed"
[frame]
header = "A5"
size = 6
checksum = { kind = "sum8" }
[[field]]
name = "flags"
type = "u8"
[[field]]
name = "mode"
type = "bits"
of = "flags"
bits = "4..6"
values = { "3" = "Fast" }
[[field]]
name = "on"
type = "bits"
of = "flags"
bits = "0"
"#,
    );
    let frame = t
        .encode(&values(&[("mode", "Fast"), ("on", "1")]), Lang::En)
        .unwrap();
    assert_eq!(frame.len(), 6);
    assert_eq!(hex(&frame[..5]), "A5 31 00 00 00");
    assert_eq!(decode(&t, &frame)[0].status, Status::Ok);
    let err = t.encode(&values(&[("mode", "8")]), Lang::En).unwrap_err();
    assert!(err.contains("3 bits"), "{err}");
}

#[test]
fn lengths_that_count_all_or_the_body_with_an_offset() {
    for (counts, add, want) in [
        ("all", 0, 9),
        ("body", 0, 3),
        ("rest", -1, 7),
        ("rest", 2, 4),
    ] {
        let t = spec(&format!(
            r#"
name = "L"
[frame]
header = "7E"
length = {{ at = 1, size = 2, endian = "be", counts = "{counts}", add = {add} }}
checksum = {{ kind = "crc16-ccitt" }}
end = "0D"
[[field]]
name = "len"
type = "u16be"
[[field]]
name = "data"
type = "bytes"
"#
        ));
        let frame = t
            .encode(&values(&[("data", "01 02 03")]), Lang::En)
            .unwrap();
        assert_eq!(frame.len(), 9, "{counts} {add}");
        assert_eq!(
            u16::from_be_bytes([frame[1], frame[2]]),
            want,
            "{counts} {add}"
        );
        assert_eq!(decode(&t, &frame)[0].status, Status::Ok, "{counts} {add}");
    }
}

#[test]
fn wrong_values_name_their_field_in_either_language() {
    let t = spec(custom::EXAMPLE);
    let cases: [(&[(&str, &str)], &str); 5] = [
        (
            &[("cmd", "300")],
            "field \"cmd\": 300 does not fit in 1 bytes",
        ),
        (&[("cmd", "Hot")], "field \"cmd\": \"Hot\" is not a number"),
        (&[("cmd", "1.5")], "not a whole number"),
        (
            &[("cmd", "0x81"), ("data", "0G")],
            "field \"data\": \"0G\" is not hex",
        ),
        (&[("speed", "1")], "there is no field \"speed\""),
    ];
    for (given, want) in cases {
        let err = t.encode(&values(given), Lang::En).unwrap_err();
        assert!(err.contains(want), "{err}");
    }
    let err = t.encode(&values(&[("cmd", "300")]), Lang::Zh).unwrap_err();
    assert!(err.starts_with("字段 \"cmd\"："), "{err}");
    let fixed = spec("name = \"F\"\n[frame]\nsize = 2\n[[field]]\nname = \"a\"\ntype = \"u32\"\n");
    let err = fixed.encode(&BTreeMap::new(), Lang::En).unwrap_err();
    assert!(err.contains("more than the frame size 2"), "{err}");
}

#[test]
fn text_escapes_and_signed_numbers() {
    let t = spec(
        "name = \"T\"\nendian = \"le\"\n[frame]\nend = \"0A\"\n[[field]]\nname = \"t\"\ntype = \"i8\"\n[[field]]\nname = \"f\"\ntype = \"f32\"\n[[field]]\nname = \"s\"\ntype = \"ascii\"\n",
    );
    let frame = t
        .encode(
            &values(&[("t", "-2"), ("f", "1.5"), ("s", "a\\tb\\x41\\\\\\q")]),
            Lang::En,
        )
        .unwrap();
    assert_eq!(frame[0], 0xFE);
    assert_eq!(frame[1..5], 1.5f32.to_le_bytes());
    assert_eq!(&frame[5..], b"a\tbA\\q\n");
    // 0xFE is the same byte as -2.
    assert_eq!(
        t.encode(&values(&[("t", "0xFE")]), Lang::En).unwrap()[0],
        0xFE
    );
}

/// A protocol with one field of each number type, little- or big-endian.
const NUMBERS: &str = r#"
name = "Numbers"
endian = "be"
[frame]
header = "55"
length = { at = 1, size = 1 }
checksum = { kind = "crc16-modbus" }
[[field]]
name = "len"
type = "u8"
[[field]]
name = "a"
type = "u8"
[[field]]
name = "b"
type = "i16le"
[[field]]
name = "c"
type = "u32"
[[field]]
name = "d"
type = "i64"
[[field]]
name = "e"
type = "u16"
scale = 0.5
add = 10
"#;

proptest! {
    /// Whatever fits in its field comes back from the decoder unchanged,
    /// with the length and checksum right.
    #[test]
    fn every_value_comes_back(
        a in any::<u8>(),
        b in any::<i16>(),
        c in any::<u32>(),
        d in any::<i64>(),
        e in any::<u16>(),
    ) {
        let t = spec(NUMBERS);
        let shown_e = f64::from(e) * 0.5 + 10.0;
        let given = values(&[
            ("a", &a.to_string()),
            ("b", &b.to_string()),
            ("c", &c.to_string()),
            ("d", &d.to_string()),
            ("e", &shown_e.to_string()),
        ]);
        let frame = t.encode(&given, Lang::En).unwrap();
        let decoded = decode(&t, &frame);
        prop_assert_eq!(decoded.len(), 1);
        let f = &decoded[0];
        prop_assert_eq!(f.status, Status::Ok);
        prop_assert_eq!(field(f, "a"), &Value::Int(i64::from(a)));
        prop_assert_eq!(field(f, "b"), &Value::Int(i64::from(b)));
        prop_assert_eq!(field(f, "c"), &Value::Int(i64::from(c)));
        prop_assert_eq!(field(f, "d"), &Value::Int(d));
        prop_assert_eq!(field(f, "e"), &Value::Float(shown_e));
    }

    /// Arrays and text of any size come back too.
    #[test]
    fn arrays_and_text_come_back(
        regs in prop::collection::vec(any::<u16>(), 0..20),
        label in "[ -~]{0,40}",
    ) {
        let t = spec(COUNTED);
        let regs_text = regs.iter().map(u16::to_string).collect::<Vec<_>>().join(" ");
        let escaped = label.replace('\\', "\\\\");
        let frame = t.encode(&values(&[("regs", &regs_text), ("label", &escaped)]), Lang::En).unwrap();
        let decoded = decode(&t, &frame);
        prop_assert_eq!(decoded[0].status, Status::Ok);
        let want: Vec<i64> = regs.iter().map(|r| i64::from(*r)).collect();
        if !want.is_empty() {
            prop_assert_eq!(field(&decoded[0], "regs"), &Value::List(want));
        }
        prop_assert_eq!(field(&decoded[0], "label"), &Value::Text(label));
    }
}

#[test]
fn every_template_parses_and_builds_its_sample() {
    let mut ids = std::collections::HashSet::new();
    for template in custom::TEMPLATES {
        assert!(ids.insert(template.id), "{} twice", template.id);
        let t = custom::parse(template.text).unwrap_or_else(|e| panic!("{}: {e}", template.id));
        let frame = t
            .encode(&values(template.sample), Lang::En)
            .unwrap_or_else(|e| panic!("{}: {e}", template.id));
        let decoded = decode(&t, &frame);
        assert_eq!(decoded.len(), 1, "{}: {decoded:?}", template.id);
        assert_eq!(
            decoded[0].status,
            Status::Ok,
            "{}: {decoded:?}",
            template.id
        );
    }
    let modbus = custom::parse(custom::TEMPLATES[1].text).unwrap();
    let read = modbus
        .encode(&values(custom::TEMPLATES[1].sample), Lang::En)
        .unwrap();
    // The request every Modbus tool sends to read two registers from slave 1.
    assert_eq!(hex(&read), "01 03 00 00 00 02 C4 0B");
}

#[test]
fn descriptions_are_found_by_template_file_or_path() {
    let dir = TempDir::new("find-custom");
    let file = dir.path().join("board.toml");
    let text = custom::TEMPLATES
        .iter()
        .find(|t| t.id == "fixed-sum")
        .expect("the fixed-sum template")
        .text;
    std::fs::write(&file, text).expect("writing the file");
    std::fs::write(dir.path().join("broken.toml"), "oops = 1\n").expect("writing the file");
    let modbus = serialbot_decode::find_custom("template:modbus-requests", None).expect("found");
    let sample = &custom::TEMPLATES[1].sample;
    assert_eq!(
        modbus.encode(&values(sample), Lang::En),
        Ok(vec![0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B])
    );
    for spec in ["user:board", "board"] {
        assert!(
            serialbot_decode::find_custom(spec, Some(dir.path())).is_ok(),
            "{spec}"
        );
    }
    let path = file.to_string_lossy().into_owned();
    assert!(serialbot_decode::find_custom(&path, None).is_ok());
    let broken = serialbot_decode::find_custom("broken", Some(dir.path())).expect_err("a mistake");
    assert!(broken.contains("broken.toml"), "{broken}");
    for spec in ["modbus-rtu", "template:nope", "nope"] {
        let e = serialbot_decode::find_custom(spec, Some(dir.path())).expect_err("unknown");
        assert!(
            e.contains("user:board") && e.contains("template:modbus-requests"),
            "{e}"
        );
    }
}

/// A folder removed when dropped.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("serialbot-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn protocol_files_move_to_documents_once() {
    let root = TempDir::new("folder");
    let config = root.path().join("config");
    let documents = root.path().join("Documents");
    let old = config.join("protocols");
    std::fs::create_dir_all(&old).expect("old folder");
    std::fs::write(old.join("board.toml"), "name = \"Board\"\n").expect("a file");
    std::fs::write(old.join("notes.txt"), "not a protocol").expect("a file");

    // Without a Documents folder the settings folder is used.
    assert_eq!(custom::folder_in(None, &config), old);
    // With one, the files are copied there the first time; the old ones stay.
    let new = custom::folder_in(Some(&documents), &config);
    assert_eq!(new, documents.join("SerialBot").join("protocols"));
    assert!(new.join("board.toml").is_file());
    assert!(!new.join("notes.txt").exists());
    assert!(old.join("board.toml").is_file());
    // A file deleted in the new folder does not come back.
    std::fs::remove_file(new.join("board.toml")).expect("deleted");
    assert_eq!(custom::folder_in(Some(&documents), &config), new);
    assert!(!new.join("board.toml").exists());
    // Nothing to copy: the folder is not made until it is needed.
    let empty = root.path().join("empty");
    let fresh = custom::folder_in(Some(&empty), &root.path().join("none"));
    assert!(!fresh.exists());
    // Only Windows moves it to Documents (not tried here: that is the real one).
    if !cfg!(windows) {
        assert_eq!(custom::folder(&config), old);
    }
}
