//! #1205: a save goes to the store of the mode the pad is in, and a write book keeps the mode
//! bytes, never sends a copy to the other store, and withholds the commit when the pad restarted.
//!
//! Every write session sends request `0x14` with the mode the pad's loaded image stores and
//! requires the reply, and checks the mode again right before the commit. The fake pad has two
//! stores, a memory image, a commit target that starts at XInput and changes only with `0x14`, a
//! mode chosen at start and a power cycle that loads memory from the matching store.

use std::sync::Arc;
use std::time::Duration;

use canvas_proto::color::Rgb8;
use canvas_proto::props::{PropValue, Props};
use canvas_proto::traits::{AdapterError, DeviceAdapter as _};

use super::probe::ProfileCapture;
use super::*;
use crate::fake_pad::{self, FakePad};

fn pace() -> Pace {
    Pace { poll_ms: 1, chunk_pause: Duration::ZERO, write_pause: Duration::ZERO, session_pause: Duration::ZERO }
}

/// `image` with its stored mode set to `mode`.
fn in_mode(mut image: Vec<u8>, mode: u16) -> Vec<u8> {
    image[codec::MODE..codec::MODE + 2].copy_from_slice(&mode.to_le_bytes());
    image
}

fn dinput_profile() -> Vec<u8> {
    in_mode(fake_pad::ring_fixture_image(), codec::MODE_DINPUT)
}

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

fn stores_for(pad: &FakePad, mode: u16) -> (Vec<u8>, Vec<u8>) {
    if mode == codec::MODE_DINPUT {
        (pad.dinput_store(), pad.xinput_store())
    } else {
        (pad.xinput_store(), pad.dinput_store())
    }
}

/// What would have changed the pad: `(write chunks, commits, session starts and ends)`.
fn written(pad: &FakePad) -> (usize, usize, usize) {
    let (_, writes, commits, states) = pad.report_counts();
    (writes, commits, states)
}

const NOTHING: (usize, usize, usize) = (0, 0, 0);

/// The ring write of the tests below: the pad's image and what is to be written to it.
fn ring_write() -> (Vec<u8>, ring::Prepared) {
    let image = fake_pad::ring_fixture_image();
    let words = ring::pack_ring_colours(&[Rgb8::new(0, 255, 0); ring::RING_LEDS]);
    (image.clone(), ring::prepare_from(image, &words, None).unwrap())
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

/// A field save in each mode survives the power cycle, went through the pad's own store, and left
/// the other store byte for byte as it was.
#[tokio::test]
async fn a_field_save_in_each_mode_survives_the_power_cycle_and_leaves_the_other_store_alone_1205() {
    for (mode, image) in [
        (codec::MODE_DINPUT, dinput_profile()),
        (codec::MODE_XINPUT, fake_pad::ring_fixture_image()),
    ] {
        let pad = FakePad::with_image(image.clone(), Personality::XInput);
        let (_, other_before) = stores_for(&pad, mode);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        a.write_settings(&id, &Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(40.0))]))
            .await
            .unwrap();
        let expected = pad.image();
        assert_ne!(expected, image, "the write changed the image");
        let (mine, other) = stores_for(&pad, mode);
        assert_eq!(mine, expected, "mode {mode}: the commit went to the pad's own store");
        assert_eq!(other, other_before, "mode {mode}: the other store is untouched");
        let selects = pad.sent_reports_of_word(codec::REQ_PLATFORM_SELECT);
        let select = codec::platform_select_request(mode);
        assert_eq!(selects, vec![select.clone(), select], "mode {mode}: both 0x14 sends carried the image's mode");

        pad.power_cycle();
        assert_eq!(pad.image(), expected, "mode {mode}: the change is there after the power cycle");
        let props = a.read_settings(&id).await.unwrap();
        assert_eq!(props["profile-1-stick-left-start"], PropValue::Number(40.0));
        let (_, other_after) = stores_for(&pad, mode);
        assert_eq!(other_after, other_before, "mode {mode}: other store still untouched");
        assert_eq!(a.change_note(), None, "mode {mode}: the pad kept it");
    }
}

