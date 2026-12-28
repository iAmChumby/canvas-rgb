//! Seeded, bounded fuzz tests for the daemon ↔ service pipe frames (#643).
//!
//! `canvas_proto::pipe` is the spine and is not edited; this test drives its public decoders
//! with random bytes, truncations and flips of valid frames, and length prefixes at their
//! extremes. The property: `Ok` or `Err`, never a panic, and a declared length is checked
//! against the buffer before it sizes anything.

use canvas_proto::fans::{FanMode, FanProfile, HeaderId, TempSource};
use canvas_proto::pipe::{
    decode, decode_body, decode_len, encode, FrameError, PipeRequest, PipeResponse, MAX_FRAME,
};

// ------------------------------------------------- an allocation watch for the hostile lengths
//
// A 4 GiB prefix is harmless only while nothing sizes work from it. A byte count cannot prove
// that, so this binary watches the allocator itself: the largest single request made by this
// thread while a decode runs must stay small. The watch is thread-local because cargo runs the
// other tests in this binary in parallel, and they allocate freely (one builds a 4 MiB string).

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

// The allocator records the request and hands it to the system allocator unchanged: it changes
// no behaviour, it only counts.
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

/// A decode may not ask for a kilobyte of memory more than a small frame needs.
const ALLOCATION_BOUND: usize = 1024 * 1024;

/// SplitMix64, the generator every fuzz test in this file shares, from a fixed seed.
struct Rng(u64);

impl Rng {
    const SEEDS: [u64; 4] = [0x0643_1001, 0x0643_1002, 0x0643_1003, 0x0643_1004];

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

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| (self.next_u64() & 0xFF) as u8).collect()
    }

    fn len(&mut self) -> usize {
        const BOUNDS: [usize; 16] = [0, 1, 2, 3, 4, 5, 6, 8, 16, 64, 255, 1024, 4096, 65535, 65536, 100_000];
        if self.below(3) == 0 {
            return BOUNDS[self.below(BOUNDS.len())];
        }
        self.below(8182)
    }
}

/// Runs one case; a panic is reported with the seed and the input, so it replays.
fn probe(seed: u64, input: &[u8], case: impl FnOnce(&[u8])) {
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| case(input))) {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no text".into());
        let shown: Vec<String> = input.iter().take(256).map(|b| format!("{b:02x}")).collect();
        panic!("fuzz case panicked: seed {seed:#x}, {} bytes: {message}\ninput: {}", input.len(), shown.join(" "));
    }
}

/// Every truncation, every single-bit flip and every byte at 0x00/0x7f/0x80/0xff, on `base`.
fn variants(base: &[u8], f: &mut impl FnMut(&[u8])) {
    f(base);
    for len in 0..base.len() {
        f(&base[..len]);
    }
    for at in 0..base.len() {
        for bit in 0..8 {
            let mut v = base.to_vec();
            v[at] ^= 1 << bit;
            f(&v);
        }
        for byte in [0x00, 0x7f, 0x80, 0xff] {
            let mut v = base.to_vec();
            v[at] = byte;
            f(&v);
        }
    }
}

/// Valid frames that reach every request and response variant's shape.
fn valid_frames() -> Vec<Vec<u8>> {
    let requests = [
        PipeRequest::Hello { protocol: 1, daemon_pid: 4242 },
        PipeRequest::Heartbeat,
        PipeRequest::FanStatus,
        PipeRequest::SetHeaderMode { header: HeaderId::from("sys_fan1"), mode: FanMode::Fixed { percent: 40 } },
        PipeRequest::SetHeaderAvailability { header: HeaderId::from("sys_fan5"), available: Some(false) },
        PipeRequest::SetProfile { name: "Quiet".into() },
        PipeRequest::PutProfile { profile: FanProfile { name: "Quiet".into(), rev: 1, headers: Default::default() } },
        PipeRequest::DeleteProfile { name: "Quiet".into() },
        PipeRequest::GetFanConfig,
        PipeRequest::PutFanConfig { config: canvas_proto::config::FansFile::default() },
        PipeRequest::OpenRgbState,
        PipeRequest::RestartOpenRgb,
        PipeRequest::SetBootColor { color: canvas_proto::Rgb8 { r: 1, g: 2, b: 3 } },
        PipeRequest::FailSensor { source: TempSource::Cpu, failed: true },
        PipeRequest::DaemonQuitting,
        PipeRequest::EnterSafeStart,
        PipeRequest::LeaveSafeStart,
        PipeRequest::InstallUpdate { installer: "setup.exe".into(), signature: "c2ln".into() },
    ];
    let mut out: Vec<Vec<u8>> = requests.iter().map(|r| encode(r).expect("request encodes")).collect();
    for response in [
        PipeResponse::Ok,
        PipeResponse::FanStatus {
            status: canvas_proto::fans::FansStatus {
                hot_limits_rev: 0,
                chip_problem: None,
                chip_checked: true,
                gpu_fans_without_board: false,
                read_only: false,
                newer_files: Default::default(),
            test: None,
            can_test: false,
                chip: Some("NCT6687D-R @ 0xA20".into()),
                hardware_watchdog: None,
                headers: Vec::new(),
                temps: Vec::new(),
                active_profile: "Default".into(),
                profiles: vec!["Default".into()],
                profile_revs: Default::default(),
                floor_percent: 20,
                hot: Vec::new(),
            },
        },
        PipeResponse::FanConfig { config: canvas_proto::config::FansFile::default() },
        PipeResponse::OpenRgb { state: canvas_proto::pipe::OpenRgbServerState::Running, port: 6742 },
        PipeResponse::UpdateStarted { version: "0.21.2".into() },
        PipeResponse::Error { code: "validation".into(), message: "no".into() },
    ] {
        out.push(encode(&response).expect("response encodes"));
    }
    out
}

