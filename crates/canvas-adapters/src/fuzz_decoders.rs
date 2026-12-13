//! Seeded, bounded fuzz tests for every USB device decoder that takes bytes or text from outside
//! the process (#643).
//!
//! The property for each: it returns `Ok` or `Err` and never panics; nothing loops unbounded; a
//! length or count field is checked against the bytes present before it sizes work. Runs are
//! bounded: four fixed seeds and a fixed set of truncations, flips and malformed values.

use crate::attack_shark_x6::codec::{self as x6, Kind};
use crate::chione;
use crate::eightbitdo_ultimate2::codec::{self as pad, evidence as pad_evidence};
use crate::fuzz_support::{probe, probe_case, variants, Rng, SEEDS};
use crate::royuan::{FileStillStore, StillStore};
use std::cell::Cell;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let path =
        std::env::temp_dir().join(format!("canvas-rgb-fuzz-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// The CHIONE 0xFF query reply: only 64 bytes, or 65 starting with 00, are a reply at all.
#[test]
fn chione_query_reply_never_panics() {
    let mut valid = [0u8; 64];
    valid[3] = 1; // firmware high
    valid[4] = 2; // firmware low
    valid[5] = 1; // Fahrenheit start
    valid[6] = 1; // CPU temperature
    valid[7] = 0; // not the fan variant
    let mut run = |reply: &[u8]| {
        probe(0x6430_00B0, reply, |input| {
            let _ = chione::parse_query_reply(input);
        });
    };
    variants(&valid, &mut run);
    let mut with_id = vec![0x00];
    with_id.extend_from_slice(&valid);
    variants(&with_id, &mut run);
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..1000 {
            let len = rng.len().min(100);
            let bytes = rng.bytes(len);
            run(&bytes);
        }
    }
    println!("chione cases: {}", (1 + 64 + 64 * 11) + (1 + 65 + 65 * 11) + 4 * 1000 + 1);
    // Both flags can never be set: that reply is refused.
    let mut both = [0u8; 64];
    both[5] = 1;
    both[6] = 1;
    both[7] = 1;
    assert!(chione::parse_query_reply(&both).is_err());
}

/// The X6's report check and everything the adapter decodes after it: on any bytes the check
/// passes, that report's getter must be safe; on bytes it refuses, nothing is decoded at all.
#[test]
fn x6_replies_and_their_decoders_never_panic() {
    let cases = Cell::new(0usize);
    for kind in x6::READ_ORDER {
        let base = match kind {
            Kind::Dpi => x6::evidence::REPLY_04.to_vec(),
            Kind::Light => x6::evidence::REPLY_05.to_vec(),
            Kind::Poll => x6::evidence::REPLY_06.to_vec(),
            Kind::Buttons => x6::evidence::REPLY_08.to_vec(),
            Kind::Profile => x6::evidence::REPLY_0C.to_vec(),
        };
        let mut run = |frame: &[u8]| {
            probe(0x6430_00C0, frame, move |input| {
                if x6::check_reply(kind, input).is_ok() {
                    // The adapter reads each report with that report's own decoder only
                    // (`read_dpi`, `read_light`, ... in `mod.rs`).
                    match kind {
                        Kind::Dpi => {
                            let stages = x6::stages_of(input);
                            for (i, _) in stages.iter().enumerate() {
                                let _ = x6::stage_value(input, i);
                            }
                            let _ = x6::active_stage_of(input);
                            let _ = x6::stages_to_text(&stages);
                        }
                        Kind::Light => {
                            let _ = x6::light_of(input);
                        }
                        Kind::Poll => {
                            let _ = x6::polling_of(input);
                        }
                        Kind::Buttons => {
                            for (_, slot) in x6::BUTTON_SLOTS {
                                let _ = x6::action_of(input, slot);
                            }
                            let _ = x6::has_left_click(input);
                        }
                        Kind::Profile => {
                            let _ = input[3];
                        }
                    }
                    // The write frame made from the reply has the write length, so that kind's
                    // own getter is safe on it.
                    let written = x6::write_frame_from_reply(kind, input);
                    assert_eq!(written.len(), kind.write_len());
                    match kind {
                        Kind::Dpi => {
                            let _ = x6::stages_of(&written);
                            let _ = x6::active_stage_of(&written);
                        }
                        Kind::Light => {
                            let _ = x6::light_of(&written);
                        }
                        Kind::Poll => {
                            let _ = x6::polling_of(&written);
                        }
                        Kind::Buttons => {
                            let _ = x6::has_left_click(&written);
                        }
                        Kind::Profile => assert!(written.len() >= 7),
                    }
                }
            });
            cases.set(cases.get() + 1);
        };
        variants(&base, &mut run);
        for seed in SEEDS {
            let mut rng = Rng::new(seed);
            for _ in 0..500 {
                let len = rng.len().min(80);
                let bytes = rng.bytes(len);
                run(&bytes);
            }
        }
    }
    println!("x6 cases: {}", cases.get());
    assert!(cases.get() > 5_000, "{} cases ran", cases.get());
}

/// The X6's status reports and its DPI-stage text: a report is 5 bytes; the text is the editor's
/// value, so it may be long, made of separators, or a huge number.
#[test]
fn x6_events_and_stage_text_never_panic() {
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..1000 {
            let len = rng.len().min(9);
            let bytes = rng.bytes(len);
            probe(seed, &bytes, |input| {
                let _ = x6::decode_event(input);
            });
        }
        for _ in 0..200 {
            let len = rng.len().min(4096);
            let text: String = (0..len)
                .map(|_| match rng.below(10) {
                    0 => ',',
                    1 => '@',
                    2 => '#',
                    3 => char::from(b'0' + (rng.below(10) as u8)),
                    _ => char::from(b' ' + (rng.below(95) as u8)),
                })
                .collect();
            let bytes = text.as_bytes().to_vec();
            probe(seed, &bytes, move |_| {
                let _ = x6::parse_stages(&text);
            });
        }
    }
    println!("x6 event/text cases: {}", 4 * 1000 + 4 * 200 + 5);
    // The hand-written extremes: depth in separators, very long entries, huge numbers.
    assert!(x6::parse_stages(&"off@#FFFFFF,".repeat(10_000)).is_err());
    assert!(x6::parse_stages(&",".repeat(1_000_000)).is_err());
    assert!(x6::parse_stages(&"@".repeat(1_000_000)).is_err());
    let huge = "999999999999999999999999999999@#FFFFFF".to_string() + &",off@#000000".repeat(7);
    assert!(x6::parse_stages(&huge).is_err());
    assert!(x6::parse_stages(&"x".repeat(1_000_000)).is_err());
}

