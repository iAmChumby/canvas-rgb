//! A fake 8BitDo Ultimate 2 and its vendor channel, replaying a stored profile.
//!
//! The fake is the pad's own seam (`Opener`, `VendorTransport`) and not another device's: the
//! ring probe and the ring adapter run against it in tests, and the daemon's fakes mode can list
//! it. It answers a profile read with the replies of a profile fixture, one per chunk, and logs
//! **every** report it is sent, so a test can fail on any report that is not a read request.
//!
//! The fixture is a made-up profile ([`ring_fixture_image`]): it has never been on a pad. The
//! file `tests/fixtures/ring_profile.txt` holds the replies the fake replays, in the text format
//! the ring probe saves (`ProfileCapture::to_text`), so a capture from the real pad drops in
//! with no code change.
//!
//! Nothing here touches hardware.

use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::eightbitdo_ultimate2::codec;
use crate::eightbitdo_ultimate2::probe::{self, ProfileCapture};
use crate::eightbitdo_ultimate2::{
    InputTransport, OpenedCollections, Opener, Personality, VendorTransport,
};

/// The made-up profile the fixture holds.
///
/// It starts from the codec's synthetic image (profile 3 active, profiles 1 and 3 in use) and adds
/// ring records: profile 3's custom theme is marked in use and holds 24 colours, stored as the
/// bytes `B, G, R, 0` (the research's `u32 0x00RRGGBB`, little-endian) so the probe's decode has
/// something to find. Ring 1 (indices 0-11) runs red, green, blue, then yellow, cyan, magenta,
/// white and four greys; ring 2 (12-23) repeats it reversed. The order is the fixture's own: it
/// is not a claim about the pad's LED order.
pub fn ring_fixture_image() -> Vec<u8> {
    let mut img = codec::synthetic_image();
    let at = codec::SINGLE + 0x64 * 2;
    img[at..at + 4].copy_from_slice(&codec::ENABLED.to_le_bytes());
    let ring: [(u8, u8, u8); 12] = [
        (255, 0, 0),
        (0, 255, 0),
        (0, 0, 255),
        (255, 255, 0),
        (0, 255, 255),
        (255, 0, 255),
        (255, 255, 255),
        (192, 192, 192),
        (128, 128, 128),
        (64, 64, 64),
        (32, 32, 32),
        (16, 16, 16),
    ];
    for (i, (r, g, b)) in ring.iter().chain(ring.iter().rev()).enumerate() {
        let s = at + 4 + 4 * i;
        img[s..s + 4].copy_from_slice(&[*b, *g, *r, 0]);
    }
    img
}

/// The replies a pad would give to a full profile read of `image`: one per chunk.
pub fn capture_of(image: &[u8], personality: Personality) -> ProfileCapture {
    let mut replies = Vec::new();
    let mut offset = 0;
    while offset < image.len() {
        let len = codec::CHUNK.min(image.len() - offset);
        replies.push(codec::reply_frame(len, true, offset as u32, &image[offset..offset + len]));
        offset += len;
    }
    ProfileCapture {
        personality: Some(personality.label().to_string()),
        replies,
        image: image.to_vec(),
        requests_sent: probe::CHUNKS,
    }
}

/// True when `data` asks the pad for a chunk (request word 2 of a class-04 config report).
///
/// The fake decides this on its own, from the header bytes, and does not use the probe's guard
/// ([`probe::is_read_request`]): a test that counts what the pad heard must not share a bug with
/// the code that is supposed to stop the report.
fn is_read_word(data: &[u8]) -> bool {
    data.len() >= codec::DATA_AT
        && data[0] == codec::OUT_ID
        && data[1] == 0x04
        && u16::from_le_bytes([data[2], data[3]]) == codec::REQ_READ
}

/// The request word of a class-04 config report, in the no-length framing, when it is one.
fn config_word(data: &[u8]) -> Option<u16> {
    (data.len() >= 6 && data[0] == codec::OUT_ID && data[1] == 0x04)
        .then(|| u16::from_le_bytes([data[2], data[3]]))
}

/// The text of the checked-in fixture file.
const FIXTURE_TEXT: &str = include_str!("../tests/fixtures/ring_profile.txt");

/// The profile image the S2 probe read from the real pad (2026-11-18): profile 1 active, its
/// light-tracing, fire-ring and custom ring records marked in use, all 24 custom words
/// `ff 00 8b 00`. The S3 tool's tests run on it, so the layout they check is the pad's own.
const REAL_TEXT: &str = include_str!("../tests/fixtures/pad_profile_real.txt");

