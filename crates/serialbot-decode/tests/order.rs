// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Properties every decoder keeps, whatever the traffic: frames come out in
//! time order across both directions, and every byte fed comes out once,
//! in its own direction.

#![allow(clippy::expect_used, reason = "test helpers outside #[test] functions")]

use proptest::prelude::*;
use serialbot_decode::{Decoder, Direction, Frame, Lang, custom, decoder};

/// Every decoder there is: the built-in ones and the example user protocol.
fn decoders() -> Vec<(&'static str, Box<dyn Decoder>)> {
    let mut all: Vec<(&'static str, Box<dyn Decoder>)> = serialbot_decode::PROTOCOLS
        .iter()
        .map(|p| (p.id, decoder(p.id, Lang::En).expect("built-in")))
        .collect();
    all.push((
        "example",
        custom::parse(custom::EXAMPLE)
            .expect("example")
            .decoder(Lang::En),
    ));
    all
}

/// Messages each protocol may see: good ones, a bad checksum, a part of
/// one, and noise.
fn pieces(id: &str) -> Vec<Vec<u8>> {
    let mut p: Vec<Vec<u8>> = match id {
        "modbus-rtu" => vec![
            vec![0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B],
            vec![0x01, 0x03, 0x04, 0x00, 0xE7, 0x01, 0xA2, 0xCA, 0x2D],
            vec![0x01, 0x03, 0x04, 0x00, 0xE7, 0x01, 0xA2, 0x12, 0x34],
            vec![0x01, 0x06, 0x00, 0x0A, 0x00, 0x08, 0xA8, 0x0E],
            vec![0x01, 0x03, 0x04, 0x00],
        ],
        "slcan" => vec![
            b"t1232AABB\r".to_vec(),
            b"T123456781FF\r".to_vec(),
            b"z\r".to_vec(),
            b"\x07".to_vec(),
            b"t12".to_vec(),
        ],
        _ => vec![
            vec![0xAA, 0x55, 0x05, 0x81, 0xE7, 0x00, 0x0F, 0x09],
            vec![0xAA, 0x55, 0x05, 0x81, 0xF0, 0x00, 0x12, 0x34],
            vec![0xAA, 0x55, 0x05],
        ],
    };
    p.push(vec![0xFF, 0x00, 0x42]);
    p
}

/// One step of traffic: which piece, which way, split where, and how long
/// after the step before (microseconds).
type Step = (usize, bool, usize, u64);

fn feed(d: &mut dyn Decoder, pieces: &[Vec<u8>], steps: &[Step]) -> (Vec<Frame>, [Vec<u8>; 2]) {
    let mut out = Vec::new();
    let mut sent: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
    let mut now = 1_000_000;
    for &(piece, tx, split, after) in steps {
        // The log's times never go back: the next chunk comes after the
        // second part of this one.
        now += after.max(2);
        let bytes = &pieces[piece % pieces.len()];
        let direction = if tx { Direction::Tx } else { Direction::Rx };
        sent[usize::from(tx)].extend_from_slice(bytes);
        let at = split % (bytes.len() + 1);
        for (i, part) in [&bytes[..at], &bytes[at..]].into_iter().enumerate() {
            if !part.is_empty() {
                d.feed(direction, now + i as u64, part, &mut out);
            }
        }
        if after > 80_000 {
            d.idle(now, &mut out);
        }
    }
    d.idle(u64::MAX, &mut out);
    (out, sent)
}

fn check(id: &str, frames: &[Frame], sent: &[Vec<u8>; 2]) -> Result<(), TestCaseError> {
    for pair in frames.windows(2) {
        prop_assert!(
            pair[0].timestamp_us <= pair[1].timestamp_us,
            "{id}: {:?} at {} came before {:?} at {}",
            pair[0].direction,
            pair[0].timestamp_us,
            pair[1].direction,
            pair[1].timestamp_us
        );
    }
    for (tx, bytes) in sent.iter().enumerate() {
        let direction = if tx == 1 {
            Direction::Tx
        } else {
            Direction::Rx
        };
        let got: Vec<u8> = frames
            .iter()
            .filter(|f| f.direction == direction)
            .flat_map(|f| f.bytes.iter().copied())
            .collect();
        prop_assert_eq!(&got, bytes, "{}: {:?} bytes", id, direction);
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn frames_come_out_in_time_order_with_every_byte(
        steps in prop::collection::vec(
            (0usize..16, any::<bool>(), 0usize..16, prop_oneof![0u64..2_000, 5_000u64..20_000, 60_000u64..300_000]),
            1..40,
        )
    ) {
        for (id, mut d) in decoders() {
            let pieces = pieces(id);
            let (frames, sent) = feed(d.as_mut(), &pieces, &steps);
            check(id, &frames, &sent)?;
        }
    }
}

/// The case seen in the frames window: a reply with a bad CRC waits for
/// more bytes, the next request goes out, and the reply came out after it.
#[test]
fn a_reply_with_a_bad_crc_comes_out_before_the_next_request() {
    let mut d = decoder("modbus-rtu", Lang::En).expect("built-in");
    let request = [0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B];
    let bad = [0x01, 0x03, 0x04, 0x00, 0xE6, 0x01, 0xA2, 0x12, 0x34];
    let mut out = Vec::new();
    d.feed(Direction::Tx, 1_000_000, &request, &mut out);
    d.feed(Direction::Rx, 1_011_000, &bad, &mut out);
    d.feed(Direction::Tx, 1_303_000, &request, &mut out);
    d.idle(u64::MAX, &mut out);
    let order: Vec<(Direction, u64)> = out.iter().map(|f| (f.direction, f.timestamp_us)).collect();
    assert_eq!(
        order,
        [
            (Direction::Tx, 1_000_000),
            (Direction::Rx, 1_011_000),
            (Direction::Tx, 1_303_000)
        ]
    );
}