/// A ring write in each mode goes to that mode's store and survives the power cycle.
#[tokio::test]
async fn a_ring_save_in_each_mode_survives_the_power_cycle_and_leaves_the_other_store_alone_1205() {
    for (mode, image) in [
        (codec::MODE_DINPUT, dinput_profile()),
        (codec::MODE_XINPUT, fake_pad::ring_fixture_image()),
    ] {
        let pad = FakePad::with_image(image.clone(), Personality::XInput);
        let (_, other_before) = stores_for(&pad, mode);
        let handle = VendorHandle::new();
        handle.open_with(pad.open_vendor(Personality::XInput).unwrap().unwrap());
        handle.set_writes_enabled(true);
        handle.set_idle_source(Arc::new(|| Duration::from_secs(60)));
        let mut rings = ring::RingLightAdapter::without_store(handle).without_pauses();
        let red = vec![Rgb8::new(255, 0, 0); ring::RING_LEDS];
        rings.write_frame(&ring::ring_device_id(), &red).await.unwrap();
        assert!(rings.status().complete, "mode {mode}: ring write succeeded: {:?}", rings.status());
        let expected = pad.image();
        assert_ne!(expected, image);
        let (mine, other) = stores_for(&pad, mode);
        assert_eq!(mine, expected, "mode {mode}: the ring commit went to the pad's own store");
        assert_eq!(other, other_before, "mode {mode}: the other store is untouched");
        pad.power_cycle();
        assert_eq!(pad.image(), expected, "mode {mode}: the ring change is kept after the power cycle");
    }
}

/// Creating a first profile works in each mode, goes to that mode's store, and survives the power
/// cycle without touching the other store.
#[tokio::test]
async fn creating_a_first_profile_in_each_mode_survives_the_power_cycle_1205() {
    for (mode, blank, name) in [
        (codec::MODE_DINPUT, fake_pad::blank_profile_image(), "DInput"),
        (codec::MODE_XINPUT, fake_pad::blank_profile_for_mode(codec::MODE_XINPUT), "XInput"),
    ] {
        let pad = FakePad::with_image(blank.clone(), Personality::XInput);
        let (_, other_before) = stores_for(&pad, mode);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        assert!(a.read_settings(&id).await.is_err());
        assert!(a.can_create_profile(), "mode {mode}: a first profile is offered");
        let path = temp_backup(&format!("mode-{mode}"));
        assert_eq!(a.create_profile(&id, &path, false).await.unwrap(), name);
        let expected = pad.image();
        assert_eq!(codec::active_profile(&expected), Some(0));
        let (mine, other) = stores_for(&pad, mode);
        assert_eq!(mine, expected, "mode {mode}: the profile went to the pad's own store");
        assert_eq!(other, other_before, "mode {mode}: the other store is untouched");
        pad.power_cycle();
        assert_eq!(pad.image(), expected, "mode {mode}: the profile is there after the power cycle");
        let props = a.read_settings(&id).await.unwrap();
        assert_eq!(props["active-profile"], PropValue::Choice("1".into()));
        let _ = std::fs::remove_file(&path);
    }
}

/// Putting a copy back works in either mode for a copy made in that mode, and a copy still only
/// goes back to a pad in the mode it was made in.
#[test]
fn restoring_a_copy_in_each_mode_uses_its_store_and_cross_mode_stays_refused_1205() {
    let xinput = fake_pad::ring_fixture_image();
    let dinput = dinput_profile();
    for (mode, held, mut copy) in [
        (codec::MODE_DINPUT, dinput.clone(), dinput.clone()),
        (codec::MODE_XINPUT, xinput.clone(), xinput.clone()),
    ] {
        copy[codec::NAME] ^= 0x01; // differs from what the pad holds
        let pad = FakePad::with_image(held, Personality::XInput);
        let (_, other_before) = stores_for(&pad, mode);
        let backup = fake_pad::capture_of(&copy, Personality::XInput);
        let mut said = Vec::new();
        s3::restore_backup(&mut pad.vendor(), pace(), &backup, &mut |l| said.push(l.to_string())).unwrap();
        assert_eq!(pad.image(), copy, "mode {mode}: the copy is back");
        let (mine, other) = stores_for(&pad, mode);
        assert_eq!(mine, copy, "mode {mode}: the restore went to the pad's own store");
        assert_eq!(other, other_before, "mode {mode}: the other store is untouched");
        pad.power_cycle();
        assert_eq!(pad.image(), copy, "mode {mode}: the restored copy survived the power cycle");
    }

    for (what, held, copy) in [
        ("a DInput pad, an XInput copy", dinput.clone(), xinput.clone()),
        ("an XInput pad, a DInput copy", xinput.clone(), dinput.clone()),
    ] {
        let pad = FakePad::with_image(held.clone(), Personality::XInput);
        let (xi, di) = (pad.xinput_store(), pad.dinput_store());
        let backup = fake_pad::capture_of(&copy, Personality::XInput);
        let result = s3::restore_backup(&mut pad.vendor(), pace(), &backup, &mut |_| {});
        assert!(result.is_err(), "{what}: {result:?}");
        assert!(result.unwrap_err().to_string().contains("copy was made in"));
        assert_eq!((pad.xinput_store(), pad.dinput_store()), (xi, di), "{what}: neither store moved");
        assert_eq!(pad.image(), held, "{what}: memory untouched");
    }
}

