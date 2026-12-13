//! Seeded, bounded tests for the preview sockets' data, with no socket (#669).
//!
//! There is no inbound parser to fuzz: all three loops discard an incoming text or binary
//! message (`api/preview.rs:138-145`, `:289-292`, `:409-412`). The data that crosses the socket
//! is the daemon's own, encoded by `index_message` and `encode_light_frame` (`:206-234`); both
//! are fuzzed here against a decoder written from the documented wire shape.

use canvas_daemon::api::preview::{encode_light_frame, index_message};
use canvas_proto::traits::LightFrame;
use canvas_proto::Rgb8;

const SEEDS: [u64; 4] = [0x0669_0001, 0x0669_0002, 0x0669_0003, 0x0669_0004];

/// SplitMix64, fixed so a failure replays from its seed.
struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    fn byte(&mut self) -> u8 {
        (self.next_u64() & 0xFF) as u8
    }
}

/// Decodes a frame the way the editor does (`app/web/src/lib/preview.ts`): `u16 LE index`,
/// `u16 LE count`, then `count` triples, repeated to the end. A short record is a failure.
fn decode_frame(bytes: &[u8]) -> Vec<(u16, Vec<Rgb8>)> {
    let mut records = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        assert!(at + 4 <= bytes.len(), "a frame ended inside a header: {} bytes at {at}", bytes.len());
        let index = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let count = usize::from(u16::from_le_bytes([bytes[at + 2], bytes[at + 3]]));
        at += 4;
        assert!(at + count * 3 <= bytes.len(), "a frame declared {count} colours with {} bytes left", bytes.len() - at);
        let colors = (0..count)
            .map(|i| Rgb8 { r: bytes[at + 3 * i], g: bytes[at + 3 * i + 1], b: bytes[at + 3 * i + 2] })
            .collect();
        at += count * 3;
        records.push((index, colors));
    }
    records
}

/// A light id a hand edit or another program could write into `lights.json`.
fn hostile_id(rng: &mut Rng, at: usize) -> String {
    match rng.below(5) {
        0 => format!("light-{at}\"quoted\\back\0nul"),
        1 => format!("light-{at} café 灯"),
        2 => String::new(),
        3 => format!("light-{at}#zone/../"),
        _ => "x".repeat(rng.below(200)),
    }
}

fn probe(seed: u64, case: usize, f: impl FnOnce()) {
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no text".into());
        panic!("preview case panicked: seed {seed:#x}, case {case}: {message}");
    }
}

/// The index is a JSON object of decimal indices to light ids in `lights.json` order, and
/// `encode_light_frame` emits exactly the documented records: a known id becomes its index, a
/// count (capped at `u16::MAX`) and the colours; an unknown id is left out with `missing` set.
#[test]
fn the_index_and_the_light_frames_carry_exactly_the_documented_records() {
    let mut case = 0usize;
    let mut index_cases = 0usize;
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..80 {
            let ids: Vec<String> = (0..1 + rng.below(8)).map(|at| hostile_id(&mut rng, at)).collect();
            let message = index_message(&ids);
            index_cases += 1;
            probe(seed, index_cases, || {
                let value: serde_json::Value = serde_json::from_str(&message).expect("the index is JSON");
                let object = value.as_object().expect("the index is an object");
                assert_eq!(object.len(), ids.len(), "one key per light");
                for (at, id) in ids.iter().enumerate() {
                    assert_eq!(
                        object.get(&at.to_string()).and_then(|v| v.as_str()),
                        Some(id.as_str()),
                        "index {at} names its light"
                    );
                }
            });
            let mut lights: Vec<(String, Vec<Rgb8>)> = Vec::new();
            let mut missing = false;
            for at in 0..rng.below(6) {
                let known = rng.below(3) != 0;
                let id = if known { ids[rng.below(ids.len())].clone() } else { format!("gone-{at}") };
                missing |= !known;
                let color_count = match rng.below(12) {
                    0 => 0,
                    1 => 1,
                    2 => usize::from(u16::MAX),
                    3 => usize::from(u16::MAX) + 1,
                    4 => 70_000,
                    _ => rng.below(16),
                };
                let colors = (0..color_count).map(|_| Rgb8 { r: rng.byte(), g: rng.byte(), b: rng.byte() }).collect();
                lights.push((id, colors));
            }
            let frame = LightFrame { lights: lights.clone() };
            let (bytes, got_missing) = encode_light_frame(&frame, &ids);
            case += 1;
            probe(seed, case, || {
                assert_eq!(got_missing, missing, "a light the index lacks is reported");
                let mut expected = Vec::new();
                for (id, colors) in &lights {
                    let Some(index) = ids.iter().position(|known| known == id) else { continue };
                    let count = colors.len().min(usize::from(u16::MAX));
                    expected.push((index as u16, colors[..count].to_vec()));
                }
                assert_eq!(decode_frame(&bytes), expected, "the frame holds exactly the index's records");
            });
        }
    }
    println!("index cases: {index_cases}, light frame cases: {case}");
    assert!(case > 300 && index_cases > 300, "{case} frame and {index_cases} index cases ran");
}