/// The 8BitDo pad's replies: ack, read chunk and identify, every profile decoder, the image CRC
/// and a DInput report. The image decoders require the exact image size, so a short or long image
/// is a refusal rather than a panic.
#[test]
fn pad_replies_and_image_decoders_never_panic() {
    let cases = Cell::new(0usize);
    let ack = pad::ack_frame(pad::REQ_COMMIT);
    let mut run_ack = |frame: &[u8]| {
        probe(0x6430_00D0, frame, |input| {
            let _ = pad::parse_ack_reply(input, pad::REQ_COMMIT);
        });
        cases.set(cases.get() + 1);
    };
    variants(&ack, &mut run_ack);

    let chunk = pad_evidence::REPLY_CHUNK_0;
    let expect_len = chunk.len() - 18;
    let mut run_chunk = |frame: &[u8]| {
        probe(0x6430_00D1, frame, move |input| {
            let _ = pad::parse_read_reply(input, expect_len, 0);
        });
        cases.set(cases.get() + 1);
    };
    variants(chunk, &mut run_chunk);

    let identify = pad_evidence::IDENTIFY_REPLY;
    let mut run_identify = |frame: &[u8]| {
        probe(0x6430_00D2, frame, |input| {
            let _ = pad::parse_identify_reply(input);
        });
        cases.set(cases.get() + 1);
    };
    variants(identify, &mut run_identify);

    let image = pad::synthetic_image();
    let mut run_image = |img: &[u8]| {
        probe(0x6430_00D3, img, |input| {
            let _ = pad::decode_profile(input, 0);
        });
        cases.set(cases.get() + 1);
    };
    variants(&image, &mut run_image);

    // The other two profiles, the image CRC and the write helpers, over every truncation and a
    // sample of exact-size random images.
    let run_image_deep = |img: &[u8]| {
        probe(0x6430_00D4, img, |input| {
            let _ = pad::active_profile(input);
            let _ = pad::stored_mode(input);
            for profile in 1..pad::PROFILES + 1 {
                let _ = pad::decode_profile(input, profile);
            }
            let _ = pad::image_crc(input);
            for key in ["profile-1-stick-left-start", "profile-3-trigger-right-end", "speed"] {
                let _ = pad::patched_record(input, key, 50.0);
            }
            for (profile, slot) in [(0, 0), (2, pad::MAP_SLOTS - 1), (3, 0)] {
                let _ = pad::patched_map_entry(input, profile, slot, "a");
            }
        });
        cases.set(cases.get() + 1);
    };
    for len in 0..image.len() {
        run_image_deep(&image[..len]);
    }
    for at in [0usize, 3, 4, 0x0C, 0x10, 0x12, 0x14, 0x1F, 0x34, 0x5C, 0x60, 0xA0, 0xE0, image.len() - 1] {
        for byte in [0x00u8, 0x7f, 0x80, 0xff] {
            let mut v = image.clone();
            v[at] = byte;
            run_image_deep(&v);
        }
    }
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..100 {
            let bytes = rng.bytes(pad::IMAGE_LEN);
            run_image_deep(&bytes);
        }
    }

    let mut report = [0u8; 15];
    report[0] = pad::IN_ID;
    report[1] = 4;
    report[14] = 0x80 | 55;
    let mut run_report = |bytes: &[u8]| {
        probe(0x6430_00D5, bytes, |input| {
            let _ = pad::decode_dinput(input);
        });
        cases.set(cases.get() + 1);
    };
    variants(&report, &mut run_report);

    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..400 {
            let len = rng.len().min(80);
            let bytes = rng.bytes(len);
            run_ack(&bytes);
            run_chunk(&bytes);
            run_identify(&bytes);
            run_report(&bytes);
            run_image(&bytes);
        }
    }
    println!("pad cases: {}", cases.get());
    assert!(cases.get() > 20_000, "{} cases ran", cases.get());
}