/// Replies to `0x14`: a missing reply after three tries is allowed in XInput mode (the target
/// starts at XInput), always refused in DInput mode; a wrong or negative reply is always refused.
#[test]
fn platform_select_reply_rules_1205() {
    // XInput missing reply: three sends at the start, three before the commit, then the save goes on.
    let image = fake_pad::ring_fixture_image();
    let pad = FakePad::with_image(image.clone(), Personality::XInput);
    pad.silence_platform_select();
    let (xi, di) = (pad.xinput_store(), pad.dinput_store());
    let result = ring::put_bytes(&mut pad.vendor(), pace(), codec::SINGLE, &[0xAB; 8], Some(codec::MODE_XINPUT));
    assert!(result.is_ok(), "{result:?}");
    let (reads, writes, commits, states) = pad.report_counts();
    assert_eq!((writes, commits, states), (1, 1, 2), "the XInput save went through");
    assert_eq!(reads, 2, "the mode was read before the chunks and before the commit");
    assert_eq!(pad.platform_select_count(), 6, "three sends at the start and three before the commit");
    assert_ne!(pad.xinput_store(), xi, "the save went to the XInput store");
    assert_eq!(pad.dinput_store(), di, "the DInput store is untouched");
    assert_ne!(pad.image(), image, "memory changed");

    // DInput missing reply: three sends, then refused before any chunk.
    let image = dinput_profile();
    let pad = FakePad::with_image(image.clone(), Personality::XInput);
    pad.silence_platform_select();
    let (xi, di) = (pad.xinput_store(), pad.dinput_store());
    let err = ring::put_bytes(&mut pad.vendor(), pace(), codec::SINGLE, &[0xAB; 8], Some(codec::MODE_DINPUT))
        .expect_err("a missing 0x14 reply in DInput mode refuses");
    let SessionError::Refused(e) = err else { panic!("not refused: {err:?}") };
    assert!(
        matches!(&e, AdapterError::Protocol(m)
            if m.contains("did not answer the mode switch") && m.contains("nothing was written")),
        "{e:?}"
    );
    let (reads, writes, commits, states) = pad.report_counts();
    assert_eq!((reads, writes, commits, states), (1, 0, 0, 2), "no chunk and no commit");
    assert_eq!(pad.platform_select_count(), 3, "0x14 was asked three times");
    assert_eq!((pad.xinput_store(), pad.dinput_store()), (xi, di));
    assert_eq!(pad.image(), image);

    // A wrong or negative reply refuses at once in either mode.
    for (mode, image) in [
        (codec::MODE_DINPUT, dinput_profile()),
        (codec::MODE_XINPUT, fake_pad::ring_fixture_image()),
    ] {
        for negative in [false, true] {
            let pad = FakePad::with_image(image.clone(), Personality::XInput);
            if negative {
                pad.negative_platform_select_reply();
            } else {
                pad.wrong_platform_select_reply();
            }
            let (xi, di) = (pad.xinput_store(), pad.dinput_store());
            let err = ring::put_bytes(&mut pad.vendor(), pace(), codec::SINGLE, &[0xAB; 8], Some(mode))
                .expect_err("a wrong or negative 0x14 reply refuses");
            let SessionError::Refused(e) = err else { panic!("mode {mode}: not refused: {err:?}") };
            assert!(
                matches!(&e, AdapterError::Protocol(m)
                    if m.contains("unexpected answer to the mode switch") && m.contains("nothing was written")),
                "mode {mode} negative={negative}: {e:?}"
            );
            let (reads, writes, commits, states) = pad.report_counts();
            assert_eq!((reads, writes, commits, states), (1, 0, 0, 2), "mode {mode} negative={negative}");
            assert_eq!(pad.platform_select_count(), 1, "mode {mode} negative={negative}: no retry");
            assert_eq!((pad.xinput_store(), pad.dinput_store()), (xi, di));
            assert_eq!(pad.image(), image);
        }
    }
}

