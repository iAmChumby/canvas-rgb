//! #1205: a pad whose image says mode 1 (DInput) is never written.
//!
//! The pad keeps one stored profile per mode, and a commit goes to the XInput one unless the host
//! asked for the other, which canvas-rgb does not do yet. One test for each write path, each
//! counting what the fake pad was sent.

use std::sync::Arc;
use std::time::Duration;

use canvas_proto::color::Rgb8;
use canvas_proto::props::{PropValue, Props};
use canvas_proto::traits::{AdapterError, DeviceAdapter as _};

use super::probe::ProfileCapture;
use super::*;
use crate::fake_pad::{self, FakePad};

const WORDS: &str = "This controller is in DirectInput mode. canvas-rgb cannot save to it safely yet.";

fn pace() -> Pace {
    Pace { poll_ms: 1, chunk_pause: Duration::ZERO, write_pause: Duration::ZERO, session_pause: Duration::ZERO }
}

/// `image` with its stored mode set to `mode`.
fn in_mode(mut image: Vec<u8>, mode: u16) -> Vec<u8> {
    image[codec::MODE..codec::MODE + 2].copy_from_slice(&mode.to_le_bytes());
    image
}

/// A real profile (profile 3 active) in DInput mode.
fn dinput_profile() -> Vec<u8> {
    in_mode(fake_pad::ring_fixture_image(), 1)
}

/// What would have changed the pad: `(write chunks, commits, session starts and ends)`.
fn written(pad: &FakePad) -> (usize, usize, usize) {
    let (_, writes, commits, states) = pad.report_counts();
    (writes, commits, states)
}

const NOTHING: (usize, usize, usize) = (0, 0, 0);

fn adapter_on(pad: &FakePad) -> EightBitDoUltimate2 {
    let mut a = EightBitDoUltimate2::with_opener(Arc::new(pad.clone()));
    a.pace = pace();
    a.set_writes_enabled(true);
    a
}

fn temp_backup(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("canvas-rgb-1205-{tag}-{}-{nanos}.txt", std::process::id()))
}

#[tokio::test]
async fn a_field_write_to_a_dinput_pad_sends_nothing_1205() {
    for (key, value) in [
        ("profile-1-stick-left-start", PropValue::Number(10.0)),
        ("profile-3-paddle-1", PropValue::Choice("a".into())),
    ] {
        let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.expect("a DInput profile is still read");
        let err = a.write_settings(&id, &Props::from([(key.to_string(), value)])).await.unwrap_err();
        assert_eq!(written(&pad), NOTHING, "{key}: {err}");
        assert!(matches!(&err, AdapterError::Protocol(m) if m == WORDS), "{key}: {err:?}");
        assert_eq!(pad.image(), dinput_profile());
    }
}

/// The pad was read in XInput mode and restarted in DInput mode since: the values the adapter
/// holds are old, and the pad's own answer decides.
#[tokio::test]
async fn a_field_write_after_the_pad_restarted_in_dinput_mode_sends_nothing_1205() {
    let pad = FakePad::with_image(fake_pad::ring_fixture_image(), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    pad.set_image(dinput_profile());
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(10.0))]);
    let err = a.write_settings(&id, &change).await.unwrap_err();
    assert_eq!(written(&pad), NOTHING, "{err}");
    assert!(matches!(&err, AdapterError::Protocol(m) if m == WORDS), "{err:?}");
    assert!(a.describe(&id).await.unwrap().read_only.iter().any(|k| k == "profile-1-stick-left-start"));
}

#[tokio::test]
async fn a_ring_write_to_a_dinput_pad_sends_nothing_1205() {
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let handle = VendorHandle::new();
    handle.open_with(pad.open_vendor(Personality::XInput).unwrap().unwrap());
    handle.set_writes_enabled(true);
    handle.set_idle_source(Arc::new(|| Duration::from_secs(60)));
    let mut rings = ring::RingLightAdapter::without_store(handle).without_pauses();
    let red = vec![Rgb8::new(255, 0, 0); ring::RING_LEDS];
    let result = rings.write_frame(&ring::ring_device_id(), &red).await;
    assert_eq!(written(&pad), NOTHING, "{result:?}");
    result.expect("a held frame is not a failure");
    assert_eq!(rings.status().last_sent_ms, None, "nothing was sent");
    assert_eq!(pad.image(), dinput_profile());
}

