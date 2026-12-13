//! Seeded, bounded fuzz tests for the OpenRGB wire format (#643).
//!
//! The controller-data layout is the largest structure this app reads from outside bytes: string
//! lengths, mode/zone/LED/colour counts, matrix lengths and a size prefix that counts itself. The
//! property: `Ok` or `Err`, never a panic, and every count is checked against the bytes present
//! before it sizes work.

use crate::fuzz_support::{probe, variants, Rng, SEEDS};
use crate::protocol::{
    controller_count_payload, decode_controller_count, decode_header, WireController, WireMode,
    WireSegment, WireZone, HEADER_LEN, MATRIX_GAP, UPDATE_LEDS,
};
use canvas_proto::Rgb8;

// ------------------------------------------------- an allocation watch for the hostile lengths
//
// The OpenRGB size field and controller count are the other numbers a server chooses for us. The
// decoders refuse them before reading further, and this watch proves nothing sizes from them: the
// largest single request this thread makes while a decode runs stays small. It is thread-local
// because the lib test binary runs the other tests in parallel.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Counting;

thread_local! {
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

impl Counting {
    fn note(size: usize) {
        if WATCHING.try_with(Cell::get).unwrap_or(false) {
            let _ = LARGEST.try_with(|largest| largest.set(largest.get().max(size)));
        }
    }
}

// It records the request and hands it to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::note(layout.size());
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::note(layout.size());
        System.alloc_zeroed(layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::note(new_size);
        System.realloc(ptr, layout, new_size)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

struct Watch;

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = WATCHING.try_with(|watching| watching.set(false));
    }
}

/// The largest single allocation this thread made while `case` ran.
fn largest_during(case: impl FnOnce()) -> usize {
    LARGEST.with(|largest| largest.set(0));
    WATCHING.with(|watching| watching.set(true));
    let watch = Watch;
    case();
    drop(watch);
    LARGEST.with(Cell::get)
}

/// A decode may not ask for a kilobyte of memory more than a small payload needs.
const ALLOCATION_BOUND: usize = 1024 * 1024;

/// A valid controller-data payload for `version`: one mode, one zone (a matrix and a segment),
/// two LEDs, colours and the protocol 6 tail, so every field of the layout is reachable.
fn wire(version: u32) -> Vec<u8> {
    WireController {
        device_type: 5,
        name: "Keyboard".into(),
        vendor: "Epomaker".into(),
        description: "d".into(),
        version: "1".into(),
        serial: "kb".into(),
        location: "HID".into(),
        active_mode: 0,
        modes: vec![WireMode {
            name: "Direct".into(),
            value: 0,
            color_mode: 1,
            colors: vec![Rgb8 { r: 1, g: 2, b: 3 }],
            ..Default::default()
        }],
        zones: vec![WireZone {
            name: "Keys".into(),
            zone_type: 2,
            leds_min: 2,
            leds_max: 2,
            leds_count: 2,
            matrix: Some((2, 2, vec![0, MATRIX_GAP, 1, 2])),
            segments: vec![WireSegment {
                name: "seg".into(),
                segment_type: 1,
                start_index: 0,
                leds_count: 2,
                matrix: Some((1, 2, vec![0, 1])),
                flags: 0,
            }],
            flags: 7,
            active_mode: 0,
            modes: vec![WireMode { name: "Direct".into(), ..Default::default() }],
            display_name: "Keys".into(),
        }],
        leds: vec![("A".into(), 0), ("B".into(), 1)],
        colors: vec![Rgb8 { r: 4, g: 5, b: 6 }; 2],
        led_alt_names: vec!["alt".into()],
        flags: 9,
        display_name: "Board".into(),
        configuration: "{}".into(),
    }
    .encode_for(version)
    .expect("the sample encodes")
}

/// The controller data at protocols 4, 5 and 6: random bytes, every truncation and single
/// bit/byte flip of a valid payload, the size field at its extremes, and the versions a server
/// must never answer.
#[test]
fn openrgb_controller_data_never_panics() {
    let mut cases = 0usize;
    for version in [4u32, 5, 6, 3, 7, u32::MAX] {
        for seed in SEEDS {
            let mut rng = Rng::new(seed);
            for _ in 0..300 {
                let len = rng.len();
                let bytes = rng.bytes(len);
                probe(seed, &bytes, |input| {
                    let _ = WireController::decode(input, version);
                });
                cases += 1;
            }
        }
        let base = wire(version.clamp(4, 6));
        let mut run = |payload: &[u8]| {
            probe(0x6430_00A1, payload, |input| {
                let _ = WireController::decode(input, version);
            });
            cases += 1;
        };
        variants(&base, &mut run);
        // The advertised size is the first field: zero, one, its own length, MAX and MAX-1.
        for value in [0u32, 1, base.len() as u32, 0xFFFF_FFFF, 0xFFFF_FFFE] {
            let mut v = base.clone();
            v[..4].copy_from_slice(&value.to_le_bytes());
            run(&v);
        }
    }
    println!("openrgb controller cases: {cases}");
    assert!(cases > 10_000, "{cases} cases ran");
}