/// A restart in the same mode after the select or after a chunk resets the pad's write target to
/// XInput; the second select before the commit puts the commit back in its own store, so the
/// other store stays as it was. The read-back of a ring write says the change was not made.
#[tokio::test]
async fn a_same_mode_restart_after_the_select_or_chunks_keeps_the_other_store_1205() {
    // Reviewer probe 1: restart in DInput right after the first 0x14, then a field write.
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let xinput_before = pad.xinput_store();
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    pad.restart_after_select(codec::MODE_DINPUT);
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(50.0))]);
    a.write_settings(&id, &change).await.unwrap();
    assert_eq!(pad.xinput_store(), xinput_before, "restart after select: XInput store untouched");
    assert_eq!(mode_of(&pad.xinput_store()), codec::MODE_XINPUT);
    assert_eq!(mode_of(&pad.dinput_store()), codec::MODE_DINPUT);
    assert_ne!(pad.dinput_store(), dinput_profile(), "the save went to the DInput store");

    // Reviewer probe 2: restart in DInput right after the write chunk, then a field write.
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let xinput_before = pad.xinput_store();
    let dinput_before = pad.dinput_store();
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    pad.restart_after_write_chunks(1, dinput_before.clone());
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(50.0))]);
    a.write_settings(&id, &change).await.unwrap();
    assert_eq!(pad.xinput_store(), xinput_before, "restart after chunks: XInput store untouched");
    assert_eq!(mode_of(&pad.xinput_store()), codec::MODE_XINPUT);
    assert_eq!(pad.dinput_store(), dinput_before, "the pad's old image committed to its own store");

    // A ring write reads its image back, so the lost chunk is reported and the XInput store is
    // still untouched.
    let words = ring::pack_ring_colours(&[Rgb8::new(0, 255, 0); ring::RING_LEDS]);
    let prepared = ring::prepare_from(dinput_profile(), &words, None).unwrap();
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let xinput_before = pad.xinput_store();
    pad.restart_after_write_chunks(1, pad.dinput_store());
    let err = ring::put_and_verify(&mut pad.vendor(), pace(), &prepared).unwrap_err().to_string();
    assert!(err.contains("did not read back as written"), "{err}");
    assert_eq!(pad.xinput_store(), xinput_before, "the XInput store is untouched");
}

/// The pad restarted in the other mode between the check and the commit: the commit is withheld.
#[test]
fn a_pad_restarted_in_the_other_mode_before_the_commit_is_not_committed_1205() {
    for (mode, other, image) in [
        (codec::MODE_DINPUT, codec::MODE_XINPUT, dinput_profile()),
        (codec::MODE_XINPUT, codec::MODE_DINPUT, fake_pad::ring_fixture_image()),
    ] {
        let pad = FakePad::with_image(image.clone(), Personality::XInput);
        let (xi, di) = (pad.xinput_store(), pad.dinput_store());
        pad.restart_after_select(other);
        let mut v = pad.vendor();
        let result = ring::put_bytes(&mut v, pace(), codec::SINGLE, &[0u8; 8], Some(mode_of(&image)));
        let err = result.expect_err("the mode changed, so the commit is withheld");
        let SessionError::Failed(e) = err else { panic!("mode {mode}: not failed: {err:?}") };
        assert!(
            matches!(&e, AdapterError::Protocol(m) if m.contains("changed") && m.contains("not saved")),
            "mode {mode}: {e:?}"
        );
        assert_eq!(pad.report_counts().2, 0, "mode {mode}: no commit went out");
        assert_eq!((pad.xinput_store(), pad.dinput_store()), (xi, di), "mode {mode}: neither store changed");
        assert_eq!(mode_of(&pad.image()), other, "mode {mode}: the pad is in the other mode now");
    }
}

/// The app selected the other store before canvas-rgb came: our `0x14` puts the commit back in
/// the store of the loaded mode.
#[tokio::test]
async fn an_app_selected_store_before_we_came_is_put_right_1205() {
    for (mode, other, image) in [
        (codec::MODE_DINPUT, codec::MODE_XINPUT, dinput_profile()),
        (codec::MODE_XINPUT, codec::MODE_DINPUT, fake_pad::ring_fixture_image()),
    ] {
        let pad = FakePad::with_image(image.clone(), Personality::XInput);
        pad.select_platform_from_other_app(other);
        assert_eq!(pad.commit_target(), other, "the other app selected {other}");
        let (_, other_before) = stores_for(&pad, mode);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        a.write_settings(&id, &Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(40.0))]))
            .await
            .unwrap();
        let expected = pad.image();
        let (mine, untouched) = stores_for(&pad, mode);
        assert_eq!(mine, expected, "mode {mode}: the save went to the loaded mode's store");
        assert_eq!(untouched, other_before, "mode {mode}: the store the app selected is untouched");
        assert_eq!(pad.commit_target(), mode, "mode {mode}: 0x14 set the commit target");
        pad.power_cycle();
        assert_eq!(pad.image(), expected, "mode {mode}: kept after the power cycle");
    }
}

/// A kept save after the power cycle says nothing.
#[tokio::test]
async fn a_kept_save_after_the_power_cycle_says_nothing_1205() {
    for (mode, image) in [
        (codec::MODE_DINPUT, dinput_profile()),
        (codec::MODE_XINPUT, fake_pad::ring_fixture_image()),
    ] {
        let pad = FakePad::with_image(image.clone(), Personality::XInput);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        a.write_settings(&id, &Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(40.0))]))
            .await
            .unwrap();
        a.disconnect().await.unwrap();
        pad.power_cycle();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        assert_eq!(a.change_note(), None, "mode {mode}: the same image says nothing more");
    }
}