/// What a pad with no saved profile for its mode answers (#1089, read on a cable 2026-12-26):
/// erased flash but for mode 1 (DInput) and slot 3, where the slots are 0 to 2.
pub fn blank_profile_image() -> Vec<u8> {
    blank_profile_for_mode(codec::MODE_DINPUT)
}

/// Erased flash with `mode` stored at `MODE` and slot 3 at `CUR_SLOT` (no profile for that mode).
pub fn blank_profile_for_mode(mode: u16) -> Vec<u8> {
    let mut image = vec![0xFF; codec::IMAGE_LEN];
    image[codec::MODE..codec::MODE + 2].copy_from_slice(&mode.to_le_bytes());
    image[codec::CUR_SLOT..codec::CUR_SLOT + 2].copy_from_slice(&3u16.to_le_bytes());
    image
}

/// How the fake answers a platform-select request (`0x14`).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SelectReply {
    #[default]
    Good,
    /// Two positive acknowledgements to one `0x14`.
    Double,
    Wrong,
    /// A reply to `0x14` with a non-zero byte after the request word.
    Negative,
    Silent,
}

/// The real pad's profile, read the way a saved probe file is read.
pub fn real_profile_capture() -> ProfileCapture {
    ProfileCapture::from_text(REAL_TEXT).expect("the checked-in real profile is valid")
}

/// The checked-in fixture, read the way a saved probe file is read.
pub fn ring_fixture_capture() -> ProfileCapture {
    ProfileCapture::from_text(FIXTURE_TEXT).expect("the checked-in ring fixture is valid")
}

#[derive(Default)]
struct State {
    /// The image the pad holds in memory. A write request changes it; a read after it shows the
    /// change. It is loaded from a store at start and on a power cycle.
    image: Vec<u8>,
    /// The stored XInput profile image (flash `0x7A000` on the real pad).
    xinput_store: Vec<u8>,
    /// The stored DInput profile image (flash `0x7B000` on the real pad).
    dinput_store: Vec<u8>,
    /// The mode the pad loaded at start (`MODE_DINPUT` or `MODE_XINPUT`).
    start_mode: u16,
    /// Where a commit goes. The real pad powers on as 3 (XInput) and changes only with request
    /// `0x14`; it starts here at 3 however the pad was started.
    commit_target: u16,
    /// How the fake answers request `0x14`.
    select_reply: SelectReply,
    /// How many `0x14` requests the pad has received.
    select_count: usize,
    /// Restart in this mode on the Nth `0x14` (1-based), before answering it.
    restart_at_select: Option<(usize, u16)>,
    /// When set, the first `0x14` answer is delayed until a second `0x14` is sent.
    late_select_reply: bool,
    /// A delayed `0x14` reply waiting out its empty reads.
    pending_select_reply: Option<(usize, Vec<u8>)>,
    /// The reply to the read request for each chunk offset. Replies of a stored capture are
    /// replayed byte for byte until a write touches their chunk; then they are rebuilt from the
    /// image.
    replies: BTreeMap<usize, Vec<u8>>,
    /// Every report the pad was sent, in order.
    sent: Vec<Vec<u8>>,
    /// The replies ready to be read.
    queue: VecDeque<Vec<u8>>,
    /// How many read requests have been answered so far.
    answered: usize,
    /// Stop answering after this many read requests.
    silent_after: Option<usize>,
    /// Make `open_vendor` fail with this message.
    open_error: Option<String>,
    /// The pad does not answer this many more commits.
    silent_commits: usize,
    /// The pad applies but does not acknowledge this many more write chunks.
    silent_write_acks: usize,
    /// The pad acknowledges write chunks and does not apply them.
    ignore_writes: bool,
    /// On the next commit the pad also changes this byte of the image (a pad that scribbles
    /// outside the block it was given).
    scribble_on_commit: Option<usize>,
    /// On the next commit the pad drops the write: the image goes back to what it was.
    drop_next_commit: bool,
    /// Fail the next report the vendor side sends.
    fail_next_report: bool,
    /// Counts the times the link dropped: a gamepad handle from an earlier link only errors.
    link: u32,
    /// The pad is not listed at all.
    absent: bool,
    /// When set, overrides the personality the pad reports (#1155).
    personality: Option<Personality>,
    /// The report every gamepad read brings, when the pad sends one.
    report: Option<Vec<u8>>,
    /// How many gamepad collections were opened.
    gamepad_opens: usize,
    /// The image as it was before the writes since the last commit.
    before_write: Option<Vec<u8>>,
    /// Vanish (os error 1167 on every subsequent vendor send/read) after this many write chunks.
    vanish_after_write_chunks: Option<usize>,
    /// Write chunks received since `vanish_after_write_chunks` was armed.
    write_chunks_seen: usize,
    /// Vanish on the first read request after the next commit (during read-back).
    vanish_after_commit: bool,
    /// Armed once the commit is seen; the next read request triggers `vanished`.
    vanish_on_next_read: bool,
    /// True once the fake vendor channel has vanished.
    vanished: bool,
    /// The pad restarts into this image once it has answered that many more reads.
    restart_after_reads: Option<(usize, Vec<u8>)>,
    /// The pad restarts into this image after that many more write chunks.
    restart_after_write_chunks: Option<(usize, Vec<u8>)>,
    /// The pad restarts into this image right after the next commit.
    restart_on_commit: Option<Vec<u8>>,
    /// Ignore all writes starting right after the next commit completes (#1172).
    ignore_writes_after_commit: bool,
}