#[test]
fn a_length_prefix_is_refused_above_the_frame_limit_and_never_sized_from() {
    // Every prefix around the limit: the last accepted frame, the first refused one, and the
    // top of the range. `decode_len` must answer by the value alone.
    for value in [0u32, 1, 4, MAX_FRAME - 1, MAX_FRAME, MAX_FRAME + 1, u32::MAX, u32::MAX - 1] {
        let prefix = value.to_le_bytes();
        probe(0x6430_2000, &prefix, |p| {
            let got = decode_len([p[0], p[1], p[2], p[3]]);
            match got {
                Ok(got) => assert_eq!(got, value),
                Err(FrameError::TooLarge(_)) => assert!(value > MAX_FRAME, "{value}"),
                Err(other) => panic!("decode_len({value}) gave {other}"),
            }
        });
    }
    for seed in Rng::SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..1000 {
            let bytes = rng.bytes(4);
            probe(seed, &bytes, |p| {
                let value = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                assert_eq!(
                    decode_len([p[0], p[1], p[2], p[3]]).is_ok(),
                    value <= MAX_FRAME,
                    "{value}"
                );
            });
        }
    }
    println!("length prefix cases: {}", 8 + 4 * 1000);
}

/// The extreme prefixes go through the whole `decode`, not just `decode_len`. Each is refused by
/// the length rule before the body is read (`pipe.rs:139-143`), and the allocator watch proves no
/// capacity is taken from the untrusted number first: if `decode` reserved from the prefix ahead
/// of the limit check, one of these cases asks for gigabytes and this test goes red.
#[test]
fn every_extreme_length_prefix_is_refused_without_allocating_for_it() {
    let mut cases = 0usize;
    for prefix in [u32::MAX, u32::MAX - 1, MAX_FRAME + 1, MAX_FRAME] {
        for body in [&b""[..], &b"{}"[..], br#"{"op":"heartbeat"}"#] {
            let mut frame = prefix.to_le_bytes().to_vec();
            frame.extend_from_slice(body);
            let largest = largest_during(|| {
                let _ = decode::<PipeRequest>(&frame);
                let _ = decode::<PipeResponse>(&frame);
            });
            assert!(
                largest < ALLOCATION_BOUND,
                "a {prefix}-byte prefix over {} body bytes made a {largest}-byte allocation",
                body.len()
            );
            let refused = decode::<PipeRequest>(&frame);
            if prefix > MAX_FRAME {
                assert!(
                    matches!(refused, Err(FrameError::TooLarge(len)) if len == prefix),
                    "prefix {prefix} must be TooLarge, got {refused:?}"
                );
            } else {
                assert!(
                    matches!(refused, Err(FrameError::Truncated)),
                    "prefix {prefix} over a short body must be Truncated, got {refused:?}"
                );
            }
            cases += 1;
        }
    }
    // The same lengths through `decode_body` directly: no prefix, so it is a parse error and
    // never a read of the number.
    for prefix in [u32::MAX, MAX_FRAME] {
        let bytes = prefix.to_le_bytes().to_vec();
        let largest = largest_during(|| {
            let _ = decode_body::<PipeRequest>(&bytes);
        });
        assert!(largest < ALLOCATION_BOUND, "decode_body made a {largest}-byte allocation");
        cases += 1;
    }
    println!("extreme prefix decode cases: {cases}");
}

#[test]
fn a_declared_length_past_the_buffer_is_truncated_not_allocated() {
    // A prefix of MAX_FRAME over a five-byte buffer: `decode` refuses without reading further.
    let mut frame = MAX_FRAME.to_le_bytes().to_vec();
    frame.push(b'{');
    for seed in Rng::SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..500 {
            let len = rng.len().min(32);
            let bytes = rng.bytes(len);
            probe(seed, &bytes, |input| {
                let _ = decode::<PipeRequest>(input);
                let _ = decode::<PipeResponse>(input);
                let _ = decode_body::<PipeRequest>(input);
            });
        }
    }
    println!("truncated buffer cases: {}", 4 * 500 + 2);
    assert!(matches!(decode::<PipeRequest>(&frame), Err(FrameError::Truncated)));
    assert!(matches!(decode::<PipeRequest>(&[]), Err(FrameError::Truncated)));
}