/// A real loss: the pad comes back after a new connection in the same mode showing the image from
/// before the save, not the committed one. The note is set and lasts until the app restarts.
#[tokio::test]
async fn a_real_loss_says_the_controller_did_not_keep_the_last_change_1205() {
    for (mode, image) in [
        (codec::MODE_DINPUT, dinput_profile()),
        (codec::MODE_XINPUT, fake_pad::ring_fixture_image()),
    ] {
        let pad = FakePad::with_image(image.clone(), Personality::XInput);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        a.write_settings(&id, &Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(40.0))]))
            .await
            .unwrap();
        assert_eq!(a.change_note(), None, "mode {mode}");
        a.disconnect().await.unwrap();
        // The pad lost the save: it holds the image from before it, same mode.
        pad.set_image(image.clone());
        a.connect().await.unwrap();
        let props = a.read_settings(&id).await.unwrap();
        assert_eq!(a.change_note(), Some(LAST_CHANGE_NOT_KEPT), "mode {mode}");
        assert_eq!(props["profile-1-stick-left-start"], PropValue::Number(codec::byte_to_percent(10)));

        // A new handle (the app restarted) starts without the note.
        let mut restarted = adapter_on(&pad);
        restarted.connect().await.unwrap();
        restarted.read_settings(&id).await.unwrap();
        assert_eq!(restarted.change_note(), None, "mode {mode}: new handle");
    }
}

/// The profile button changes `cur_slot`, which the firmware saves. It must not look like a lost
/// save, pressed before or after the save.
#[tokio::test]
async fn a_profile_button_before_or_after_a_save_is_not_a_lost_change_1205() {
    for (mode, image) in [
        (codec::MODE_DINPUT, dinput_profile()),
        (codec::MODE_XINPUT, fake_pad::ring_fixture_image()),
    ] {
        let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(40.0))]);

        // Before the save: the button moves the slot between the read and the save.
        let pad = FakePad::with_image(image.clone(), Personality::XInput);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        pad.press_profile_button();
        a.write_settings(&id, &change).await.unwrap();
        a.disconnect().await.unwrap();
        pad.power_cycle();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        assert_eq!(a.change_note(), None, "mode {mode}: profile button before the save");

        // After the save: the button moves the slot on the saved image, read now and after a restart.
        let pad = FakePad::with_image(image.clone(), Personality::XInput);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        a.write_settings(&id, &change).await.unwrap();
        pad.press_profile_button();
        a.read_settings(&id).await.unwrap();
        assert_eq!(a.change_note(), None, "mode {mode}: profile button after the save, same connection");
        a.disconnect().await.unwrap();
        pad.power_cycle();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        assert_eq!(a.change_note(), None, "mode {mode}: profile button after the save, after a restart");
    }
}

/// Flipping the switch to the other mode and back is another mode's image, not a lost change.
#[tokio::test]
async fn a_switch_flipped_and_back_is_not_a_lost_change_1205() {
    let image = fake_pad::ring_fixture_image();
    let pad = FakePad::with_image(image.clone(), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    a.write_settings(&id, &Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(40.0))]))
        .await
        .unwrap();
    a.disconnect().await.unwrap();

    // Flip to the DInput position: the blank DInput store loads, a different mode.
    pad.power_cycle_in(codec::MODE_DINPUT);
    a.connect().await.unwrap();
    let err = a.read_settings(&id).await.unwrap_err();
    assert!(err.to_string().contains("no saved profile"), "{err}");
    assert_eq!(a.change_note(), None, "the other mode is somebody else's change");
    a.disconnect().await.unwrap();

    // Flip back to XInput: the save is there, and the remembered commit was forgotten.
    pad.power_cycle_in(codec::MODE_XINPUT);
    a.connect().await.unwrap();
    let props = a.read_settings(&id).await.unwrap();
    assert_eq!(props["profile-1-stick-left-start"], PropValue::Number(40.0));
    assert_eq!(a.change_note(), None);
}