/// A fake pad: an [`Opener`] whose vendor channel replays a profile.
#[derive(Clone)]
pub struct FakePad {
    state: Arc<Mutex<State>>,
    personality: Personality,
}

impl FakePad {
    /// A pad that answers read requests from the replies of `capture`.
    ///
    /// The image's stored mode chooses the store the pad loads at start; the other store starts
    /// as erased flash for the other mode, like a pad that has never saved a profile there. The
    /// commit target starts at XInput (3) as the real pad's does, whatever the loaded mode.
    pub fn from_capture(capture: &ProfileCapture, personality: Personality) -> Self {
        let mut replies = BTreeMap::new();
        for (n, reply) in capture.replies.iter().enumerate() {
            replies.insert(n * codec::CHUNK, reply.clone());
        }
        let image = capture.image.clone();
        let mode = if image.len() >= codec::MODE + 2 {
            u16::from_le_bytes([image[codec::MODE], image[codec::MODE + 1]])
        } else {
            codec::MODE_XINPUT
        };
        let (start_mode, xinput_store, dinput_store) = if mode == codec::MODE_DINPUT {
            (codec::MODE_DINPUT, blank_profile_for_mode(codec::MODE_XINPUT), image.clone())
        } else {
            (codec::MODE_XINPUT, image.clone(), blank_profile_for_mode(codec::MODE_DINPUT))
        };
        Self {
            state: Arc::new(Mutex::new(State {
                image,
                xinput_store,
                dinput_store,
                start_mode,
                commit_target: codec::MODE_XINPUT,
                replies,
                ..Default::default()
            })),
            personality,
        }
    }

    /// A pad holding `image`.
    pub fn with_image(image: Vec<u8>, personality: Personality) -> Self {
        Self::from_capture(&capture_of(&image, personality), personality)
    }

    /// The vendor channel of this pad. Every handle shares the one log.
    pub fn vendor(&self) -> FakePadVendor {
        FakePadVendor { state: self.state.clone() }
    }

    /// Every report the pad was sent, in order.
    pub fn sent_reports(&self) -> Vec<Vec<u8>> {
        self.lock().sent.clone()
    }

    /// How many of the reports the pad was sent are not read requests.
    pub fn non_read_reports(&self) -> usize {
        self.lock().sent.iter().filter(|r| !is_read_word(r)).count()
    }

    /// The pad stops answering after `n` read requests.
    pub fn go_silent_after(&self, n: usize) {
        self.lock().silent_after = Some(n);
    }

    /// The pad never answers a commit (the write chunks are acknowledged).
    pub fn silence_commits(&self) {
        self.lock().silent_commits = usize::MAX;
    }

    /// The pad does not answer the next `n` commits (the bytes are applied, as a pad that did the
    /// work and lost the reply would).
    pub fn silence_next_commits(&self, n: usize) {
        self.lock().silent_commits = n;
    }

    /// The pad applies the next `n` write chunks and does not acknowledge them.
    pub fn silence_next_write_acks(&self, n: usize) {
        self.lock().silent_write_acks = n;
    }

    /// Fail the next report the pad is sent, as a vendor write that the pad refused (#572).
    pub fn refuse_next_report(&self) {
        self.lock().fail_next_report = true;
    }