/// The OpenRGB size field and controller count at 4 GiB through the full decoders: each is
/// refused by its own check before anything is sized from it, and the allocator watch proves no
/// request near the untrusted number was made.
///
/// - `WireController::decode` refuses a size that is not the payload's own length
///   (`protocol.rs:250-254`), so a 4 GiB claim on a short payload is an error.
/// - `decode_controller_count` at protocol 6 refuses a count whose id list cannot fit the payload
///   (`protocol.rs:205-209`); at protocol 5 the reply carries no list, so the count is a number
///   and no ids are read (`protocol.rs:204`).
#[test]
fn extreme_openrgb_lengths_are_refused_without_allocating_for_them() {
    let mut cases = 0usize;
    for advertised in [u32::MAX, u32::MAX - 1, 1 << 20] {
        let mut payload = advertised.to_le_bytes().to_vec();
        payload.extend_from_slice(&[0u8; 8]);
        for version in [4u32, 5, 6] {
            let largest = largest_during(|| {
                let _ = WireController::decode(&payload, version);
            });
            assert!(
                largest < ALLOCATION_BOUND,
                "a {advertised}-byte OpenRGB size at protocol {version} made a {largest}-byte allocation"
            );
            assert!(
                WireController::decode(&payload, version).is_err(),
                "a {advertised}-byte size on a {} byte payload must be refused",
                payload.len()
            );
            cases += 1;
        }
    }
    for count in [u32::MAX, u32::MAX - 1, 1 << 20] {
        let mut payload = count.to_le_bytes().to_vec();
        payload.extend_from_slice(&[0u8; 4]);
        let largest = largest_during(|| {
            let _ = decode_controller_count(&payload, 6);
        });
        assert!(
            largest < ALLOCATION_BOUND,
            "a count of {count} made a {largest}-byte allocation"
        );
        assert!(
            decode_controller_count(&payload, 6).is_err(),
            "a count of {count} that cannot fit its id list must be refused"
        );
        let pre_events = decode_controller_count(&payload, 5);
        assert!(
            matches!(pre_events, Ok((got, ref ids)) if got == count && ids.is_empty()),
            "protocol 5 carries no id list, got {pre_events:?}"
        );
        cases += 2;
    }
    println!("extreme OpenRGB length cases: {cases}");
}

/// The controller-count reply: a count that promises more ids than the payload holds must be
/// refused before the ids are sized from it.
#[test]
fn openrgb_controller_count_checks_the_count_against_the_payload() {
    let valid = controller_count_payload(&[7, 9, 12], 6);
    for version in [5u32, 6] {
        let mut run = |payload: &[u8]| {
            probe(0x6430_00A2, payload, |input| {
                if let Ok((count, ids)) = decode_controller_count(input, version) {
                    // Whatever is accepted must account for the ids it returned: before
                    // protocol 6 the reply carries no list, from 6 on it carries all of it.
                    if version >= 6 {
                        assert_eq!(ids.len(), count as usize);
                        assert!(ids.len() <= input.len() / 4);
                    } else {
                        assert!(ids.is_empty());
                    }
                }
            });
        };
        variants(&valid, &mut run);
        for seed in SEEDS {
            let mut rng = Rng::new(seed);
            for _ in 0..200 {
                let len = rng.len().min(64);
                let bytes = rng.bytes(len);
                run(&bytes);
            }
        }
    }
    println!("controller count cases: {}", 2 * (1 + valid.len() + valid.len() * 11 + 4 * 200));
    // A count of u32::MAX with a short payload is an error, never an allocation of that size.
    let mut lying = u32::MAX.to_le_bytes().to_vec();
    lying.extend_from_slice(&[0, 0, 0, 0]);
    assert!(decode_controller_count(&lying, 6).is_err());
}

/// The 16-byte OpenRGB packet header.
#[test]
fn openrgb_packet_header_never_panics() {
    let mut base = [0u8; HEADER_LEN];
    base[..4].copy_from_slice(b"ORGB");
    base[4..8].copy_from_slice(&3u32.to_le_bytes());
    base[8..12].copy_from_slice(&UPDATE_LEDS.to_le_bytes());
    base[12..].copy_from_slice(&2u32.to_le_bytes());
    let mut run = |header: &[u8]| {
        if header.len() < HEADER_LEN {
            return;
        }
        let mut h = [0u8; HEADER_LEN];
        h.copy_from_slice(&header[..HEADER_LEN]);
        probe(0x6430_00A3, header, move |_| {
            let _ = decode_header(&h);
        });
    };
    variants(&base, &mut run);
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..1000 {
            let bytes = rng.bytes(HEADER_LEN);
            run(&bytes);
        }
    }
    println!("header cases: {}", 1 + 16 + 16 * 11 + 4 * 1000);
    // A payload size above the cap is refused.
    let mut too_big = base;
    too_big[12..].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_header(&too_big).is_err());
}