/// An edit made by another app (or another pad on the same adapter) is somebody else's change:
/// the remembered commit is forgotten and nothing is said.
#[tokio::test]
async fn a_change_from_another_app_or_pad_is_not_a_lost_change_1205() {
    let image = fake_pad::ring_fixture_image();
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(40.0))]);

    // Another app edits a different byte of the same mode's image.
    let pad = FakePad::with_image(image.clone(), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    a.write_settings(&id, &change).await.unwrap();
    let saved = pad.image();
    a.disconnect().await.unwrap();
    let mut edited = saved.clone();
    edited[codec::NAME] ^= 0x01;
    pad.set_image(edited);
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    assert_eq!(a.change_note(), None, "another app's edit");
    // The commit was forgotten: going back to the image before the save says nothing now.
    a.disconnect().await.unwrap();
    pad.set_image(image.clone());
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    assert_eq!(a.change_note(), None, "the commit was forgotten");

    // A second pad on the same adapter shows another image.
    let pad_a = FakePad::with_image(image.clone(), Personality::XInput);
    let mut a = adapter_on(&pad_a);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    a.write_settings(&id, &change).await.unwrap();
    a.disconnect().await.unwrap();
    let pad_b = FakePad::with_image(fake_pad::real_profile_capture().image, Personality::XInput);
    a.vendor.open_with(pad_b.open_vendor(Personality::XInput).unwrap().unwrap());
    a.bound = Some(Personality::XInput);
    a.read_settings(&id).await.unwrap();
    assert_eq!(a.change_note(), None, "a second pad");
}

/// A lost first profile: the no-profile sentence stays the reason and the note stands beside it.
#[tokio::test]
async fn a_lost_first_profile_keeps_no_profile_words_and_sets_the_note_1205() {
    for (mode, blank, name) in [
        (codec::MODE_DINPUT, fake_pad::blank_profile_image(), "DInput"),
        (codec::MODE_XINPUT, fake_pad::blank_profile_for_mode(codec::MODE_XINPUT), "XInput"),
    ] {
        let pad = FakePad::with_image(blank.clone(), Personality::XInput);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        assert!(a.read_settings(&id).await.is_err());
        let path = temp_backup(&format!("lost-{mode}"));
        assert_eq!(a.create_profile(&id, &path, false).await.unwrap(), name);
        assert_eq!(a.change_note(), None, "mode {mode}");
        a.disconnect().await.unwrap();
        pad.set_image(blank.clone());
        a.connect().await.unwrap();
        let err = a.read_settings(&id).await.unwrap_err();
        let words = no_profile_words(&blank);
        assert!(matches!(&err, AdapterError::Protocol(m) if m == words), "mode {mode}: {err:?}");
        assert_eq!(a.no_saved_profile(), Some(words), "mode {mode}");
        assert_eq!(a.change_note(), Some(LAST_CHANGE_NOT_KEPT), "mode {mode}");
        let _ = std::fs::remove_file(&path);
    }
}

/// A ring write after a lost save sets the note when it reads the pad, and remembering its own
/// commit must not clear the note.
#[tokio::test]
async fn a_ring_write_does_not_clear_the_note_1205() {
    let image = fake_pad::ring_fixture_image();
    let pad = FakePad::with_image(image.clone(), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    a.write_settings(&id, &Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(40.0))]))
        .await
        .unwrap();
    a.disconnect().await.unwrap();
    pad.set_image(image.clone());
    a.connect().await.unwrap();
    let handle = a.vendor.clone();
    handle.set_writes_enabled(true);
    handle.set_idle_source(Arc::new(|| Duration::from_secs(60)));
    let mut rings = ring::RingLightAdapter::without_store(handle).without_pauses();
    let red = vec![Rgb8::new(255, 0, 0); ring::RING_LEDS];
    rings.write_frame(&ring::ring_device_id(), &red).await.unwrap();
    assert_eq!(a.change_note(), Some(LAST_CHANGE_NOT_KEPT));
}

/// A mode other than DInput or XInput is refused by the gate before any write.
#[test]
fn an_unknown_mode_sends_nothing_1205() {
    for mode in [0u16, 2, 4] {
        let mut image = fake_pad::ring_fixture_image();
        image[codec::MODE..codec::MODE + 2].copy_from_slice(&mode.to_le_bytes());
        let pad = FakePad::with_image(image.clone(), Personality::XInput);
        let (xi, di) = (pad.xinput_store(), pad.dinput_store());
        let mut v = pad.vendor();
        let err = ring::put_bytes(&mut v, pace(), codec::SINGLE, &[0xAB; 8], None)
            .expect_err("an unknown mode refuses the session");
        let SessionError::Refused(e) = err else { panic!("mode {mode}: not refused: {err:?}") };
        assert!(
            matches!(&e, AdapterError::Protocol(m) if m.contains("canvas-rgb cannot write to")),
            "mode {mode}: {e:?}"
        );
        let (reads, writes, commits, states) = pad.report_counts();
        assert_eq!((reads, writes, commits, states), (1, 0, 0, 0), "mode {mode}: only the mode read");
        assert_eq!(pad.platform_select_count(), 0, "mode {mode}: no 0x14 was sent");
        assert_eq!((pad.xinput_store(), pad.dinput_store()), (xi, di), "mode {mode}");
        assert_eq!(pad.image(), image, "mode {mode}");
    }
}