    /// The pad vanishes (returns disconnect error on every later send/read) after receiving `n`
    /// write chunks (#1172).
    pub fn vanish_after_write_chunks(&self, n: usize) {
        let mut s = self.lock();
        s.vanish_after_write_chunks = Some(n);
        s.write_chunks_seen = 0;
    }

    /// The pad vanishes right after acknowledging the next commit (#1172).
    pub fn vanish_after_commit(&self) {
        self.lock().vanish_after_commit = true;
    }

    /// The pad vanishes immediately (every subsequent vendor send/read returns os error 1167).
    pub fn vanish_now(&self) {
        self.lock().vanished = true;
    }

    /// After acknowledging the next commit, the pad acknowledges further writes without keeping
    /// them (simulates a restore that fails to stick) (#1172).
    pub fn ignore_writes_after_commit(&self) {
        self.lock().ignore_writes_after_commit = true;
    }

    /// The pad acknowledges every write chunk and every commit and keeps none of the bytes.
    pub fn ignore_writes(&self) {
        self.lock().ignore_writes = true;
    }

    /// The pad takes writes again.
    pub fn take_writes(&self) {
        self.lock().ignore_writes = false;
    }

    /// Overwrites the pad's memory image directly (a test setting a state, not a report). The
    /// stores are left as they are; use [`FakePad::power_cycle`] to reload from them.
    pub fn set_image(&self, image: Vec<u8>) {
        let mut s = self.lock();
        s.image = image;
        s.rebuild_replies(0, codec::IMAGE_LEN);
    }

    /// The stored XInput profile image (flash `0x7A000` on the real pad).
    pub fn xinput_store(&self) -> Vec<u8> {
        self.lock().xinput_store.clone()
    }

    /// The stored DInput profile image (flash `0x7B000` on the real pad).
    pub fn dinput_store(&self) -> Vec<u8> {
        self.lock().dinput_store.clone()
    }

    /// Where a commit currently goes: `MODE_DINPUT` (1) or `MODE_XINPUT` (3).
    pub fn commit_target(&self) -> u16 {
        self.lock().commit_target
    }

    /// What a request `0x14` from another program (8BitDo's app) would have selected before
    /// canvas-rgb came. Changes only the commit target, not the loaded image.
    pub fn select_platform_from_other_app(&self, mode: u16) {
        self.lock().commit_target = if mode == codec::MODE_DINPUT {
            codec::MODE_DINPUT
        } else {
            codec::MODE_XINPUT
        };
    }

    /// The pad does not answer the next platform-select request (`0x14`).
    pub fn silence_platform_select(&self) {
        self.lock().select_reply = SelectReply::Silent;
    }

    /// The pad answers the next platform-select request (`0x14`) with another request's reply.
    pub fn wrong_platform_select_reply(&self) {
        self.lock().select_reply = SelectReply::Wrong;
    }

    /// The pad answers the next platform-select request (`0x14`) with a negative reply.
    pub fn negative_platform_select_reply(&self) {
        self.lock().select_reply = SelectReply::Negative;
    }

    /// The pad acknowledges every platform-select request (`0x14`) twice.
    pub fn double_platform_select_reply(&self) {
        self.lock().select_reply = SelectReply::Double;
    }

    /// The next platform-select request (`0x14`) gets no reply for four polls; the reply arrives
    /// once the request is sent again, with a second acknowledgement behind it.
    pub fn late_platform_select_reply(&self) {
        let mut s = self.lock();
        s.late_select_reply = true;
        s.pending_select_reply = None;
    }

    /// The pad restarts in `mode` on the Nth platform-select request (1-based, before answering
    /// it): loads that mode's store and resets the commit target to XInput, as a power cycle does.
    pub fn restart_at_platform_select(&self, nth: usize, mode: u16) {
        self.lock().restart_at_select = Some((nth, mode));
    }

    /// After the next `0x14` is answered, the pad restarts in `mode` (loads that mode's store and
    /// resets the commit target to XInput, as a power cycle does).
    pub fn restart_after_select(&self, mode: u16) {
        let mut s = self.lock();
        let nth = s.select_count + 1;
        s.restart_at_select = Some((nth, mode));
    }

    /// Turns the pad off and on in the mode it started in: memory is loaded from that mode's
    /// store and the commit target goes back to XInput (3).
    pub fn power_cycle(&self) {
        let mode = self.lock().start_mode;
        self.power_cycle_in(mode);
    }

