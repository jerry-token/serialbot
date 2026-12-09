// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
use std::sync::Arc;
use std::time::{Duration, Instant};

use serialbot_core::transport::mock::MockDevice;
use serialbot_core::transport::serial::SerialConfig;

use super::*;
use crate::testing::Fixture;

fn console() -> (Fixture, Console, MockDevice) {
    let f = Fixture::new();
    let session = f
        .manager
        .open(&SerialConfig::new("mock0", 115_200), None)
        .unwrap();
    let device = f.devices.lock().unwrap()["mock0"].clone();
    let settings = Settings {
        port: "mock0".into(),
        baud: 115_200,
        frame: "8N1".into(),
        encoding: "utf-8".into(),
        ending: Ending::Lf,
        reset: Vec::new(),
        reconnect: true,
        raw: false,
        escape: 'a',
        lang: Lang::En,
        color: false,
        utc_offset_min: 0,
        protocols: Some(f.config_dir.join("protocols")),
        log_format: serialbot_jobs::export::ExportFormat::Log,
    };
    let console = Console::new(session, Arc::clone(&f.manager), settings).unwrap();
    (f, console, device)
}

/// Ticks until something arrives or five seconds pass.
fn tick_until(console: &mut Console, raw: bool) -> Tick {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (tick, _) = console.tick(raw);
        if tick.rx > 0 || Instant::now() > deadline {
            return tick;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn ticks_give_lines_or_raw_bytes_and_count_what_arrived() {
    let (_f, mut c, device) = console();
    device.send(b"hello\r\n");
    let tick = tick_until(&mut c, false);
    assert_eq!(tick.lines, vec!["hello".to_owned()]);
    assert_eq!(tick.rx, 7);
    assert_eq!(tick.received, b"hello\r\n");
    assert!(tick.raw.is_empty());
    device.send(b"\x1b[2Jraw");
    let tick = tick_until(&mut c, true);
    assert_eq!(tick.raw, b"\x1b[2Jraw");
    assert!(tick.lines.is_empty());
    assert!(c.status_parts().iter().any(|p| p == "RX 14 TX 0"));
}

#[test]
fn commands_that_need_the_screen_come_back_as_effects() {
    let (_f, mut c, device) = console();
    let mut notes = Vec::new();
    assert_eq!(c.command(Slash::Clear, &mut notes), Some(Effect::Clear));
    assert_eq!(c.command(Slash::Raw, &mut notes), Some(Effect::Raw));
    assert_eq!(c.command(Slash::Quit, &mut notes), Some(Effect::Quit));
    assert_eq!(c.local(Local::Palette, &mut notes), Some(Effect::Palette));
    assert_eq!(c.local(Local::Shell, &mut notes), Some(Effect::Shell));
    assert_eq!(
        c.local(Local::RunScript, &mut notes),
        Some(Effect::Prefill("/run "))
    );
    assert_eq!(c.command(Slash::Hex, &mut notes), None);
    assert!(c.feed.display.hex);
    assert!(notes.is_empty());
    c.send_line("ping", &mut notes);
    assert_eq!(device.take_written(), b"ping\n");
    assert_eq!(c.notes(&["hi".into()]), vec!["· hi".to_owned()]);
    assert!(!c.is_lost());
    assert_eq!(c.settings().port, "mock0");
    assert_eq!(c.session().state(), SessionState::Open);
}

#[test]
fn frames_are_built_listed_and_explained() {
    let (f, mut console, device) = console();
    let dir = f.config_dir.join("protocols");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("line.toml"),
        "name = \"Line\"\n[frame]\nend = \"0A\"\n[[field]]\nname = \"text\"\ntype = \"ascii\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("regs.toml"),
        "name = \"Regs\"\n[frame]\nheader = \"02\"\n[[field]]\nname = \"n\"\ntype = \"u8\"\n[[field]]\nname = \"regs\"\ntype = \"u16\"\ncount = \"n\"\n",
    )
    .unwrap();
    let mut notes = Vec::new();
    let mut run = |text: &str, notes: &mut Vec<String>| {
        notes.clear();
        assert!(console.command(Slash::parse(text), notes).is_none());
        notes.join("\n")
    };

    let listed = run("frame", &mut notes);
    assert!(
        listed.starts_with("frames can be built from: user:line, user:regs, template:example"),
        "{listed}"
    );
    let fields = run("frame template:example", &mut notes);
    assert!(fields.contains("len (worked out if left out)"), "{fields}");
    assert!(fields.contains("temp [°C]"), "{fields}");
    assert!(fields.contains("cmd (Read temperature | "), "{fields}");
    let counted = run("frame regs", &mut notes);
    assert!(
        counted.contains("n (worked out if left out, count of regs)"),
        "{counted}"
    );
    assert_eq!(
        run("frame regs regs=1,2", &mut notes),
        "frame sent: 02 02 01 00 02 00"
    );
    device.take_written();

    let sent = run(
        r#"frame template:modbus-requests slave=1 "function=Read holding registers" register=0 "count or value=2""#,
        &mut notes,
    );
    assert_eq!(sent, "frame sent: 01 03 00 00 00 02 C4 0B");
    assert_eq!(device.take_written(), [1, 3, 0, 0, 0, 2, 0xC4, 0x0B]);
    assert_eq!(
        run("frame line text='a b'", &mut notes),
        "frame sent: 61 20 62 0A"
    );
    assert_eq!(device.take_written(), b"a b\n");

    assert!(
        run("frame line oops", &mut notes).starts_with("oops: write field values as name=value")
    );
    assert!(run("frame line =x", &mut notes).starts_with("=x: write"));
    assert!(run("frame line nope=1", &mut notes).contains("nope"));
    assert!(run("frame modbus-rtu", &mut notes).starts_with("failed: no description"));
    assert!(
        device.take_written().is_empty(),
        "nothing sent after a mistake"
    );
}