/// A field write on a DInput pad goes to the DInput store, the only store it changes.
#[tokio::test]
async fn a_field_write_to_a_dinput_pad_goes_to_its_own_store_1205() {
    for (key, value) in [
        ("profile-1-stick-left-start", PropValue::Number(10.0)),
        ("profile-3-paddle-1", PropValue::Choice("a".into())),
    ] {
        let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
        let (_, other_before) = stores_for(&pad, codec::MODE_DINPUT);
        let mut a = adapter_on(&pad);
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.expect("a DInput profile is still read");
        a.write_settings(&id, &Props::from([(key.to_string(), value)])).await.unwrap();
        let expected = pad.image();
        assert_ne!(expected, dinput_profile(), "{key}: the write changed the image");
        let (mine, other) = stores_for(&pad, codec::MODE_DINPUT);
        assert_eq!(mine, expected, "{key}: the write went to the DInput store");
        assert_eq!(other, other_before, "{key}: the XInput store is untouched");
        let select = codec::platform_select_request(codec::MODE_DINPUT);
        assert_eq!(
            pad.sent_reports_of_word(codec::REQ_PLATFORM_SELECT),
            vec![select.clone(), select],
            "{key}: both 0x14 sends carried DInput"
        );
        pad.power_cycle();
        assert_eq!(pad.image(), expected, "{key}: kept after the power cycle");
    }
}