    /// Turns the pad off and on in `mode`: memory becomes that mode's store, its mode field is
    /// set to `mode` (the loader writes it) and the commit target goes back to XInput (3).
    pub fn power_cycle_in(&self, mode: u16) {
        let mut s = self.lock();
        let image = if mode == codec::MODE_DINPUT {
            s.dinput_store.clone()
        } else {
            s.xinput_store.clone()
        };
        s.restart_in_mode(mode, image);
    }

    /// How many platform-select reports (`0x14`) the pad was sent.
    pub fn platform_select_count(&self) -> usize {
        self.lock()
            .sent
            .iter()
            .filter(|r| config_word(r) == Some(codec::REQ_PLATFORM_SELECT))
            .count()
    }

    /// Reports the pad was sent whose request word is `word`.
    pub fn sent_reports_of_word(&self, word: u16) -> Vec<Vec<u8>> {
        self.lock()
            .sent
            .iter()
            .filter(|r| config_word(r) == Some(word))
            .cloned()
            .collect()
    }

    /// At the next commit the pad also changes the byte at `offset` of its image.
    pub fn scribble_on_next_commit(&self, offset: usize) {
        self.lock().scribble_on_commit = Some(offset);
    }

    /// The next commit is acknowledged but the pad drops what was written since the last one.
    pub fn drop_next_commit(&self) {
        self.lock().drop_next_commit = true;
    }

    /// The pad restarts once it has answered `n` more reads: from the next one on it holds
    /// `image`, the store it loaded.
    pub fn restart_after_reads(&self, n: usize, image: Vec<u8>) {
        self.lock().restart_after_reads = Some((n, image));
    }

    /// The pad restarts into `image` right after it has taken `n` more write chunks.
    pub fn restart_after_write_chunks(&self, n: usize, image: Vec<u8>) {
        self.lock().restart_after_write_chunks = Some((n, image));
    }

    /// The pad restarts into `image` right after the next commit.
    pub fn restart_on_next_commit(&self, image: Vec<u8>) {
        self.lock().restart_on_commit = Some(image);
    }

    /// The image the pad holds now.
    pub fn image(&self) -> Vec<u8> {
        self.lock().image.clone()
    }

    /// How many reports of each kind the pad was sent: `(read, write chunk, commit, reportstate)`.
    pub fn report_counts(&self) -> (usize, usize, usize, usize) {
        let s = self.lock();
        let mut counts = (0, 0, 0, 0);
        for r in &s.sent {
            if is_read_word(r) {
                counts.0 += 1;
            } else if let Some(word) = config_word(r) {
                match word {
                    codec::REQ_WRITE => counts.1 += 1,
                    codec::REQ_COMMIT => counts.2 += 1,
                    codec::REQ_REPORT_STATE => counts.3 += 1,
                    _ => {}
                }
            }
        }
        counts
    }

    /// Opening the vendor channel fails with `message`, as it does when another program holds it.
    pub fn refuse_open(&self, message: &str) {
        self.lock().open_error = Some(message.to_string());
    }

    /// The vendor channel opens again.
    pub fn allow_open(&self) {
        self.lock().open_error = None;
    }

    /// Every gamepad read brings `report`, as the pad's 120 reports a second over Bluetooth do.
    pub fn send_gamepad(&self, report: &[u8]) {
        self.lock().report = Some(report.to_vec());
    }

    /// The link drops: the handles open now only error. Windows goes on listing the pad.
    pub fn drop_link(&self) {
        self.lock().link += 1;
    }

    /// Whether the pad is listed at all.
    pub fn set_listed(&self, listed: bool) {
        self.lock().absent = !listed;
    }

    /// Switches which connection/personality the fake pad reports (#1155).
    pub fn set_personality(&self, personality: Personality) {
        let mut s = self.lock();
        s.absent = false;
        s.personality = Some(personality);
    }