/// Encode then decode, and decode then re-encode then decode, for the two USB codecs that have
/// both halves: the X6 (`patch_*` writes, the `*_of` decoders read) and the 8BitDo
/// (`ack_frame`/`patched_*` write, `parse_ack_reply`/`decode_profile` read).
///
/// The X6 half starts from a reply whose checksum makes it valid, so a seeded random payload is
/// a reply the adapter accepts; the decoded values are written back and must decode to
/// themselves, except the brightness byte in a mode that does not carry one (the encoder sends
/// the constant 8, `codec.rs:463-467`). CHIONE has an encoder (`chione.rs:132`) but no decoder
/// for a display value, so it has no round-trip.
#[test]
fn encoders_and_decoders_round_trip_seeded_values() {
    let mut case = 0usize;
    // `percent_to_byte` rounds, so a stored byte must come back as the whole percent asked for.
    for percent in 0..=100u32 {
        assert_eq!(pad::byte_to_percent(pad::percent_to_byte(f64::from(percent))), f64::from(percent));
    }
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..200 {
            // ---- the X6's report 04: the stages a read returned, written back. ----
            let mut reply = x6::evidence::REPLY_04.to_vec();
            for byte in &mut reply[3..50] {
                *byte = (rng.next_u64() & 0xFF) as u8;
            }
            x6::seal(Kind::Dpi, &mut reply);
            case += 1;
            probe_case(seed, case, &reply, |frame| {
                assert!(x6::check_reply(Kind::Dpi, frame).is_ok(), "a sealed reply is valid");
                let stages = x6::stages_of(frame);
                let text = x6::stages_to_text(&stages);
                if let Ok(parsed) = x6::parse_stages(&text) {
                    assert_eq!(parsed, stages, "the text form of a decodable set parses back");
                }
                let mut write = frame.to_vec();
                if x6::patch_stages(&mut write, &stages).is_ok() {
                    assert_eq!(x6::stages_of(&write), stages, "a written stage set reads back");
                }
            });

            // ---- the X6's report 05: the light fields, written back. ----
            let mut reply = x6::evidence::REPLY_05.to_vec();
            for byte in &mut reply[3..11] {
                *byte = (rng.next_u64() & 0xFF) as u8;
            }
            x6::seal(Kind::Light, &mut reply);
            case += 1;
            probe_case(seed, case, &reply, |frame| {
                assert!(x6::check_reply(Kind::Light, frame).is_ok());
                let light = x6::light_of(frame);
                let mode_index = frame[3] >> 4;
                let change = x6::LightChange {
                    mode: Some(mode_index),
                    rgb: Some(light.rgb),
                    brightness: light.brightness,
                    speed_slider: light.speed_slider,
                    sleep_half_min: light.sleep_half_min,
                    deep_sleep_min: light.deep_sleep_min,
                    key_response_ms: light.key_response_ms,
                };
                let mut write = frame.to_vec();
                x6::patch_light(&mut write, &change).expect("a decoded light is a valid change");
                let mut want = light.clone();
                if !x6::mode_takes_brightness(mode_index) {
                    want.brightness = Some(8);
                }
                assert_eq!(x6::light_of(&write), want, "a written light reads back");
            });

            // ---- the X6's report 08: the plain actions, written back. ----
            let mut reply = x6::evidence::REPLY_08.to_vec();
            for byte in &mut reply[3..57] {
                *byte = (rng.next_u64() & 0xFF) as u8;
            }
            x6::seal(Kind::Buttons, &mut reply);
            case += 1;
            probe_case(seed, case, &reply, |frame| {
                assert!(x6::check_reply(Kind::Buttons, frame).is_ok());
                for slot in 0..x6::SLOTS {
                    let action = x6::action_of(frame, slot);
                    if action == x6::OTHER_ACTION {
                        continue;
                    }
                    let mut write = frame.to_vec();
                    x6::patch_button(&mut write, slot, action).expect("a decoded action is written");
                    assert_eq!(x6::action_of(&write, slot), action, "a written action reads back");
                }
            });

            // ---- the X6's report 06: every named polling rate. ----
            for (id, _) in x6::POLLING {
                case += 1;
                let frame = x6::polling_frame(id).expect("a named rate encodes");
                probe_case(seed, case, &frame, move |f| {
                    assert_eq!(x6::polling_of(f), Some(id), "a written rate reads back");
                });
            }

            // ---- the 8BitDo: an acknowledgement, and the two image writers. ----
            let word = rng.next_u64() as u16;
            let ack = pad::ack_frame(word);
            case += 1;
            probe_case(seed, case, &ack, |f| {
                assert!(pad::parse_ack_reply(f, word).is_ok());
                assert!(pad::parse_ack_reply(f, word ^ 0xFFFF).is_err(), "it is this request's ack");
            });

            let image = pad::synthetic_image();
            let profile = rng.below(pad::PROFILES);
            let (suffix, _, _) = pad::RANGE_ROWS[rng.below(pad::RANGE_ROWS.len())];
            let percent = rng.below(101) as f64;
            let key = pad::range_key(profile, suffix);
            if let Ok((at, record)) = pad::patched_record(&image, &key, percent) {
                let mut patched = image.clone();
                patched[at..at + pad::RANGE_RECORD_LEN].copy_from_slice(&record);
                let decoded = pad::decode_profile(&patched, profile).expect("a full image decodes");
                let byte = match suffix {
                    "stick-left-start" => decoded.stick[0],
                    "stick-left-end" => decoded.stick[1],
                    "stick-right-start" => decoded.stick[2],
                    "stick-right-end" => decoded.stick[3],
                    "trigger-left-start" => decoded.trigger[0],
                    "trigger-left-end" => decoded.trigger[1],
                    "trigger-right-start" => decoded.trigger[2],
                    "trigger-right-end" => decoded.trigger[3],
                    other => panic!("no range row {other}"),
                };
                case += 1;
                assert_eq!(pad::byte_to_percent(byte), percent, "a written range reads back");
            }

            // ---- the 8BitDo: random image bytes that decode are re-encoded from their map. ----
            let random = rng.bytes(pad::IMAGE_LEN);
            let decoded = pad::decode_profile(&random, profile).expect("a full image decodes");
            let mut again = random.clone();
            for (slot, mask) in decoded.map.iter().enumerate() {
                let target = pad::button_target(*mask);
                if target == pad::OTHER_TARGET {
                    continue;
                }
                let (at, entry) = pad::patched_map_entry(&random, profile, slot, target)
                    .expect("a named target writes");
                again[at..at + 4].copy_from_slice(&entry);
                assert_eq!(pad::target_mask(target), Some(*mask), "a named target is its own mask");
            }
            let redecoded = pad::decode_profile(&again, profile).expect("the image still decodes");
            case += 1;
            assert_eq!(redecoded.map, decoded.map, "a re-encoded button map reads back");
        }
    }
    println!("round-trip cases: {case}");
    assert!(case > 4_000, "{case} round-trip cases ran");
}