/// The pad was read in XInput mode and restarted in DInput mode since: the values the adapter
/// holds are of the other store, so the gate refuses and sends nothing.
#[tokio::test]
async fn a_field_write_after_the_pad_restarted_in_the_other_mode_is_refused_1205() {
    let pad = FakePad::with_image(fake_pad::ring_fixture_image(), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    a.read_settings(&id).await.unwrap();
    pad.set_image(dinput_profile());
    let change = Props::from([("profile-1-stick-left-start".to_string(), PropValue::Number(10.0))]);
    let err = a.write_settings(&id, &change).await.unwrap_err();
    assert_eq!(written(&pad), NOTHING, "{err}");
    assert!(
        matches!(&err, AdapterError::Protocol(m)
            if m.contains("copy was made in XInput mode") && m.contains("in DInput mode")),
        "{err:?}"
    );
    assert_eq!(pad.image(), dinput_profile(), "the pad's memory is unchanged");
}

#[tokio::test]
async fn a_ring_write_to_a_dinput_pad_goes_to_its_own_store_1205() {
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let (_, other_before) = stores_for(&pad, codec::MODE_DINPUT);
    let handle = VendorHandle::new();
    handle.open_with(pad.open_vendor(Personality::XInput).unwrap().unwrap());
    handle.set_writes_enabled(true);
    handle.set_idle_source(Arc::new(|| Duration::from_secs(60)));
    let mut rings = ring::RingLightAdapter::without_store(handle).without_pauses();
    let red = vec![Rgb8::new(255, 0, 0); ring::RING_LEDS];
    rings.write_frame(&ring::ring_device_id(), &red).await.unwrap();
    assert!(rings.status().complete, "the ring write succeeded: {:?}", rings.status());
    let expected = pad.image();
    assert_ne!(expected, dinput_profile(), "the ring record changed");
    let (mine, other) = stores_for(&pad, codec::MODE_DINPUT);
    assert_eq!(mine, expected, "the ring commit went to the DInput store");
    assert_eq!(other, other_before, "the XInput store is untouched");
    pad.power_cycle();
    assert_eq!(pad.image(), expected, "the ring change is kept after the power cycle");
}

#[tokio::test]
async fn creating_a_profile_on_a_blank_dinput_pad_uses_the_dinput_store_1205() {
    let blank = fake_pad::blank_profile_image();
    let pad = FakePad::with_image(blank.clone(), Personality::XInput);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    assert!(a.read_settings(&id).await.is_err());
    assert!(a.can_create_profile(), "Create a profile is offered");
    let path = temp_backup("dry");
    assert_eq!(a.create_profile(&id, &path, true).await.unwrap(), "DInput");
    assert_eq!(written(&pad), NOTHING, "dry run sends nothing");
    assert!(!path.exists(), "nothing to keep a copy for");
    assert_eq!(pad.image(), blank);

    let pad = FakePad::with_image(blank, Personality::XInput);
    let (_, other_before) = stores_for(&pad, codec::MODE_DINPUT);
    let mut a = adapter_on(&pad);
    let id = a.device_id();
    a.connect().await.unwrap();
    assert!(a.read_settings(&id).await.is_err());
    let path = temp_backup("create");
    assert_eq!(a.create_profile(&id, &path, false).await.unwrap(), "DInput");
    let expected = pad.image();
    let (mine, other) = stores_for(&pad, codec::MODE_DINPUT);
    assert_eq!(mine, expected, "the profile went to the DInput store");
    assert_eq!(other, other_before, "the XInput store is untouched");
    pad.power_cycle();
    assert_eq!(pad.image(), expected, "kept after the power cycle");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_restore_to_a_dinput_pad_uses_the_dinput_store_1205() {
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let (_, other_before) = stores_for(&pad, codec::MODE_DINPUT);
    let mut saved = dinput_profile();
    saved[codec::NAME] ^= 0x01;
    let result = ring::restore_exact(&mut pad.vendor(), pace(), &saved);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(pad.image(), saved);
    let (mine, other) = stores_for(&pad, codec::MODE_DINPUT);
    assert_eq!(mine, saved, "the restore went to the DInput store");
    assert_eq!(other, other_before, "the XInput store is untouched");
    pad.power_cycle();
    assert_eq!(pad.image(), saved, "kept after the power cycle");
}

/// The write of one record, which every ring write and every restore goes through.
#[test]
fn a_record_write_to_a_dinput_pad_uses_the_dinput_store_1205() {
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let (_, other_before) = stores_for(&pad, codec::MODE_DINPUT);
    let result = ring::put_bytes(
        &mut pad.vendor(),
        pace(),
        codec::SINGLE,
        &[0xAB; 8],
        Some(codec::MODE_DINPUT),
    );
    assert!(result.is_ok(), "{result:?}");
    assert_ne!(pad.image(), dinput_profile(), "the record changed the image");
    let (mine, other) = stores_for(&pad, codec::MODE_DINPUT);
    assert_eq!(mine, pad.image(), "the record went to the DInput store");
    assert_eq!(other, other_before, "the XInput store is untouched");
    let select = codec::platform_select_request(codec::MODE_DINPUT);
    assert_eq!(
        pad.sent_reports_of_word(codec::REQ_PLATFORM_SELECT),
        vec![select.clone(), select]
    );
}

/// `ring_s3`: the tool that writes the rings from a checkout, on a DInput pad.
#[test]
fn the_ring_tool_writes_the_dinput_store_1205() {
    let pad = FakePad::with_image(dinput_profile(), Personality::XInput);
    let (_, other_before) = stores_for(&pad, codec::MODE_DINPUT);
    let mut said = Vec::new();
    let mut say = |l: &str| said.push(l.to_string());
    let mut backup = |_: &ProfileCapture| Ok(());
    let mut hold = || Ok(());
    let mut io = s3::S3Io { say: &mut say, backup: &mut backup, hold: &mut hold };
    let opts = s3::S3Options { pattern: s3::Pattern::Red, order: ring::ByteOrder::Bgr, expect_profile: 2 };
    let result = s3::run(&mut pad.vendor(), pace(), &opts, &mut io);
    assert!(result.is_ok(), "{result:?}");
    // s3 writes the rings and puts the saved image back: the final image is the saved DInput one,
    // and the XInput store never changed.
    let (mine, other) = stores_for(&pad, codec::MODE_DINPUT);
    assert_eq!(mine, dinput_profile(), "s3 left the saved image in the DInput store");
    assert_eq!(other, other_before, "the XInput store is untouched");
    assert!(said.iter().any(|l| l.contains("only the ring record changed")), "{said:?}");
    assert!(pad.platform_select_count() >= 2, "each write session selected DInput with 0x14");
}

/// `ring_s3 --restore-from`: a copy still only goes back to a pad in the mode it was made in. A
/// blank DInput copy put back on an XInput pad would erase the XInput profile.
#[test]
fn restore_from_refuses_a_copy_of_another_mode_1205() {
    let xinput = fake_pad::ring_fixture_image();
    for (what, held, copy) in [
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
        assert!(
            matches!(&result, Err(AdapterError::Protocol(m))
                if m.contains("copy was made in XInput mode") && m.contains("in DInput mode")),
            "{queued} queued: {result:?}"
        );
    }
}

/// Every write path, with nothing but the gate in the way: each one has read or planned from the
/// XInput store, and the pad restarted in DInput mode before its write session. With the gate
/// gone, every row would send chunks.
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

    // A record write of the XInput mode aimed at a pad in DInput mode.
    let pad = fresh(&dinput_profile());
    assert!(ring::put_bytes(
        &mut pad.vendor(),
        pace(),
        codec::SINGLE,
        &[0u8; 8],
        Some(codec::MODE_XINPUT),
    )
    .is_err());
    rows.push(("one record", written(&pad)));

    let open: Vec<_> = rows.iter().filter(|(_, sent)| *sent != NOTHING).collect();
    assert!(open.is_empty(), "(write chunks, commits, session reports) went to a pad in the other mode: {open:?}");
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