#[tokio::test]
async fn creating_a_profile_on_a_blank_dinput_pad_sends_nothing_1205() {
    for dry_run in [false, true] {
        let blank = fake_pad::blank_profile_image();
        let pad = FakePad::with_image(blank.clone(), Personality::XInput);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        assert!(a.read_settings(&id).await.is_err());
        assert!(!a.can_create_profile(), "no Create a profile is offered");
        let path = temp_backup("create");
        let result = a.create_profile(&id, &path, dry_run).await;
        assert_eq!(written(&pad), NOTHING, "dry run {dry_run}: {result:?}");
        assert!(matches!(&result, Err(AdapterError::Protocol(m)) if m == WORDS), "dry run {dry_run}: {result:?}");
        assert!(!path.exists(), "nothing to keep a copy for");
        assert_eq!(pad.image(), blank);
    }
}

#[test]
fn a_restore_to_a_dinput_pad_sends_nothing_1205() {
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let mut saved = dinput_profile();
    saved[codec::NAME] ^= 0x01;
    let result = ring::restore_exact(&mut pad.vendor(), pace(), &saved);
    assert_eq!(written(&pad), NOTHING, "{result:?}");
    assert!(matches!(&result, Err(AdapterError::Protocol(m)) if m == WORDS), "{result:?}");
}

/// The write of one record, which every ring write and every restore goes through.
#[test]
fn a_record_write_to_a_dinput_pad_sends_nothing_1205() {
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let result = ring::put_bytes(&mut pad.vendor(), pace(), codec::SINGLE, &[0u8; 8]).map_err(|e| format!("{e:?}"));
    assert_eq!(written(&pad), NOTHING, "{result:?}");
    assert!(result.unwrap_err().contains("DirectInput mode"));
}

/// `ring_s3`: the tool that writes the rings from a checkout.
#[test]
fn the_ring_tool_sends_nothing_to_a_dinput_pad_1205() {
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let mut say = |_: &str| {};
    let mut backup = |_: &ProfileCapture| Ok(());
    let mut hold = || Ok(());
    let mut io = s3::S3Io { say: &mut say, backup: &mut backup, hold: &mut hold };
    let opts = s3::S3Options { pattern: s3::Pattern::Red, order: ring::ByteOrder::Bgr, expect_profile: 2 };
    let result = s3::run(&mut pad.vendor(), pace(), &opts, &mut io);
    assert_eq!(written(&pad), NOTHING, "{result:?}");
    assert!(matches!(&result, Err(AdapterError::Protocol(m)) if m == WORDS), "{result:?}");
}

/// `ring_s3 --restore-from`: to a DInput pad, and with a copy made in another mode. A blank
/// DInput copy put back on an XInput pad would erase the XInput profile.
#[test]
fn restore_from_refuses_a_dinput_pad_and_a_copy_of_another_mode_1205() {
    let blank_dinput = fake_pad::blank_profile_image();
    let xinput = fake_pad::ring_fixture_image();
    for (what, held, copy) in [
        ("a DInput pad, its own blank copy", dinput_profile(), blank_dinput.clone()),
        ("an XInput pad, a blank DInput copy", xinput.clone(), blank_dinput),
        ("an XInput pad, a DInput profile", xinput.clone(), dinput_profile()),
        ("a DInput pad, an XInput copy", dinput_profile(), xinput),
    ] {
        let pad = FakePad::with_image(held.clone(), Personality::XInput);
        let backup = fake_pad::capture_of(&copy, Personality::XInput);
        let mut said = Vec::new();
        let result = s3::restore_backup(&mut pad.vendor(), pace(), &backup, &mut |l| said.push(l.to_string()));
        assert_eq!(written(&pad), NOTHING, "{what}: {result:?}");
        assert!(result.is_err(), "{what}");
        assert_eq!(pad.image(), held, "{what}");
        assert!(!said.iter().any(|l| l.contains("writing back")), "{what}: {said:?}");
    }
}

/// XInput mode is written as before.
#[tokio::test]
async fn an_xinput_pad_is_still_written_1205() {
    let pad = FakePad::with_image(fake_pad::ring_fixture_image(), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(50.0))]);
    a.write_settings(&id, &change).await.unwrap();
    assert_eq!(written(&pad), (1, 1, 2));

    let blank = in_mode(fake_pad::blank_profile_image(), 3);
    let pad = FakePad::with_image(blank, Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    assert!(a.read_settings(&id).await.is_err());
    assert!(a.can_create_profile());
    let path = temp_backup("xinput");
    assert_eq!(a.create_profile(&id, &path, false).await.unwrap(), "XInput");
    assert!(written(&pad).0 > 0 && written(&pad).1 == 1);
    let _ = std::fs::remove_file(&path);
}