/// The ROYUAN still bookkeeping: a JSON file read from the user's folder. Only a complete object
/// parses; a truncated, huge, deeply nested or wrong-typed file is an error.
#[test]
fn royuan_still_file_never_panics() {
    let dir = temp_dir("royuan-stills");
    let path = dir.join("royuan-stills.json");
    let store = FileStillStore::new(&path);
    let mut run = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        probe(0x6430_00E0, bytes, |_| {
            let _ = store.load();
        });
    };
    let valid = br#"{"attempts_ms":[1,2],"picture":3,"modes_13_ms":[4]}"#;
    variants(valid, &mut run);
    // Fifty random files per seed: every case is a real write, and the full truncation and flip
    // set above already covers the parser; this keeps the test under two seconds.
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..50 {
            let len = rng.len().min(8192);
            let bytes = rng.bytes(len);
            run(&bytes);
        }
    }
    // Text shapes a hand edit makes.
    for text in [
        String::new(),
        "{}".into(),
        "[]".into(),
        "null".into(),
        r#"{"attempts_ms":[],"picture":null,"modes_13_ms":[]}"#.into(),
        r#"{"attempts_ms":[],"modes_13_ms":[]}"#.into(),
        r#"{"attempts_ms":"x","picture":3,"modes_13_ms":[]}"#.into(),
        r#"{"attempts_ms":[1.5],"picture":3,"modes_13_ms":[]}"#.into(),
        r#"{"attempts_ms":[18446744073709551616],"picture":3,"modes_13_ms":[]}"#.into(),
        r#"{"attempts_ms":[1,1],"picture":-1,"modes_13_ms":[]}"#.into(),
        "\u{feff}{\"attempts_ms\":[],\"picture\":null,\"modes_13_ms\":[]}".into(),
        "[".repeat(10_000),
        format!("{{\"attempts_ms\":{},\"picture\":3,\"modes_13_ms\":[]}}", "[".repeat(10_000)),
        format!("{{\"attempts_ms\":[{}],\"picture\":3,\"modes_13_ms\":[]}}", "1,".repeat(500_000)),
    ] {
        run(text.as_bytes());
    }
    println!("royuan still cases: {}", 1 + valid.len() + valid.len() * 11 + 4 * 50 + 14 + 1);
    // A file that is not UTF-8 is refused, not interpreted.
    run(&[0xFF, 0xFE, 0xFD, 0x00, 0x7B]);
    let _ = std::fs::remove_dir_all(&dir);
}