    /// How many times the gamepad collection was opened.
    pub fn gamepad_opens(&self) -> usize {
        self.lock().gamepad_opens
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The fake's gamepad collection, as opened on one link.
struct FakePadGamepad {
    state: Arc<Mutex<State>>,
    link: u32,
}

impl InputTransport for FakePadGamepad {
    fn read_input(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize, String> {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.link != self.link {
            return Err("The device is not connected. (os error 1167)".to_string());
        }
        let Some(report) = s.report.as_ref() else {
            return Ok(0);
        };
        let n = report.len().min(buf.len());
        buf[..n].copy_from_slice(&report[..n]);
        Ok(n)
    }
}

/// The fake's vendor channel.
pub struct FakePadVendor {
    state: Arc<Mutex<State>>,
}

impl InputTransport for FakePadVendor {
    fn read_input(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize, String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.vanished {
            return Err("The device is not connected. (os error 1167)".to_string());
        }
        let reply = if let Some(reply) = s.queue.pop_front() {
            reply
        } else if let Some((remaining, _)) = s.pending_select_reply.as_mut() {
            if *remaining > 0 {
                *remaining -= 1;
                return Ok(0);
            }
            s.pending_select_reply.take().expect("checked above").1
        } else {
            return Ok(0);
        };
        let n = reply.len().min(buf.len());
        buf[..n].copy_from_slice(&reply[..n]);
        Ok(n)
    }
}

impl VendorTransport for FakePadVendor {
    fn send_report(&mut self, data: &[u8]) -> Result<(), String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.vanished {
            return Err("The device is not connected. (os error 1167)".to_string());
        }
        s.sent.push(data.to_vec());
        if s.fail_next_report {
            s.fail_next_report = false;
            return Err("the pad refused the report".to_string());
        }
        let Some(word) = config_word(data) else {
            return Ok(());
        };
        match word {
            codec::REQ_READ if is_read_word(data) => {
                if s.vanish_on_next_read {
                    s.vanished = true;
                    return Err("The device is not connected. (os error 1167)".to_string());
                }
                if s.silent_after.is_some_and(|n| s.answered >= n) {
                    return Ok(());
                }
                s.answered += 1;
                let offset = u32::from_le_bytes([data[14], data[15], data[16], data[17]]) as usize;
                if let Some(reply) = s.replies.get(&offset).cloned() {
                    s.queue.push_back(reply);
                }
                match s.restart_after_reads.take() {
                    Some((1, image)) => s.restart(image),
                    Some((n, image)) => s.restart_after_reads = Some((n - 1, image)),
                    None => {}
                }
            }
            codec::REQ_WRITE if data.len() >= codec::DATA_AT => {
                // A write request carries bytes into the image at its offset; the fake is a small
                // model of the pad, so a re-read shows what was written once it is committed.
                let word = u32::from_le_bytes([data[6], data[7], data[8], data[9]]);
                let len = (word & 0xFFFF) as usize;
                let offset = u32::from_le_bytes([data[14], data[15], data[16], data[17]]) as usize;
                if !s.ignore_writes
                    && codec::DATA_AT + len <= data.len()
                    && offset + len <= s.image.len()
                {
                    if s.before_write.is_none() {
                        s.before_write = Some(s.image.clone());
                    }
                    s.image[offset..offset + len]
                        .copy_from_slice(&data[codec::DATA_AT..codec::DATA_AT + len]);
                    s.rebuild_replies(offset, len);
                }
                s.write_chunks_seen += 1;
                if s.vanish_after_write_chunks.is_some_and(|n| s.write_chunks_seen >= n) {
                    s.vanished = true;
                    return Ok(());
                }
                if s.silent_write_acks > 0 {
                    s.silent_write_acks -= 1;
                } else {
                    s.queue.push_back(codec::ack_frame(codec::REQ_WRITE));
                }
                match s.restart_after_write_chunks.take() {
                    Some((1, image)) => s.restart(image),
                    Some((n, image)) => s.restart_after_write_chunks = Some((n - 1, image)),
                    None => {}
                }
            }
            codec::REQ_COMMIT => {
                if s.drop_next_commit {
                    s.drop_next_commit = false;
                    if let Some(before) = s.before_write.take() {
                        s.image = before;
                        s.rebuild_replies(0, codec::IMAGE_LEN);
                    }
                }
                if let Some(at) = s.scribble_on_commit.take() {
                    if at < s.image.len() {
                        s.image[at] ^= 0xFF;
                        s.rebuild_replies(at, 1);
                    }
                }
                // The commit writes the memory image to the store the platform byte names. The
                // byte starts at XInput (3) and only request 0x14 changes it.
                if s.image.len() == codec::IMAGE_LEN {
                    let committed = s.image.clone();
                    let target = if s.commit_target == codec::MODE_DINPUT {
                        &mut s.dinput_store
                    } else {
                        &mut s.xinput_store
                    };
                    *target = committed;
                }
                if let Some(image) = s.restart_on_commit.take() {
                    s.restart(image);
                }
                s.before_write = None;
                if s.silent_commits > 0 {
                    s.silent_commits = s.silent_commits.saturating_sub(1);
                } else {
                    s.queue.push_back(codec::ack_frame(codec::REQ_COMMIT));
                }
                if s.vanish_after_commit {
                    s.vanish_after_commit = false;
                    s.vanish_on_next_read = true;
                }
                if s.ignore_writes_after_commit {
                    s.ignore_writes_after_commit = false;
                    s.ignore_writes = true;
                }
            }
            codec::REQ_PLATFORM_SELECT if data.len() >= 6 => {
                let arg = u16::from_le_bytes([data[4], data[5]]);
                s.commit_target = if arg == codec::MODE_DINPUT {
                    codec::MODE_DINPUT
                } else {
                    codec::MODE_XINPUT
                };
                s.select_count += 1;
                let restart = if s.restart_at_select.is_some_and(|(n, _)| n == s.select_count) {
                    s.restart_at_select.take().map(|(_, mode)| mode)
                } else {
                    None
                };
                if let Some(mode) = restart {
                    // Restart before answering: the pad boots in that mode, then the reply (still
                    // on the old request) is read.
                    let image = if mode == codec::MODE_DINPUT {
                        s.dinput_store.clone()
                    } else {
                        s.xinput_store.clone()
                    };
                    s.restart_in_mode(mode, image);
                }
                let reply = s.select_reply;
                if let Some((_, late)) = s.pending_select_reply.take() {
                    // The first reply was late and a second request went out: both replies arrive.
                    s.queue.push_back(late);
                    s.queue.push_back(codec::ack_frame(codec::REQ_PLATFORM_SELECT));
                } else if s.late_select_reply {
                    s.late_select_reply = false;
                    s.pending_select_reply = Some((5, codec::ack_frame(codec::REQ_PLATFORM_SELECT)));
                } else {
                    match reply {
                        SelectReply::Good => {
                            s.queue.push_back(codec::ack_frame(codec::REQ_PLATFORM_SELECT));
                        }
                        SelectReply::Double => {
                            s.queue.push_back(codec::ack_frame(codec::REQ_PLATFORM_SELECT));
                            s.queue.push_back(codec::ack_frame(codec::REQ_PLATFORM_SELECT));
                        }
                        SelectReply::Wrong => s.queue.push_back(codec::ack_frame(codec::REQ_READ)),
                        SelectReply::Negative => {
                            let mut f = codec::ack_frame(codec::REQ_PLATFORM_SELECT);
                            f[6] = 1;
                            s.queue.push_back(f);
                        }
                        SelectReply::Silent => {}
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl State {
    /// The pad's memory after a start: the store it loaded, and no write under way.
    fn restart(&mut self, image: Vec<u8>) {
        self.image = image;
        self.before_write = None;
        self.commit_target = codec::MODE_XINPUT;
        self.rebuild_replies(0, codec::IMAGE_LEN);
    }

    /// A power cycle into `mode`: `image` is that mode's store, the loader writes the mode
    /// halfword, the commit target goes back to XInput, and queued replies are gone.
    fn restart_in_mode(&mut self, mode: u16, mut image: Vec<u8>) {
        if image.len() >= codec::MODE + 2 {
            let m = if mode == codec::MODE_DINPUT { codec::MODE_DINPUT } else { codec::MODE_XINPUT };
            image[codec::MODE..codec::MODE + 2].copy_from_slice(&m.to_le_bytes());
        }
        self.start_mode = if mode == codec::MODE_DINPUT { codec::MODE_DINPUT } else { codec::MODE_XINPUT };
        self.queue.clear();
        self.restart(image);
    }

    /// Rebuilds the stored reply of every chunk that overlaps `len` bytes at `offset`.
    fn rebuild_replies(&mut self, offset: usize, len: usize) {
        let mut at = 0;
        while at < self.image.len() {
            let chunk = codec::CHUNK.min(self.image.len() - at);
            if at < offset + len && offset < at + chunk {
                let reply = codec::reply_frame(chunk, true, at as u32, &self.image[at..at + chunk]);
                self.replies.insert(at, reply);
            }
            at += chunk;
        }
    }
}

impl Opener for FakePad {
    fn personalities(&self) -> Vec<Personality> {
        let s = self.lock();
        if s.absent {
            return Vec::new();
        }
        vec![s.personality.unwrap_or(self.personality)]
    }

    fn open_vendor(
        &self,
        personality: Personality,
    ) -> Result<Option<Box<dyn VendorTransport>>, String> {
        if let Some(why) = self.lock().open_error.clone() {
            return Err(why);
        }
        if personality.vendor_usage_page().is_none() {
            return Ok(None);
        }
        Ok(Some(Box::new(self.vendor())))
    }

    fn open_gamepad(
        &self,
        personality: Personality,
    ) -> Result<Option<Box<dyn InputTransport>>, String> {
        // A gamepad collection where the real pad has one: over Bluetooth it is the one
        // collection there is, so the adapter connects through it.
        Ok(personality
            .reads_gamepad_collection()
            .then(|| {
                let mut s = self.lock();
                s.gamepad_opens += 1;
                Box::new(FakePadGamepad { state: self.state.clone(), link: s.link })
                    as Box<dyn InputTransport>
            }))
    }

    fn open_collections(&self) -> Result<OpenedCollections, String> {
        Ok(Vec::new())
    }
}

/// Gamepad reports of the real pad over Bluetooth LE (#566): 34 bytes each, report id `0x01`,
/// read from its HID-over-GATT collection on 2026-11-26 while Luke pressed each button in turn.
/// Bytes 15..26 are the motion sensors and move in every report; byte 14 is the battery (90 %,
/// then 83 %, not charging).
pub mod ble_capture {
    /// Hands off: the hat centred (`0x0f`), the sticks at `0x7f`, nothing pressed, 90 %.
    pub const REST: [u8; 34] = hex34("010f7f7f7f7f00000000000012605a6308dffece0d0f00faff180000000000000000");
    /// A pressed (byte 8, `0x01`), 83 %.
    pub const A: [u8; 34] = hex34("010f7f7f7f7f000001000000126053d8094e000b0d62003300220000000000000000");
    /// The left back paddle, PL (byte 8, `0x20`).
    pub const LEFT_PADDLE: [u8; 34] = hex34("010f7f7f7f7f000020000000126053b8096ffff50c2e00b8012e0000000000000000");
    /// The fast bumper L4 (byte 10, `0x01`).
    pub const L4: [u8; 34] = hex34("010f7f7f7f7f0000000001001260532c100b015402780046ff940000000000000000");
    /// LT fully pulled: the left trigger axis (byte 7) at `0xff` and the LT bit (byte 9, `0x01`).
    pub const LT: [u8; 34] = hex34("010f7f7f7f7f00ff00010000126053ac0a2a001c0d3601e4ffe2ff00000000000000");

    const fn hex34(text: &str) -> [u8; 34] {
        const fn nibble(c: u8) -> u8 {
            match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => panic!("not a hex digit"),
            }
        }
        let b = text.as_bytes();
        assert!(b.len() == 68, "a capture row is 34 bytes");
        let mut out = [0u8; 34];
        let mut i = 0;
        while i < 34 {
            out[i] = nibble(b[2 * i]) << 4 | nibble(b[2 * i + 1]);
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run once with `CANVAS_WRITE_FIXTURE=1` to rewrite the fixture file from the generator.
    #[test]
    fn the_fixture_file_is_what_the_generator_makes() {
        let text = capture_of(&ring_fixture_image(), Personality::XInput).to_text();
        if std::env::var_os("CANVAS_WRITE_FIXTURE").is_some() {
            std::fs::write(
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ring_profile.txt"),
                &text,
            )
            .unwrap();
            return;
        }
        assert_eq!(FIXTURE_TEXT.replace("\r\n", "\n"), text, "run once with CANVAS_WRITE_FIXTURE=1");
    }

    #[test]
    fn the_fake_replays_a_chunk_by_the_offset_asked_for() {
        let pad = FakePad::with_image(ring_fixture_image(), Personality::XInput);
        let mut v = pad.vendor();
        v.send_report(&codec::read_request(45).unwrap()).unwrap();
        let mut buf = [0u8; 64];
        assert_eq!(v.read_input(&mut buf, 1).unwrap(), 64);
        let data = codec::parse_read_reply(&buf, 45, 45).unwrap();
        assert_eq!(data, &ring_fixture_image()[45..90]);
        // Nothing queued: nothing read.
        assert_eq!(v.read_input(&mut buf, 1).unwrap(), 0);
    }
}