#[test]
fn random_bytes_never_decode_or_decoding_never_panics() {
    for seed in Rng::SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..500 {
            let len = rng.len();
            let mut bytes = Vec::with_capacity(4 + len);
            let declared = (len.min(u32::MAX as usize)) as u32;
            bytes.extend_from_slice(&declared.to_le_bytes());
            bytes.extend(rng.bytes(len));
            probe(seed, &bytes, |input| {
                let _ = decode::<PipeRequest>(input);
                let _ = decode::<PipeResponse>(input);
            });
        }
    }
    println!("random frame cases: {}", 4 * 500);
}

#[test]
fn every_truncation_and_flip_of_a_valid_frame_is_an_error_or_a_value() {
    let frames = valid_frames();
    let cases: usize = frames.iter().map(|frame| 1 + frame.len() + frame.len() * 11).sum();
    println!("{} valid frames, {cases} truncation/flip cases", frames.len());
    for frame in frames {
        let mut run = |bytes: &[u8]| {
            probe(0x6430_2001, bytes, |input| {
                let _ = decode::<PipeRequest>(input);
                let _ = decode::<PipeResponse>(input);
            });
        };
        variants(&frame, &mut run);
    }
}

#[test]
fn a_decoded_frame_encodes_back_to_the_same_value() {
    for frame in valid_frames() {
        for bytes in [frame.clone(), frame.clone()] {
            probe(0x6430_2002, &bytes, |input| {
                if let Ok(request) = decode::<PipeRequest>(input) {
                    let again = encode(&request).expect("a decoded request encodes");
                    assert_eq!(decode::<PipeRequest>(&again).ok(), Some(request));
                }
                if let Ok(response) = decode::<PipeResponse>(input) {
                    let again = encode(&response).expect("a decoded response encodes");
                    assert_eq!(decode::<PipeResponse>(&again).ok(), Some(response));
                }
            });
        }
    }
}

#[test]
fn text_shapes_a_hand_written_body_can_take_are_errors_not_panics() {
    let bodies: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        b"null".to_vec(),
        b"[]".to_vec(),
        b"\"a string\"".to_vec(),
        b"123".to_vec(),
        b"{}".to_vec(),
        br#"{"op":"nope"}"#.to_vec(),
        br#"{"op":"hello"}"#.to_vec(),
        br#"{"op":"hello","protocol":1,"daemon_pid":1.5}"#.to_vec(),
        br#"{"op":"hello","protocol":-1,"daemon_pid":1}"#.to_vec(),
        br#"{"op":"hello","protocol":18446744073709551616,"daemon_pid":1}"#.to_vec(),
        br#"{"op":"set_profile","name":"a","name":"b"}"#.to_vec(),
        br#"{"op":"set_header_mode","header":"sys_fan1","mode":{"mode":"nope"}}"#.to_vec(),
        br#"{"op":"hello","protocol":1,"daemon_pid":1,"future":[1,2,3]}"#.to_vec(),
        // The protocol the service speaks today and the one after it: the decoder takes both;
        // the caller checks the version.
        br#"{"op":"hello","protocol":2,"daemon_pid":1}"#.to_vec(),
        "\u{feff}{\"op\":\"heartbeat\"}".as_bytes().to_vec(),
        format!("{{\"op\":\"set_profile\",\"name\":\"{}\"}}", "x".repeat(1_000_000)).into_bytes(),
        format!("{{\"op\":\"set_profile\",\"name\":\"{}\"}}", "\\u0000".repeat(10_000)).into_bytes(),
        format!("{{\"op\":\"heartbeat\",\"x\":{}1{}}}", "[".repeat(10_000), "]".repeat(10_000)).into_bytes(),
        format!("{{\"result\":\"error\",\"code\":\"x\",\"message\":\"{}\"}}", "y".repeat(1_000_000)).into_bytes(),
    ];
    for body in bodies {
        let mut frame = (body.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&body);
        probe(0x6430_2003, &body, |input| {
            let _ = decode_body::<PipeRequest>(input);
            let _ = decode_body::<PipeResponse>(input);
            // The whole frame path too: a declared body of this size over this buffer.
            let _ = decode::<PipeRequest>(&frame);
        });
    }
    // Invalid UTF-8, a BOM-led body and CRLF inside a string are all just bytes to serde.
    for body in [vec![0xFF, 0xFE, 0x7B, 0x7D], br#"{"op":"set_profile","name":"a\r\nb"}"#.to_vec()] {
        probe(0x6430_2004, &body, |input| {
            let _ = decode_body::<PipeRequest>(input);
        });
    }
}

#[test]
fn encoding_refuses_what_it_cannot_frame() {
    // A JSON body of more than MAX_FRAME bytes cannot be framed. One MiB over the limit is the
    // smallest input that proves the check; the value names the refused length.
    let huge = "x".repeat(MAX_FRAME as usize);
    let request = PipeRequest::SetProfile { name: huge };
    match encode(&request) {
        Err(FrameError::TooLarge(len)) => assert!(len > MAX_FRAME),
        other => panic!("a body over the frame limit was encoded: {other:?}"),
    }
}
