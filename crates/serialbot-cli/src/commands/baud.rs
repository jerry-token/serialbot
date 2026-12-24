// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! `baud`: find a device's baud rate by listening to it.
//!
//! Only the rate goes to standard output, and only when it is certain, so
//! `serialbot-cli open COM5 -b "$(serialbot-cli baud COM5)"` works; what was
//! heard and everything else goes to standard error.

use std::fmt::Write as _;
use std::sync::atomic::AtomicBool;

use serde_json::json;
use serialbot_core::SessionManager;
use serialbot_core::baud::{Report, Timing};
use serialbot_core::log::Actor;
use serialbot_core::manager::ManagerError;

use crate::Failure;
use crate::args::BaudArgs;
use crate::commands::send::{lost, open};
use crate::exit::Exit;
use crate::output::Output;

/// Listens and prints the rate. Exit codes: 0 certain; 1 not found, or only
/// possibilities (also when stopped with Ctrl+C); 3 the port cannot be
/// opened, has no baud rate (network endpoints) or is held by the app
/// (`app:` ports); 4 the device went away.
pub fn run(
    args: &BaudArgs,
    manager: &SessionManager,
    interrupted: &AtomicBool,
    out: &mut Output<'_>,
) -> Result<(), Failure> {
    let s = out.strings();
    let port = &args.port.port;
    if port.starts_with(crate::via_app::PREFIX) {
        return Err(Failure::new(Exit::Busy, s.baud_not_app.replace("{}", port)));
    }
    let session = open(manager, &args.port, s)?;
    out.error_note(s.baud_listening);
    let timing = Timing {
        limit: args.timeout,
        ..Timing::default()
    };
    let result = manager.detect_baud(session.id(), &timing, interrupted, &mut |_| {}, Actor::User);
    let _ = manager.remove(session.id());
    let report = result.map_err(|e| match e {
        ManagerError::Session(e) if e.is_device_gone() => lost(&e, port, s),
        other => Failure::new(Exit::Busy, format!("{port}: {other}")),
    })?;
    if args.json {
        out.json(&report_json(&report));
    }
    if let Some(best) = report.sure() {
        if !args.json {
            out.error_note(&format!("{}: {}", best.baud_rate, best.sample));
            out.line(&best.baud_rate.to_string());
        }
        return Ok(());
    }
    let why = if report.cancelled {
        s.baud_cancelled
    } else if report.heard == 0 {
        s.baud_silent
    } else if report.guesses.is_empty() {
        s.baud_noise
    } else {
        let mut text = s.baud_unsure.to_owned();
        for g in &report.guesses {
            let _ = write!(
                text,
                "\n  {:>7}  {:>3}%  {}",
                g.baud_rate, g.score, g.sample
            );
        }
        return Err(Failure::new(Exit::Timeout, text));
    };
    Err(Failure::new(Exit::Timeout, format!("{port}: {why}")))
}

/// `{"baud_rate", "guesses": [{"baud_rate", "sure", "score", "sample"}],
/// "heard_bytes"}`; `baud_rate` is `null` unless it is certain.
fn report_json(report: &Report) -> serde_json::Value {
    let guesses: Vec<serde_json::Value> = report
        .guesses
        .iter()
        .map(|g| {
            json!({
                "baud_rate": g.baud_rate,
                "sure": g.sure,
                "score": g.score,
                "sample": g.sample,
            })
        })
        .collect();
    json!({
        "baud_rate": report.sure().map(|g| g.baud_rate),
        "guesses": guesses,
        "heard_bytes": report.heard,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use super::*;
    use crate::testing::{Fixture, Ran};

    /// Runs with the device on `mock0` sending `says` at `rate`.
    fn run_with(f: &Fixture, says: &'static [u8], rate: u32, args: &[&str]) -> Ran {
        let devices = Arc::clone(&f.devices);
        let done = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&done);
        let chatter = std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                if let Some(device) = devices.lock().unwrap().get("mock0") {
                    device.send_at(says, rate);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let ran = f.run(args);
        done.store(true, Ordering::SeqCst);
        chatter.join().unwrap();
        ran
    }

    const TEXT: &[u8] = b"temp=24.31 hum=51.8 ok\r\n";

    #[test]
    fn a_certain_rate_is_all_that_goes_to_standard_output() {
        let f = Fixture::new();
        let ran = run_with(&f, TEXT, 9600, &["baud", "mock0"]);
        assert_eq!((ran.code, ran.out.as_str()), (0, "9600\n"), "{}", ran.err);
        assert!(ran.err.contains("resetting it"), "{}", ran.err);
        assert!(ran.err.contains("9600: ") && ran.err.contains("temp=24.31"));
        assert!(f.manager.list().is_empty());
        let device = f.devices.lock().unwrap()["mock0"].clone();
        assert!(device.take_written().is_empty());
        let ran = run_with(&f, TEXT, 9600, &["baud", "mock0", "--json"]);
        let json: serde_json::Value = serde_json::from_str(&ran.out).unwrap();
        assert_eq!((ran.code, &json["baud_rate"]), (0, &json!(9600)));
        assert_eq!(json["guesses"][0]["sure"], true);
    }

    #[test]
    fn doubt_noise_and_silence_exit_with_1_and_say_why() {
        let mut f = Fixture::new();
        // Letters only, without line ends: possible, never certain.
        let args = ["baud", "mock0", "--timeout", "5s"];
        let ran = run_with(&f, b"abcdefghij klmnop", 115_200, &args);
        assert_eq!((ran.code, ran.out.as_str()), (1, ""), "{}", ran.err);
        assert!(ran.err.contains("possible:\n"), "{}", ran.err);
        assert!(ran.err.contains(" 115200  100%  abcdefghij"), "{}", ran.err);
        let noise: &[u8] = &[0x80, 0x9f, 0xfe, 0x81, 0x00, 0xff, 0x90, 0x02, 0xfb];
        let ran = run_with(&f, noise, 115_200, &args);
        assert_eq!(ran.code, 1);
        assert!(ran.err.contains("binary protocol"), "{}", ran.err);
        let quiet = ["baud", "mock0", "--timeout", "100ms"];
        let ran = f.run(&quiet);
        assert_eq!(ran.code, 1);
        assert!(ran.err.contains("sent nothing"), "{}", ran.err);
        f.lang = crate::i18n::Lang::Zh;
        assert!(f.run(&quiet).err.contains("没有收到任何数据"));
        f.interrupted.store(true, Ordering::SeqCst);
        let ran = f.run(&["baud", "mock0"]);
        assert_eq!(ran.code, 1);
        assert!(ran.err.contains("还没找到"), "{}", ran.err);
    }

    #[test]
    fn ports_it_cannot_listen_to_exit_with_3() {
        let f = Fixture::new();
        for (port, why) in [
            ("app:COM3", "open in SerialBot"),
            ("mocknet0", "not supported"),
            ("/dev/none", "not found"),
        ] {
            let ran = f.run(&["baud", port, "--timeout", "100ms"]);
            assert_eq!(ran.code, 3, "{port}: {}", ran.err);
            assert!(ran.err.contains(why), "{port}: {}", ran.err);
        }
        assert!(f.manager.list().is_empty());
    }
}
