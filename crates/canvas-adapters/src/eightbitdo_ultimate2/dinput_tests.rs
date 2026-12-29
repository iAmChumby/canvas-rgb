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
    let result = ring::put_bytes(&mut pad.vendor(), pace(), codec::SINGLE, &[0u8; 8], None)
        .map_err(|e| format!("{e:?}"));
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
    assert_eq!(pad.report_counts().0, 36 + 2, "the mode before the session and before the commit");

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

/// Replies to earlier reads that nobody took, from before the pad restarted in DInput mode, are
/// thrown away before the mode is asked: an old "XInput" cannot open the gate.
#[tokio::test]
async fn a_queued_xinput_reply_does_not_open_the_gate_1205() {
    for queued in [1, 12] {
        let pad = FakePad::with_image(fake_pad::ring_fixture_image(), Personality::XInput);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        for _ in 0..queued {
            pad.vendor().send_report(&codec::read_request(0).unwrap()).unwrap();
        }
        pad.set_image(dinput_profile());
        let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(10.0))]);
        let result = a.write_settings(&id, &change).await;
        assert_eq!(written(&pad), NOTHING, "{queued} queued: {result:?}");
        assert!(matches!(&result, Err(AdapterError::Protocol(m)) if m == WORDS), "{queued} queued: {result:?}");
    }
}

/// Every write path, with nothing but `check_mode` in the way: each one has read the pad in XInput
/// mode, so its own checks pass, and the pad is in DInput mode by the time of the write session.
/// With the gate gone, every row sends chunks.
#[tokio::test]
async fn every_write_path_is_stopped_by_the_gate_alone_1205() {
    let xinput = fake_pad::ring_fixture_image();
    let blank = in_mode(fake_pad::blank_profile_image(), 3);
    let fresh = |image: &[u8]| FakePad::with_image(image.to_vec(), Personality::XInput);
    let mut rows: Vec<(&str, (usize, usize, usize))> = Vec::new();

    let pad = fresh(&xinput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    pad.set_image(dinput_profile());
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(10.0))]);
    assert!(a.write_settings(&id, &change).await.is_err());
    rows.push(("a field write", written(&pad)));

    let pad = fresh(&xinput);
    let handle = VendorHandle::new();
    handle.open_with(pad.open_vendor(Personality::XInput).unwrap().unwrap());
    handle.set_writes_enabled(true);
    handle.set_idle_source(Arc::new(|| Duration::from_secs(60)));
    let mut rings = ring::RingLightAdapter::without_store(handle).without_pauses();
    pad.restart_after_reads(36, dinput_profile());
    let green = vec![Rgb8::new(0, 255, 0); ring::RING_LEDS];
    let _ = rings.write_frame(&ring::ring_device_id(), &green).await;
    rows.push(("a ring write", written(&pad)));

    let pad = fresh(&blank);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    assert!(a.read_settings(&id).await.is_err());
    // The blank check read and the read again after the backup.
    pad.restart_after_reads(72, fake_pad::blank_profile_image());
    let path = temp_backup("table");
    assert!(a.create_profile(&id, &path, false).await.is_err());
    let _ = std::fs::remove_file(&path);
    rows.push(("create a profile", written(&pad)));

    let mut saved = xinput.clone();
    saved[codec::NAME] ^= 0x01;
    let pad = fresh(&xinput);
    pad.restart_after_reads(36, dinput_profile());
    assert!(ring::restore_exact(&mut pad.vendor(), pace(), &saved).is_err());
    rows.push(("a restore", written(&pad)));

    let pad = fresh(&xinput);
    pad.restart_after_reads(72, dinput_profile());
    let copy = fake_pad::capture_of(&saved, Personality::XInput);
    assert!(s3::restore_backup(&mut pad.vendor(), pace(), &copy, &mut |_| {}).is_err());
    rows.push(("ring_s3 --restore-from", written(&pad)));

    let pad = fresh(&xinput);
    pad.restart_after_reads(36, dinput_profile());
    let mut say = |_: &str| {};
    let mut backup = |_: &ProfileCapture| Ok(());
    let mut hold = || Ok(());
    let mut io = s3::S3Io { say: &mut say, backup: &mut backup, hold: &mut hold };
    let opts = s3::S3Options { pattern: s3::Pattern::Red, order: ring::ByteOrder::Bgr, expect_profile: 2 };
    assert!(s3::run(&mut pad.vendor(), pace(), &opts, &mut io).is_err());
    rows.push(("ring_s3", written(&pad)));

    let pad = fresh(&dinput_profile());
    assert!(ring::put_bytes(&mut pad.vendor(), pace(), codec::SINGLE, &[0u8; 8], None).is_err());
    rows.push(("one record", written(&pad)));

    let open: Vec<_> = rows.iter().filter(|(_, sent)| *sent != NOTHING).collect();
    assert!(open.is_empty(), "(write chunks, commits, session reports) went to a DInput pad: {open:?}");
}

/// The pad restarts in DInput mode after it has taken the chunks: no commit, and nothing is
/// written back to it.
#[tokio::test]
async fn a_pad_that_restarts_in_dinput_mode_before_the_commit_gets_none_1205() {
    let pad = FakePad::with_image(fake_pad::ring_fixture_image(), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    pad.restart_after_write_chunks(1, dinput_profile());
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(10.0))]);
    let err = a.write_settings(&id, &change).await.unwrap_err();
    assert_eq!(written(&pad), (1, 0, 2), "{err}");
    assert!(err.to_string().contains("it was not saved"), "{err}");

    // The whole ring write, whose failure goes on to the restore.
    let pad = FakePad::with_image(fake_pad::ring_fixture_image(), Personality::XInput);
    let words = ring::pack_ring_colours(&[Rgb8::new(0, 255, 0); ring::RING_LEDS]);
    let prepared = ring::prepare_from(fake_pad::ring_fixture_image(), &words, None).unwrap();
    pad.restart_after_write_chunks(3, dinput_profile());
    let err = ring::put_and_verify(&mut pad.vendor(), pace(), &prepared).unwrap_err().to_string();
    assert_eq!(written(&pad), (3, 0, 2), "{err}");
    assert_eq!(pad.image(), dinput_profile(), "{err}");
}

/// No answer to the mode read before the commit means no commit.
#[tokio::test]
async fn a_pad_that_stops_answering_before_the_commit_gets_none_1205() {
    let pad = FakePad::with_image(fake_pad::ring_fixture_image(), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    // The profile read, then the read ahead of the session, are answered.
    pad.go_silent_after(37);
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(10.0))]);
    let err = a.write_settings(&id, &change).await.unwrap_err();
    assert_eq!(written(&pad), (1, 0, 2), "{err}");
}

/// The ring write of the tests below: the pad's image and what is to be written to it.
fn ring_write() -> (Vec<u8>, ring::Prepared) {
    let image = fake_pad::ring_fixture_image();
    let words = ring::pack_ring_colours(&[Rgb8::new(0, 255, 0); ring::RING_LEDS]);
    (image.clone(), ring::prepare_from(image, &words, None).unwrap())
}

/// A blank XInput pad restarts into its blank DInput store right after the gate read, so every
/// chunk of the new profile goes into the DInput store's memory. None of them holds the mode, so
/// the read before the commit still says DInput.
#[tokio::test]
async fn a_new_profile_is_not_committed_to_a_pad_that_restarted_under_it_1205() {
    let pad = FakePad::with_image(in_mode(fake_pad::blank_profile_image(), 3), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    assert!(a.read_settings(&id).await.is_err());
    // The blank check, the read again after the backup, and the gate.
    pad.restart_after_reads(73, fake_pad::blank_profile_image());
    let path = temp_backup("restart");
    let result = a.create_profile(&id, &path, false).await;
    let _ = std::fs::remove_file(&path);
    assert!(result.is_err());
    assert_eq!((written(&pad).1, written(&pad).2), (0, 2), "{result:?}");
}

/// The DInput store holds what the ring write is making, so only the mode tells the two apart.
#[test]
fn a_twin_dinput_store_gets_no_commit_1205() {
    let (before, prepared) = ring_write();
    let twin = in_mode(prepared.expected(), 1);
    let pad = FakePad::with_image(before, Personality::XInput);
    pad.restart_after_write_chunks(3, twin.clone());
    let err = ring::put_and_verify(&mut pad.vendor(), pace(), &prepared).unwrap_err().to_string();
    assert_eq!(written(&pad), (3, 0, 2), "{err}");
    assert_eq!(pad.image(), twin, "{err}");
}

/// The pad restarts after the first write-back: the whole image is not sent after it.
#[test]
fn the_whole_write_back_is_not_sent_to_a_pad_that_restarted_1205() {
    let (before, prepared) = ring_write();
    let mut other = dinput_profile();
    other[codec::NAME] ^= 0x01;
    let pad = FakePad::with_image(prepared.expected(), Personality::XInput);
    pad.restart_on_next_commit(other.clone());
    let err = ring::restore_exact(&mut pad.vendor(), pace(), &before).unwrap_err().to_string();
    assert_eq!(written(&pad), (3, 1, 2), "{err}");
    assert_eq!(pad.image(), other, "{err}");
    assert!(err.contains("not sent"), "{err}");
}

/// Whether any write chunk the pad was sent covers one of its two mode bytes, and how many chunks
/// there were.
fn over_the_mode(pad: &FakePad) -> (bool, usize) {
    let chunks: Vec<(usize, usize)> = pad
        .sent_reports()
        .iter()
        .filter(|r| r[1] == 0x04 && u16::from_le_bytes([r[2], r[3]]) == codec::REQ_WRITE)
        .map(|r| {
            let at = u32::from_le_bytes([r[14], r[15], r[16], r[17]]) as usize;
            (at, at + u16::from_le_bytes([r[6], r[7]]) as usize)
        })
        .collect();
    let over = chunks.iter().any(|&(from, to)| from < codec::MODE + 2 && to > codec::MODE);
    (over, chunks.len())
}

/// Every write path on a pad in XInput mode, with bytes to put right on both sides of the mode.
#[tokio::test]
async fn no_write_path_sends_the_mode_bytes_1205() {
    let xinput = fake_pad::ring_fixture_image();
    let mut saved = xinput.clone();
    saved[0] ^= 0x01;
    saved[codec::NAME] ^= 0x01;
    let fresh = |image: &[u8]| FakePad::with_image(image.to_vec(), Personality::XInput);
    let mut rows: Vec<(&str, (bool, usize))> = Vec::new();

    let pad = fresh(&xinput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(50.0))]);
    a.write_settings(&id, &change).await.unwrap();
    rows.push(("a field write", over_the_mode(&pad)));

    let (before, prepared) = ring_write();
    let pad = fresh(&before);
    ring::put_and_verify(&mut pad.vendor(), pace(), &prepared).unwrap();
    rows.push(("a ring write", over_the_mode(&pad)));

    let pad = fresh(&in_mode(fake_pad::blank_profile_image(), 3));
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    assert!(a.read_settings(&id).await.is_err());
    let path = temp_backup("mode-bytes");
    a.create_profile(&id, &path, false).await.unwrap();
    let _ = std::fs::remove_file(&path);
    rows.push(("create a profile", over_the_mode(&pad)));

    let pad = fresh(&xinput);
    ring::restore_exact(&mut pad.vendor(), pace(), &saved).unwrap();
    rows.push(("a restore", over_the_mode(&pad)));

    let pad = fresh(&xinput);
    pad.drop_next_commit();
    let how = ring::restore_exact(&mut pad.vendor(), pace(), &saved).unwrap();
    assert_eq!(how, ring::Restored::Whole);
    rows.push(("a whole write-back", over_the_mode(&pad)));

    let pad = fresh(&xinput);
    let copy = fake_pad::capture_of(&saved, Personality::XInput);
    s3::restore_backup(&mut pad.vendor(), pace(), &copy, &mut |_| {}).unwrap();
    rows.push(("ring_s3 --restore-from", over_the_mode(&pad)));

    let pad = fresh(&xinput);
    let mut say = |_: &str| {};
    let mut backup = |_: &ProfileCapture| Ok(());
    let mut hold = || Ok(());
    let mut io = s3::S3Io { say: &mut say, backup: &mut backup, hold: &mut hold };
    let opts = s3::S3Options { pattern: s3::Pattern::Red, order: ring::ByteOrder::Bgr, expect_profile: 2 };
    s3::run(&mut pad.vendor(), pace(), &opts, &mut io).unwrap();
    rows.push(("ring_s3", over_the_mode(&pad)));

    let wrong: Vec<_> = rows.iter().filter(|(_, (over, sent))| *over || *sent == 0).collect();
    assert!(wrong.is_empty(), "(covers the mode bytes, chunks sent): {wrong:?}");
}

/// The pad itself restarted in another mode before the restore: nothing is written to it, also
/// when its other store holds the same profile.
#[test]
fn nothing_is_put_back_on_a_pad_that_restarted_in_another_mode_1205() {
    let mut other = in_mode(fake_pad::real_profile_capture().image, 1);
    other[codec::NAME] ^= 0x01;
    for (what, store) in [("another profile", other), ("the same profile", dinput_profile())] {
        let (_, prepared) = ring_write();
        let pad = FakePad::with_image(fake_pad::ring_fixture_image(), Personality::XInput);
        pad.restart_on_next_commit(store.clone());
        let err = ring::put_and_verify(&mut pad.vendor(), pace(), &prepared).unwrap_err().to_string();
        assert_eq!(written(&pad), (3, 1, 2), "{what}: only the write itself: {err}");
        assert_eq!(pad.image(), store, "{what}");
        assert!(err.contains("may be partly written"), "{what}: {err}");
    }
}
