//! Native adapter for the ROYUAN MonsGeek keyboard (USB 3151:4015).
//!
//! The board is driven over its vendor HID interface (interface 2, usage page 0xFFFF, usage
//! 0x0002) with 65-byte feature reports. The key-press interfaces (0 and 1) are never opened.
//!
//! Three paths light it. **Live per-key (#10) is off by default** and turns on with the
//! environment variable [`LIVE_ENV`] (`CANVAS_RGB_ROYUAN_LIVE=1`), read once when the adapter is
//! built. With it off the adapter is the one #312 shipped: a 22 by 6 zone of 128 lamps, the
//! whole-board colour, and the stored still. With it on, live per-key is tried first and replaces
//! the other two, which stay as the fallback when a `0x0F` report is refused on this connection
//! (the zone is then still the 21 by 6 one: its cells are converted for the picture).
//!
//! **Live per-key (#10).** A frame for the matrix zone goes out as one `0x0F` frame
//! ([`sync_color_reports`]): seven reports, `0F 01 <page> 38 <last> 00 00 <ck>` then 56 RGB
//! bytes, the vendor's `sendSyncColor` (the Dynamic RGB app, for the M1 V5 HE `3151:5030`; seen
//! to light `3151:4015` on 2026-11-16, issue #10). It writes no flash, so none of the wear caps
//! below apply to it, and while it is on neither the whole-board `0x0E` colour nor a
//! `SET_USERPIC` picture is sent. One frame alone showed nothing on the board; a stream lit the
//! keys, so a frame goes out at most every [`LIVE_FRAME_INTERVAL`], a frame identical to the last
//! one sent is skipped, and the last frame is sent again whenever a frame arrives and
//! [`LIVE_KEEPALIVE`] has passed since the last send. The resend rides the engine's frames: if
//! the output pauses, nothing is resent and the board falls back to whatever it does unfed
//! (UNKNOWN). The slot order is column-major, bottom row first ([`key_slot`]); which key sits in
//! which slot is UNKNOWN beyond one observed column.
//!
//! **A board that ignores `0x0F` cannot be told apart over HID.** The adapter learns that a
//! report was refused only from an error on the feature-report write. A board that accepts the
//! write and shows nothing returns no error, so the adapter keeps sending live frames and the
//! keys stay dark; the fallback never starts. [`DeviceAdapter::read_back`] says what was last
//! sent, never what the board shows.
//!
//! The two older paths follow (#312). While a frame moves, the keyboard shows one colour for the whole
//! board: the frame's average, streamed as the single `0x0E` report. When the frame holds still
//! for the still window ([`STILL_AFTER`] at first), the adapter uploads it once as a stored
//! picture (`SET_USERPIC`, seven pages 100 ms apart, then light mode 13) and stops sending the
//! whole-board colour; the keys then show their own colours. A moving frame sends the
//! direct-mode report and the whole-board colour again, at once.
//!
//! A picture is a flash write, so the limits below keep the flash from wearing out (#312's
//! review):
//!
//! - the picture already in the flash is shown again with light mode 13, and not written again,
//!   when the new still is within [`STILL_TOLERANCE`] of it;
//! - once an upload starts it finishes, whatever the frame does: a half-written picture would
//!   only leave the flash torn. A frame that moves ends a picture *on show*, and every one of
//!   those abandons doubles the still window, up to [`STILL_AFTER_MAX`]; a picture that stays a
//!   minute puts it back to [`STILL_AFTER`];
//! - an attempt counts from before its first page goes out, and no more than
//!   [`UPLOADS_PER_HOUR_MAX`] attempts go out in a rolling hour or [`UPLOADS_PER_DAY_MAX`] in a
//!   rolling day, about 8.8k a year. Past that, a still keeps the whole-board colour until a
//!   slot frees. A board that refuses every page is counted the same way.
//!
//! The attempts and the picture's hash live in a small JSON file under the daemon's user
//! directory ([`StillStore`], read at start and written durably before every attempt), so a
//! restart cannot reset the caps or rewrite a picture the flash already holds. The file keeps
//! wall-clock Unix milliseconds; a failed write stops every upload for the rest of the run (an
//! attempt that is not on the disk must never reach the flash), and a file that is missing,
//! will not parse, lacks either field, or carries a stamp more than a day ahead holds every
//! upload off for [`STORE_HOLD_OFF`]. The counters fail closed, never open.
//!
//! Mode reports are bounded too, but a budget never keeps a wrong picture on the board
//! (#312 review passes 3, 4 and 5): a report that repeats the mode the board is already known to
//! be in on this connection is skipped, entering light mode 13 is capped at
//! [`MODES_13_PER_HOUR_MAX`] entries a rolling hour, and that cap is the only thing a budget
//! refuses. The report that takes a picture off the board and the direct report on a (re)connect
//! are always sent: they are bounded by their own causes, the entry cap and the reopen backoff
//! ([`RetryPolicy`], driven by the composite, 5 s doubling to 5 min). Past the entry cap the
//! board stays in direct mode and the whole-board colour streams. No upload starts while the
//! board is, or may be, in light mode 13: the mode must be confirmed direct on this connection
//! first.
//!
//! **A board that leaves direct mode on its own (#309)** keeps taking colour reports and shows
//! nothing. With live off and no picture on show, every [`MODE_POLL`] the adapter asks for the
//! light mode (`0x87`, a query) and reads the answer before its next report, waiting out the
//! rest of [`MODE_REPLY_GAP`] so that no frame is lost. Only a mode other than direct sends a
//! report, at most [`MODE_RESENDS_PER_HOUR_MAX`] times a rolling hour. Nothing is asked in light
//! mode 13 or with live on: what `0x87` answers there is UNKNOWN. Re-sending on a timer was
//! rejected: whether the firmware stores a mode report in flash is UNKNOWN.
//!
//! `sent_mode` is *certainty*, never a guess: it is set only after a send that returned Ok, and
//! cleared by every resume (the board may have lost its mode in any sleep), by a disconnect, and
//! by any mode report whose send returned an error (the report may have landed, so the next frame
//! sends direct mode — #312 review pass 5). A resume storm therefore costs one direct report per
//! wake, bounded only by the OS's event rate.

use async_trait::async_trait;
use canvas_proto::color::Rgb8;
use canvas_proto::device::{AdapterCapabilities, DeviceId, DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::traits::{AdapterError, DeviceAdapter};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::link::io_failure;

pub const VENDOR_ID: u16 = 0x3151;

/// The device this adapter drives itself, for the Help checklist (#580 R10). The name is the one
/// its device info reports, so the editor cannot invent a new one.
pub const SUPPORTED: &[(&str, u16, u16)] = &[("ROYUAN MonsGeek Keyboard", VENDOR_ID, PRODUCT_ID)];
pub const PRODUCT_ID: u16 = 0x4015;
const INTERFACE: i32 = 2;
const USAGE_PAGE: u16 = 0xFFFF;
const USAGE: u16 = 0x0002;
const REPORT_LEN: usize = 65;
/// Re-send the same colour at least this often.
const KEEPALIVE: Duration = Duration::from_secs(1);

// ---------------------------------------------------------------- mode read-back (#309)

/// How often the board is asked which light mode it is in. A board that left the mode is dark
/// for at most this long, and one query is two HID transfers, so 720 an hour is a small cost.
pub const MODE_POLL: Duration = Duration::from_secs(5);
/// The shortest gap between the query and the read of its answer (`royuan_check` waits 30 ms).
/// A frame that arrives sooner waits out the rest, then goes out: a frame may be the last one
/// (the black of a pause, a lock or a quit), so none is dropped.
const MODE_REPLY_GAP: Duration = Duration::from_millis(30);
/// The most mode resends in any rolling hour, the same as [`UPLOADS_PER_HOUR_MAX`]: 96 a day if
/// the board never stops leaving, against flash rated near 100k erase cycles, in case the
/// firmware stores the mode (UNKNOWN).
pub const MODE_RESENDS_PER_HOUR_MAX: usize = 4;
/// Unusable answers in a row before the adapter stops asking until the next connect.
pub const MODE_READ_FAILURES_MAX: u32 = 3;
const GET_LEDPARAM: u8 = 0x87;

/// The query for the board's light mode: `00 87 00 00 00 00 00 00 78`. It stores nothing.
pub fn light_mode_query() -> [u8; REPORT_LEN] {
    let mut r = [0u8; REPORT_LEN];
    r[1] = GET_LEDPARAM;
    r[8] = complement(u32::from(GET_LEDPARAM));
    r
}

/// The light mode in an answer to [`light_mode_query`] (`00 87 <mode> ...`, the report id
/// first). `None` for a short answer, another command's, or the query echoed back.
fn light_mode_of(reply: &[u8]) -> Option<u8> {
    let query = light_mode_query();
    (reply.len() >= 9
        && reply[0] == 0
        && reply[1] == GET_LEDPARAM
        && reply[..9] != query[..9])
        .then(|| reply[2])
}

// ---------------------------------------------------------------- live per-key (#10)

/// The environment variable that turns the live per-key path on: `CANVAS_RGB_ROYUAN_LIVE=1`.
///
/// Read once when the adapter is built ([`live_from`]); a change needs a daemon restart, not a
/// rebuild. Absent, empty or anything but `1` leaves live off, and the adapter behaves as it did
/// before #10. The other adapters have no settings file, and the daemon reads its switches the
/// same way (`CANVAS_RGB_FAKE_OPENRGB_PORT`, `CANVAS_RGB_OPENRGB`), so this follows them.
pub const LIVE_ENV: &str = "CANVAS_RGB_ROYUAN_LIVE";

/// Whether the live per-key path is wanted for the value of [`LIVE_ENV`]: only `1` turns it on.
pub fn live_from(value: Option<&str>) -> bool {
    value.map(str::trim) == Some("1")
}

/// The shortest gap between two live frames. The vendor's painter runs at 30 ms
/// (`L1 = 30` in the Dynamic RGB app, `dynrgb-index` bundle), so 33 ms is its rate. A frame that
/// arrives sooner is dropped: the engine sends the next one. Tunable; the visual pass
/// (`tools/kbd-map.py`) compares 16, 33, 66 and 100 ms.
pub const LIVE_FRAME_INTERVAL: Duration = Duration::from_millis(33);
/// A live frame identical to the last one sent is skipped, but sent again once this long has
/// passed since the last send, at the next frame that arrives. The resend is frame-driven: the
/// adapter has no timer, so a paused output stops it.
///
/// The board showed nothing from a single frame and kept the picture lit from a stream, so a
/// still picture needs resending. 100 ms is the longest gap seen to stay lit (2026-11-16: one
/// frame every 100 ms, issue #10); a longer one is UNKNOWN until the visual pass times it.
pub const LIVE_KEEPALIVE: Duration = Duration::from_millis(100);
/// Reports in one live frame.
pub const LIVE_PAGES: usize = 7;
/// Colour bytes in one live report; the length byte of every page, the last one included.
pub const LIVE_PAGE_DATA: usize = 56;
/// Lamps in the live grid: 21 columns of 6 (the vendor's painter grid).
pub const LIVE_SLOTS: usize = 126;
/// Colour bytes of a whole frame, padded to seven full pages: `LIVE_PAGES * LIVE_PAGE_DATA`.
const LIVE_PAYLOAD_BYTES: usize = LIVE_PAGES * LIVE_PAGE_DATA;
const SYNC_COLOR: u8 = 0x0F;

// ---------------------------------------------------------------- stills (#312)
//
// A stored picture is a flash write. The cadences that survived on a yc500 board are pages
// 100 ms apart and one upload per 10 s (docs/adapters.md, "Frame rate"), so the picture is only
// sent when the effect holds still; a frame that keeps moving stays on the whole-board colour.

/// How long the per-key frame must stay put before it is uploaded as a stored picture.
///
/// This is the window at the start; it doubles each time a shown picture is abandoned soon
/// after it appeared (see [`ABANDON_FAST`]), up to [`STILL_AFTER_MAX`].
pub const STILL_AFTER: Duration = Duration::from_secs(2);
/// The longest the still window grows to.
///
/// At 10 minutes a slow effect can still upload six pictures an hour, which is under
/// [`UPLOADS_PER_HOUR_MAX`]; past that the window would swallow a genuinely static frame.
pub const STILL_AFTER_MAX: Duration = Duration::from_secs(600);
/// A shown picture the frame moves away from sooner than this doubles the still window: the
/// effect is changing faster than a flash write can follow, so each write buys less.
const ABANDON_FAST: Duration = Duration::from_secs(30);
/// A picture that stays this long resets the still window to [`STILL_AFTER`]: the effect has
/// settled and the next still is worth its write.
const STILL_LONG: Duration = Duration::from_secs(60);
/// The shortest gap between two upload attempts; a still that changes sooner waits.
///
/// An attempt counts from before its first page goes out, so a refused page still uses the gap.
pub const UPLOAD_MIN_GAP: Duration = Duration::from_secs(10);
/// The most upload attempts in any rolling hour.
///
/// This, the daily cap and the still window bound the flash's erase cycles. A picture is one
/// erase of one 384-byte region, not 384 bytes of wear: the flash is rated for about 100k
/// erase cycles per sector, and at this cap a pathological effect reaches 4 an hour, 24 a day,
/// about 8.8k a year. A normal effect writes a handful a day: the window alone needs a still to
/// hold 2 s, doubling to 10 minutes as pictures keep being abandoned, and a still that holds a
/// minute puts it back.
pub const UPLOADS_PER_HOUR_MAX: usize = 4;
/// The most upload attempts in any rolling 24 hours (about 8.8k a year at the ceiling).
pub const UPLOADS_PER_DAY_MAX: usize = 24;
/// The most entries into light mode 13 in any rolling hour: showing a stored picture is the
/// report most likely to be a flash write if the firmware persists it, and it is the only mode
/// report a budget may refuse (#312 review pass 4, B-1).
pub const MODES_13_PER_HOUR_MAX: usize = 12;
/// How long a missing store file holds every upload off: a first run waits it out, and a deleted
/// file cannot buy attempts sooner than that (#312 review pass 4, S-2).
pub const STORE_HOLD_OFF: Duration = Duration::from_secs(600);
/// How long a store file that exists but cannot be trusted holds authorship off: its history is
/// lost, so the day is treated as spent (#312 review pass 4, S-2).
pub const LOST_HISTORY_HOLD_OFF: Duration = Duration::from_secs(86_400);
/// The gap between two pages of one upload.
const PAGE_GAP: Duration = Duration::from_millis(100);
/// The settle after the last page before light mode 13, as in the #311 device check.
const PICTURE_SETTLE: Duration = Duration::from_secs(2);
/// Two frames within this many steps in every channel are the same still.
///
/// It is also how close a new still has to be to the picture in the flash for light mode 13 to
/// show that picture instead of writing a new one: a dim breathing effect is quantised to a
/// step or two, so its peaks are the same picture.
const STILL_TOLERANCE: u8 = 1;
/// A rolling hour, for [`UPLOADS_PER_HOUR_MAX`].
const ONE_HOUR: Duration = Duration::from_secs(3_600);
/// A rolling day, for [`UPLOADS_PER_DAY_MAX`] and the stored attempts.
const ONE_DAY: Duration = Duration::from_secs(86_400);

/// The report that switches the keyboard to direct (host-driven) lighting.
pub fn direct_mode_report() -> [u8; REPORT_LEN] {
    let mut r = [0u8; REPORT_LEN];
    r[1..10].copy_from_slice(&[0x07, 0x15, 0x04, 0x04, 0x07, 0x00, 0x00, 0x00, 0xD4]);
    r
}

/// The report that sets the whole keyboard to one colour.
pub fn color_report(c: Rgb8) -> [u8; REPORT_LEN] {
    let mut r = [0u8; REPORT_LEN];
    r[1] = 0x0E;
    r[2] = c.r;
    r[3] = c.g;
    r[4] = c.b;
    r[8] = 255u8.wrapping_sub(0x0E).wrapping_sub(c.r).wrapping_sub(c.g).wrapping_sub(c.b);
    r
}

// ---------------------------------------------------------------- per-key reports (#311)
//
// The byte layout below came from other people's notes; the key map and the upload were then
// checked on this keyboard (#311, `docs/adapters.md`, "Checked on the device (2026-11-13)").
//
// The one per-key path stock firmware has is a *stored* picture: seven `SET_USERPIC` (0x0C)
// reports upload 128 slots of colour into the keyboard's flash, and light mode 13 shows it. It
// is not a live stream, so [`RoyuanAdapter::write_frame`] sends it only for a still (#312).

/// Colour slots in one picture: 128 on the yc500 family, three bytes each.
pub const PER_KEY_SLOTS: usize = 128;
/// Bytes in one picture: `PER_KEY_SLOTS` * 3.
pub const PER_KEY_BYTES: usize = PER_KEY_SLOTS * 3;
/// Reports in one picture upload.
pub const PER_KEY_PAGES: usize = 7;
/// Picture bytes in one report (the last report carries the remaining 48).
pub const PER_KEY_PAGE_DATA: usize = 56;
/// Rows in the zone's matrix; the slot order runs up each column.
pub const KEY_ROWS: usize = 6;
/// Columns in the zone's matrix: the live grid's 21 columns of 6.
pub const KEY_COLS: usize = LIVE_SLOTS / KEY_ROWS;

const SET_USERPIC: u8 = 0x0C;
const SET_LEDPARAM: u8 = 0x07;
const MODE_USER_PICTURE: u8 = 13;
/// Light mode 21, "Screen Sync": canvas-rgb's own mode, the one the direct-mode report sets.
const MODE_DIRECT: u8 = 21;

/// The wait before the first open attempt of a missing keyboard, and the base the delay grows
/// from (#312 review pass 3, S1c).
pub const RETRY: Duration = Duration::from_secs(5);
/// A keyboard that drops again sooner than this after connecting doubles its wait.
pub const FLAP: Duration = Duration::from_secs(30);
/// A keyboard that stays up this long starts its wait again from [`RETRY`].
pub const SETTLED: Duration = Duration::from_secs(300);
/// The longest wait between open attempts.
pub const RETRY_MAX: Duration = Duration::from_secs(300);

/// The zone LED a matrix cell holds, which is the slot of a live `0x0F` frame: the grid runs up
/// each column, six rows to a column, the bottom row first (#10).
///
/// `row` 0 is the top row. The slot is `col * 6 + (5 - row)`; `None` for a position outside the
/// 21 by 6 grid. **Assumption, one observed column:** on the board the slots N, H, Y, 6, F5 lit
/// as one column from the bottom (2026-11-16), so this treats the live grid as a plain 21 by 6
/// grid, with no stagger correction between rows. The firmware's own key matrix puts B, not N,
/// in the column of H, Y, 6 and F5, so the two grids differ at least on the bottom letter row;
/// which key sits in which slot is UNKNOWN beyond that one column (`tools/kbd-map.py` records
/// it, the visual pass).
pub fn key_slot(row: usize, col: usize) -> Option<usize> {
    (row < KEY_ROWS && col < KEY_COLS).then(|| col * KEY_ROWS + (KEY_ROWS - 1 - row))
}

/// The row and column of a slot, the inverse of [`key_slot`]. A slot past the grid gives a
/// column past the last one.
pub fn slot_position(slot: usize) -> (usize, usize) {
    (KEY_ROWS - 1 - slot % KEY_ROWS, slot / KEY_ROWS)
}

/// The slot a stored picture gives a matrix cell: the picture runs *down* each column from the
/// top row, `col * 6 + row` (checked on the device, 2026-11-13: slot 9 is A). The picture and the
/// live frame share a cell's column and row; whether they light the same physical key is
/// UNKNOWN (the stagger above).
fn still_slot(row: usize, col: usize) -> usize {
    col * KEY_ROWS + row
}

/// The zone's matrix: `map[row * KEY_COLS + col]` is the zone LED of the cell, which is its live
/// slot. All 126 cells map; no cell is a gap, because which positions have no key is UNKNOWN
/// (the slots the layout does not use stay whatever the effect paints there, and the visual pass
/// settles which those are).
pub fn key_map() -> Vec<Option<u32>> {
    (0..KEY_ROWS)
        .flat_map(|row| (0..KEY_COLS).map(move |col| key_slot(row, col).map(|slot| slot as u32)))
        .collect()
}

/// Columns of the zone's matrix while live is off: 128 slots in columns of 6, rounded up. This is
/// the shape the adapter had before #10, and it is the one every saved scene was built against.
pub const LEGACY_KEY_COLS: usize = PER_KEY_SLOTS.div_ceil(KEY_ROWS);

/// The slot a key has in a stored picture, the matrix the adapter shows while live is off: the
/// matrix runs down each column, six rows to a column.
///
/// `row` 0 is the top row. The slot is `col * 6 + row`; `None` for a row past the sixth or a
/// position past the last slot (a row of 6 would alias the next column). Which key sits at
/// which row and column is per board (the table in `docs/adapters.md`).
pub fn legacy_key_slot(row: usize, col: usize) -> Option<usize> {
    let slot = col.checked_mul(KEY_ROWS)?.checked_add(row)?;
    (row < KEY_ROWS && slot < PER_KEY_SLOTS).then_some(slot)
}

/// The row and column of a stored-picture slot, the inverse of [`legacy_key_slot`].
pub fn legacy_slot_position(slot: usize) -> (usize, usize) {
    (slot % KEY_ROWS, slot / KEY_ROWS)
}

/// The zone's key matrix while live is off: `map[row * LEGACY_KEY_COLS + col]` is the slot of the
/// key there, or `None` for the positions past the last slot (the four bottom rows of the last
/// column).
pub fn legacy_key_map() -> Vec<Option<u32>> {
    (0..KEY_ROWS)
        .flat_map(|row| {
            (0..LEGACY_KEY_COLS).map(move |col| legacy_key_slot(row, col).map(|slot| slot as u32))
        })
        .collect()
}

/// A zone frame as the stored picture holds it: the cell of each LED keeps its colour, and the
/// picture's slots run down each column from the top where the zone's run up from the bottom.
/// Colours past the grid are dropped, and slots the grid does not reach (126 and 127) are black.
fn zone_to_picture(colors: &[Rgb8]) -> Vec<Rgb8> {
    let mut picture = vec![Rgb8::BLACK; PER_KEY_SLOTS];
    for (led, color) in colors.iter().take(LIVE_SLOTS).enumerate() {
        let (row, col) = slot_position(led);
        picture[still_slot(row, col)] = *color;
    }
    picture
}

/// The whole-board colour for a frame: the arithmetic mean of each channel over the colours
/// the matrix shows, rounded to the nearest step.
///
/// The keyboard has one whole-board LED, so it shows one colour whatever the frame holds. The
/// mean runs over the first [`PER_KEY_SLOTS`] colours, the ones the matrix has a key for: a
/// longer frame drops its extra colours as the picture does, and a shorter frame averages the
/// colours it has (so a one-colour frame is that colour, exactly as before). An empty frame is
/// black.
///
/// This is the same area average the board showed before #312: with the default `AreaAverage`
/// sampling, the old one-LED zone's cell was the whole rect, so its colour was this mean.
pub fn frame_color(colors: &[Rgb8]) -> Rgb8 {
    let shown = &colors[..colors.len().min(PER_KEY_SLOTS)];
    if shown.is_empty() {
        return Rgb8::BLACK;
    }
    let n = shown.len() as u32;
    let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
    for c in shown {
        r += u32::from(c.r);
        g += u32::from(c.g);
        b += u32::from(c.b);
    }
    let mean = |sum: u32| ((sum + n / 2) / n) as u8;
    Rgb8::new(mean(r), mean(g), mean(b))
}

/// A frame as the picture holds it: its first [`PER_KEY_SLOTS`] colours, padded with black
/// where the frame is short, which is what the seven reports write. Two frames with the same
/// slots make the same picture, so they are compared in this form.
fn picture_slots(frame: &[Rgb8]) -> Vec<Rgb8> {
    let mut slots = frame[..frame.len().min(PER_KEY_SLOTS)].to_vec();
    slots.resize(PER_KEY_SLOTS, Rgb8::BLACK);
    slots
}

/// A hash of a picture's slots, the form the store keeps them in.
///
/// The store cannot carry a frame back into the adapter, but it can tell one picture from
/// another: a still that hashes to the stored picture is the picture the flash holds. (The
/// default hasher is fixed-key, so the hash is the same in the next run; it is not a stable
/// contract across compiler versions, and a mismatch only costs one write.)
fn picture_hash(slots: &[Rgb8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for c in slots {
        (c.r, c.g, c.b).hash(&mut hasher);
    }
    hasher.finish()
}

/// What the keyboard's stills keep between runs (#312 review: the restart loop).
///
/// The counters are the wear bound, so they outlive the process: without them a daemon restart
/// would reset the caps, and a crash loop would write the flash on every start. The picture's
/// hash means a restart does not rewrite a picture the flash already holds, and never shows a
/// picture a crash left half written. The picture-mode stamps mean a crash loop cannot enter
/// light mode 13 more often than the cap allows (#312 review pass 4, S-1).
///
/// Every field is required: an empty object is a broken file, not an empty history, or a
/// truncated file would reset the counters with no hold-off (#312 review pass 3, S5).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredStills {
    /// The wall-clock time of each upload attempt of the last day, as Unix milliseconds,
    /// oldest first.
    pub attempts_ms: Vec<u64>,
    /// The hash of the picture the flash holds, when the last upload finished whole. Cleared
    /// before an upload's first page and set again once its last page lands, so a crash in the
    /// middle leaves nothing to show (#312 review pass 3, S2).
    pub picture: Option<u64>,
    /// The wall-clock time of each entry into light mode 13 in the last hour, as Unix
    /// milliseconds, oldest first.
    pub modes_13_ms: Vec<u64>,
}

/// Where [`StoredStills`] lives: a small JSON file under the daemon's user directory.
///
/// The daemon passes the path in (`crates/canvas-daemon/src/composite.rs`), never
/// `%ProgramData%`.
pub trait StillStore: Send + Sync {
    /// Reads the stored state. `Ok(None)` means there is no file (a first run, or one someone
    /// deleted); an error means the file is there but cannot be trusted, so its history is lost.
    fn load(&self) -> Result<Option<StoredStills>, String>;
    /// Writes the state back, durably. An error means no upload may start (the counters cannot
    /// be trusted), so the run stops writing the flash and says so once.
    fn save(&self, stored: &StoredStills) -> Result<(), String>;
}

/// The real store: one small JSON file, written through a temp file, an fsync and a rename.
pub struct FileStillStore {
    path: std::path::PathBuf,
}

impl FileStillStore {
    /// A store at `path`.
    pub fn new(path: impl Into<std::path::PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The file this store reads and writes.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl StillStore for FileStillStore {
    fn load(&self) -> Result<Option<StoredStills>, String> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| format!("{}: {e}", self.path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", self.path.display())),
        }
    }

    fn save(&self, stored: &StoredStills) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(stored).map_err(|e| e.to_string())?;
        let dir = self
            .path
            .parent()
            .ok_or_else(|| format!("{} has no parent directory", self.path.display()))?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // A temp file in the same directory, flushed to the disk, then renamed over the target:
        // a crash or a power cut either leaves the old file or the new one, never half of it
        // (#312 review pass 3, B1: the attempt must be on the disk before page 0 goes out).
        let tmp = self.path.with_extension("json.tmp");
        let mut file = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::io::Write::write_all(&mut file, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
        file.sync_all().map_err(|e| format!("{}: {e}", tmp.display()))?;
        drop(file);
        std::fs::rename(&tmp, &self.path).map_err(|e| format!("{}: {e}", self.path.display()))
    }
}

/// The wall clock now, as Unix milliseconds: what the store keeps.
fn unix_ms_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// One upload attempt, on both clocks the adapter needs (#312 review B1).
struct Attempt {
    /// The caller's clock, for the rolling windows.
    at: Instant,
    /// The wall clock it happened at, as Unix milliseconds, for the store.
    unix_ms: u64,
}

/// The wait between open attempts for a keyboard that keeps dropping (#312 review pass 3, S1c).
///
/// A keyboard that drops again within [`FLAP`] of connecting doubles the wait, from [`RETRY`]
/// to [`RETRY_MAX`]; one that stayed up for [`SETTLED`] starts again from [`RETRY`]. A USB
/// endpoint that re-enumerates every few seconds would otherwise send its direct-mode report,
/// and a picture with it, on every cycle. The composite drives this; the tests drive it with
/// the same simulated clock as the adapter.
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    /// The wait to apply before the next open attempt.
    delay: Duration,
    /// The earliest time the next open may be tried.
    not_before: Option<Instant>,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl RetryPolicy {
    /// A policy that waits [`RETRY`] first.
    pub fn new() -> Self {
        Self { delay: RETRY, not_before: None }
    }

    /// The wait currently in force.
    pub fn delay(&self) -> Duration {
        self.delay
    }

    /// Whether an open may be tried at `now`.
    pub fn may_open(&self, now: Instant) -> bool {
        self.not_before.is_none_or(|at| now >= at)
    }

    /// The keyboard connected at `now`; a later [`Self::dropped`] measures how long it stayed up.
    pub fn connected(&mut self, _now: Instant) {
        self.not_before = None;
    }

    /// The connection that opened at `opened` has gone at `now`: charge the drop.
    pub fn dropped(&mut self, now: Instant, opened: Instant) {
        self.delay = next_delay(self.delay, now.saturating_duration_since(opened));
        self.not_before = Some(now + self.delay);
    }

    /// An open was tried at `now` and failed: wait the current delay before the next one.
    pub fn failed(&mut self, now: Instant) {
        self.not_before = Some(now + self.delay);
    }
}

/// The wait after a connection that stayed up for `up_for`.
fn next_delay(current: Duration, up_for: Duration) -> Duration {
    if up_for >= SETTLED {
        RETRY
    } else if up_for < FLAP {
        (current * 2).min(RETRY_MAX)
    } else {
        current
    }
}

/// Whether `b` is a different frame from `a`: another length, or any channel more than
/// [`STILL_TOLERANCE`] away. A drift of one step in a channel is the same still.
fn frames_differ(a: &[Rgb8], b: &[Rgb8]) -> bool {
    a.len() != b.len()
        || a.iter().zip(b).any(|(x, y)| {
            x.r.abs_diff(y.r) > STILL_TOLERANCE
                || x.g.abs_diff(y.g) > STILL_TOLERANCE
                || x.b.abs_diff(y.b) > STILL_TOLERANCE
        })
}

/// The sum-complement checksum the family uses: `0xFF - (sum & 0xFF)`.
fn complement(sum: u32) -> u8 {
    0xFF - (sum & 0xFF) as u8
}

/// One report of the stored-picture upload: report `page` (0 to 6) of `frame`.
///
/// `frame` holds the colour of each slot in slot order; slots past its end go out black, and
/// colours past slot 127 are dropped.
/// Layout of the 65 bytes (index 0 is the report id): `[0]` 0x00, `[1]` 0x0C, `[2]` 0x00,
/// `[3]` 0x80 and `[4]` 0x01 (the length 384, little-endian), `[5]` page, `[6]` and `[7]`
/// 0x00, `[8]` checksum over `[1..=7]`, `[9..]` up to 56 bytes of R, G, B per slot, in slot
/// order, zero-padded. Page 6 carries 48 bytes.
pub fn per_key_report(page: usize, frame: &[Rgb8]) -> [u8; REPORT_LEN] {
    assert!(page < PER_KEY_PAGES, "a picture has {PER_KEY_PAGES} reports");
    let mut r = [0u8; REPORT_LEN];
    r[1] = SET_USERPIC;
    r[3] = (PER_KEY_BYTES & 0xFF) as u8;
    r[4] = (PER_KEY_BYTES >> 8) as u8;
    r[5] = page as u8;
    r[8] = complement(r[1..8].iter().map(|b| u32::from(*b)).sum());
    let start = page * PER_KEY_PAGE_DATA;
    let end = (start + PER_KEY_PAGE_DATA).min(PER_KEY_BYTES);
    for (i, byte) in (start..end).enumerate() {
        let c = frame.get(byte / 3).copied().unwrap_or(Rgb8::BLACK);
        r[9 + i] = [c.r, c.g, c.b][byte % 3];
    }
    r
}

/// All seven reports of one picture upload, in the order they are sent.
pub fn per_key_reports(frame: &[Rgb8]) -> [[u8; REPORT_LEN]; PER_KEY_PAGES] {
    std::array::from_fn(|page| per_key_report(page, frame))
}

/// The colour bytes of a live frame: R, G, B per slot in slot order, [`LIVE_SLOTS`] slots, black
/// where `frame` is short, colours past the grid dropped, zero-padded to seven full pages.
fn live_payload(frame: &[Rgb8]) -> [u8; LIVE_PAYLOAD_BYTES] {
    let mut payload = [0u8; LIVE_PAYLOAD_BYTES];
    for (slot, c) in frame.iter().take(LIVE_SLOTS).enumerate() {
        payload[slot * 3..slot * 3 + 3].copy_from_slice(&[c.r, c.g, c.b]);
    }
    payload
}

/// One report of a live frame: report `page` (0 to 6) of `payload`.
///
/// Layout of the 65 bytes (index 0 is the report id): `[0]` 0x00, `[1]` 0x0F, `[2]` 0x01,
/// `[3]` page, `[4]` 0x38 (56, the length of *every* page, the last included), `[5]` 1 on page 6
/// and 0 before, `[6]` and `[7]` 0x00, `[8]` the checksum `255 - (sum([1..=7]) & 255)`, `[9..65]`
/// 56 colour bytes. Page 6 carries 42 colour bytes and 14 of padding.
fn sync_color_report(page: usize, payload: &[u8; LIVE_PAYLOAD_BYTES]) -> [u8; REPORT_LEN] {
    assert!(page < LIVE_PAGES, "a live frame has {LIVE_PAGES} reports");
    let mut r = [0u8; REPORT_LEN];
    r[1] = SYNC_COLOR;
    r[2] = 0x01;
    r[3] = page as u8;
    r[4] = LIVE_PAGE_DATA as u8;
    r[5] = u8::from(page == LIVE_PAGES - 1);
    r[8] = complement(r[1..8].iter().map(|b| u32::from(*b)).sum());
    r[9..9 + LIVE_PAGE_DATA]
        .copy_from_slice(&payload[page * LIVE_PAGE_DATA..(page + 1) * LIVE_PAGE_DATA]);
    r
}

/// All seven reports of one live frame, in the order they are sent: the frame's first
/// [`LIVE_SLOTS`] colours in slot order, black where it is short, nothing written to flash.
pub fn sync_color_reports(frame: &[Rgb8]) -> [[u8; REPORT_LEN]; LIVE_PAGES] {
    let payload = live_payload(frame);
    std::array::from_fn(|page| sync_color_report(page, &payload))
}

/// The report that shows the stored picture: light mode 13 ("User Picture").
///
/// Layout: `[1]` 0x07, `[2]` 0x0D, `[3]` speed 3, `[4]` brightness 4, `[5]` 0x00 (the
/// yc500 user picture has no slot byte), `[6]` 0x00, `[7]` 0xC8, `[8]` 0xC8 (the colour bytes
/// the vendor app sends in this mode; what the firmware does with them is unknown) and `[9]`
/// the checksum over `[1..=8]`.
pub fn user_picture_mode_report() -> [u8; REPORT_LEN] {
    let mut r = [0u8; REPORT_LEN];
    r[1..9].copy_from_slice(&[SET_LEDPARAM, MODE_USER_PICTURE, 3, 4, 0, 0, 0xC8, 0xC8]);
    r[9] = complement(r[1..9].iter().map(|b| u32::from(*b)).sum());
    r
}

fn device_id() -> DeviceId {
    DeviceId(format!("royuan:{VENDOR_ID:04x}:{PRODUCT_ID:04x}"))
}

// ---------------------------------------------------------------- transport

/// An open handle that can send one feature report and read one back.
///
/// This is the seam the tests fake (the guard test over the daemon's adapters needs to see the
/// reports the keyboard sends), the way the service's `PortIo` and `FanChip` are.
pub trait Transport: Send + Sync {
    fn send_feature(&mut self, data: &[u8]) -> Result<(), String>;
    /// Reads the feature report into `buf` (`buf[0]` is the report id) and returns its length.
    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize, String>;
}

/// Finds and opens the vendor interface.
///
/// The seam the tests fake; the product uses [`HidOpener`].
pub trait Opener: Send + Sync {
    /// True when the vendor interface is present.
    fn present(&self) -> bool;
    /// Opens the vendor interface. `Ok(None)` when it is not there.
    fn open(&self) -> Result<Option<Box<dyn Transport>>, String>;
}

/// `HidDevice` is `Send` but not `Sync`; the mutex supplies `Sync` (it is never contended).
struct HidTransport(std::sync::Mutex<hidapi::HidDevice>);

impl Transport for HidTransport {
    fn send_feature(&mut self, data: &[u8]) -> Result<(), String> {
        let dev = self.0.get_mut().map_err(|e| e.to_string())?;
        dev.send_feature_report(data).map_err(|e| e.to_string())
    }

    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        let dev = self.0.get_mut().map_err(|e| e.to_string())?;
        dev.get_feature_report(buf).map_err(|e| e.to_string())
    }
}

struct HidOpener;

impl HidOpener {
    fn find_path(api: &hidapi::HidApi) -> Option<std::ffi::CString> {
        api.device_list()
            .find(|d| {
                d.vendor_id() == VENDOR_ID
                    && d.product_id() == PRODUCT_ID
                    && d.interface_number() == INTERFACE
                    && d.usage_page() == USAGE_PAGE
                    && d.usage() == USAGE
            })
            .map(|d| d.path().to_owned())
    }
}

impl Opener for HidOpener {
    fn present(&self) -> bool {
        hidapi::HidApi::new().map(|api| Self::find_path(&api).is_some()).unwrap_or(false)
    }

    fn open(&self) -> Result<Option<Box<dyn Transport>>, String> {
        let api = hidapi::HidApi::new().map_err(|e| e.to_string())?;
        match Self::find_path(&api) {
            None => Ok(None),
            Some(path) => {
                let dev = api.open_path(&path).map_err(|e| e.to_string())?;
                Ok(Some(Box::new(HidTransport(std::sync::Mutex::new(dev)))))
            }
        }
    }
}

// ---------------------------------------------------------------- adapter

pub struct RoyuanAdapter {
    opener: Box<dyn Opener>,
    dev: Option<Box<dyn Transport>>,
    /// Colour and time of the last successful whole-board send.
    last_sent: Option<(Rgb8, Instant)>,
    /// Last colour handed to `write_frame` that went out (for `read_back`).
    last_color: Rgb8,
    /// The resume count when the keyboard last got its direct-mode report.
    seen_resume: u64,
    /// Set after a resume (or a refused picture): the next write sends the direct-mode report.
    direct_pending: bool,
    /// The still picture: when the per-key frame last moved, and the upload in flight (#312).
    picture: Picture,
    /// What the keyboard's flash holds (#312 review S3): a picture it holds whole, or nothing
    /// we can trust. A reconnect does not clear it: the flash keeps what it was given; a daemon
    /// restart keeps only its hash, from the store.
    flash: Flash,
    /// Every upload attempt of the last day, oldest first (#312 review B1, S1): one entry per
    /// try, before its first page goes out, so a refused page is still counted and gapped.
    attempts: VecDeque<Attempt>,
    /// Where the attempts and the picture's hash are kept between runs, when the daemon gave
    /// the adapter a file. `None` keeps them in memory only (the tests and the probes).
    store: Option<Box<dyn StillStore>>,
    /// While this has not passed, no upload starts: the store file is missing, so the counters
    /// are treated as spent for ten minutes (#312 review pass 4, S-2).
    hold_off_until: Option<Instant>,
    /// While this has not passed, no upload starts: the store file is there but its history is
    /// lost, so the day is treated as spent (#312 review pass 4, S-2).
    day_full_until: Option<Instant>,
    /// When the store last refused a save: while it is less than a second old no save is retried
    /// and no upload starts, so a dead disk is not hammered and an attempt that is not durable
    /// never reaches the flash (#312 review pass 3, B1). No latch: the first attempt after the
    /// second tries the save again, and a save that lands clears this.
    save_failed_at: Option<Instant>,
    /// The last time a failed save was logged, so the log is one line an hour, not one a frame.
    save_logged_at: Option<Instant>,
    /// The mode the keyboard was last told to use on this connection: 21 for direct, 13 for a
    /// stored picture. A report that would repeat it is not sent (#312 review pass 3, S1a).
    sent_mode: Option<u8>,
    /// Every entry into light mode 13 of the last hour: the one report a budget may refuse
    /// (#312 review pass 4, B-1). Kept per process and in the store.
    mode_13s: VecDeque<Attempt>,
    /// When a resume last put the direct mode back, so a wake's repeats are not re-sent.
    /// The caller's clock at the last entry point: every stamp the adapter makes goes through
    /// it, so a test that drives simulated time drives all of it (#312 review pass 4, S-3).
    now: Instant,
    /// How long a still has to hold before it uploads. Doubled when a shown picture is
    /// abandoned soon after it appears, back to [`STILL_AFTER`] after a picture that stays.
    still_after: Duration,
    /// The live per-key path (#10).
    live: Live,
    /// The light mode read-back (#309).
    watch: ModeWatch,
}

/// The light mode read-back's state (#309).
#[derive(Default)]
struct ModeWatch {
    /// When the query still waiting for its read went out.
    asked: Option<Instant>,
    /// When the next query is due; `None` until the first frame of a connection or a mode report.
    due: Option<Instant>,
    /// Unusable answers in a row on this connection.
    failures: u32,
    /// Every mode resend of the last hour. It outlives a reconnect.
    resends: VecDeque<Instant>,
    /// The hourly bound has been logged on this connection.
    bound_logged: bool,
}

impl ModeWatch {
    /// Forgets a query in flight and starts the wait again: the mode was just set, or another
    /// report is about to overwrite the answer.
    fn restart(&mut self) {
        self.asked = None;
        self.due = None;
    }

    fn failed(&mut self, why: &str) {
        self.failures += 1;
        if self.failures == MODE_READ_FAILURES_MAX {
            tracing::warn!(
                error = %why,
                "the keyboard's light mode cannot be read; canvas-rgb stops checking it until \
                 the keyboard connects again"
            );
        }
    }
}

/// The live per-key path's state (#10).
struct Live {
    /// The setting: whether live per-key is wanted at all ([`LIVE_ENV`] at build time). It also
    /// picks the zone's shape: 21 by 6 (126 lamps) with it, 22 by 6 (128 lamps) without.
    wanted: bool,
    /// Set when a `0x0F` report errored on this connection: the whole-board colour and the
    /// stills take over until the keyboard connects again.
    failed: bool,
    /// The colour bytes of the last frame that went out, and when its last page landed.
    last: Option<(Box<[u8; LIVE_PAYLOAD_BYTES]>, Instant)>,
    /// A refused live frame logs one line, not one a frame.
    warned: bool,
}

impl Live {
    fn new(wanted: bool) -> Self {
        Self { wanted, failed: false, last: None, warned: false }
    }

    /// A new connection: the board has not seen a frame, and a refusal may not repeat.
    fn reset(&mut self) {
        self.failed = false;
        self.last = None;
        self.warned = false;
    }
}

/// What the keyboard's flash holds (#312 review S3).
///
/// `GET_USERPIC` returns stale data (docs/adapters.md), so the adapter remembers what it wrote
/// rather than asking the board. An upload that stopped before its last page left some pages of
/// a new picture over the old one, and the board would show that torn picture if it ever entered
/// light mode 13 on its own: [`Flash::Unknown`] makes the next still write all seven pages.
#[derive(Default)]
enum Flash {
    /// Nothing uploaded in this run, or an upload ended before its last page.
    #[default]
    Unknown,
    /// The hash of a whole picture a previous run wrote and stored: enough to tell whether a
    /// still is the picture in the flash, not enough to compare step by step.
    Hashed(u64),
    /// A whole picture, its 128 slots in slot order.
    Known(Vec<Rgb8>),
}

/// The stored-picture state (#312), for one connection.
#[derive(Default)]
struct Picture {
    /// The frame the still window is measured against.
    baseline: Option<Vec<Rgb8>>,
    /// When `baseline` arrived.
    since: Option<Instant>,
    /// The latest frame within tolerance of `baseline`: the picture a still uploads.
    latest: Option<Vec<Rgb8>>,
    /// The upload in flight, if any.
    upload: Option<Upload>,
    /// True while light mode 13 shows a stored picture: no whole-board colour goes out then.
    showing: bool,
    /// When light mode 13 last showed the picture; the still window backs off from it.
    shown_at: Option<Instant>,
    /// A refused upload logs one line, not one a frame.
    warned: bool,
}

/// One upload: its seven pages, then the mode report that shows the picture.
struct Upload {
    /// The picture's 128 slots, in slot order, as the seven reports write them.
    frame: Vec<Rgb8>,
    /// The seven reports, built once when the upload starts.
    reports: Box<[[u8; REPORT_LEN]; PER_KEY_PAGES]>,
    /// How many pages have gone out. [`PER_KEY_PAGES`] means the mode report is all that is
    /// left, and an abandon from here leaves a whole picture in the flash.
    next: usize,
    /// The earliest time the next report may go.
    at: Instant,
}

impl Default for RoyuanAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl RoyuanAdapter {
    pub fn new() -> Self {
        Self::with_opener(Box::new(HidOpener))
    }

    /// Whether [`LIVE_ENV`] asks for the live path in this process: read when an adapter is built.
    fn live_wanted_by_env() -> bool {
        live_from(std::env::var(LIVE_ENV).ok().as_deref())
    }

    /// The adapter with an opener and a store of the caller's.
    ///
    /// The product passes the file under the daemon's user directory, so the counters and the
    /// picture's hash outlive a restart (#312 review). The adapter reads it here, once: a store
    /// that cannot be read holds every upload off for [`STORE_HOLD_OFF`] and leaves the picture
    /// unknown, which is the closed way round.
    pub fn with_store(opener: Box<dyn Opener>, store: Box<dyn StillStore>) -> Self {
        let mut adapter = Self::with_opener(opener);
        adapter.store = Some(store);
        adapter.load_stored();
        adapter
    }

    /// The real keyboard over HID, with its counters and picture hash in `store`.
    pub fn with_file_store(store: Box<dyn StillStore>) -> Self {
        Self::with_store(Box::new(HidOpener), store)
    }

    /// The adapter with an opener of the caller's.
    ///
    /// The product uses the HID opener; the tests use a fake one, so they can count the
    /// reports the keyboard sends. Without a store the counters and the picture live in memory
    /// only.
    pub fn with_opener(opener: Box<dyn Opener>) -> Self {
        Self::with_opener_live(opener, Self::live_wanted_by_env())
    }

    /// [`with_opener`](Self::with_opener) with the live path chosen by the caller instead of by
    /// [`LIVE_ENV`], so a test does not depend on the environment it runs in.
    pub fn with_opener_live(opener: Box<dyn Opener>, live: bool) -> Self {
        Self {
            opener,
            dev: None,
            last_sent: None,
            last_color: Rgb8::BLACK,
            seen_resume: crate::resume_epoch(),
            direct_pending: false,
            picture: Picture::default(),
            flash: Flash::Unknown,
            attempts: VecDeque::new(),
            store: None,
            hold_off_until: None,
            day_full_until: None,
            save_failed_at: None,
            save_logged_at: None,
            sent_mode: None,
            mode_13s: VecDeque::new(),
            now: Instant::now(),
            still_after: STILL_AFTER,
            live: Live::new(live),
            watch: ModeWatch::default(),
        }
    }

    /// Turns the live per-key path on or off (it starts as [`LIVE_ENV`] says, which is off unless
    /// set). Off, the keyboard shows the whole-board colour while a frame moves and a stored
    /// still when it holds, and the zone is the 22 by 6 one of 128 lamps; the next `discover`
    /// reports the new shape.
    pub fn set_live(&mut self, on: bool) {
        self.live.wanted = on;
        self.live.reset();
        if on && self.dev.is_some() {
            // The board may be showing a stored picture (light mode 13): live frames need
            // direct mode, so the next write puts it back.
            self.drop_picture(self.now);
            self.direct_pending = true;
        }
    }

    /// Whether frames go out as live per-key frames now: wanted, and not refused since the
    /// keyboard connected.
    pub fn live_active(&self) -> bool {
        self.live.wanted && !self.live.failed
    }

    /// Reads the store into the counters, the picture and the picture-mode stamps.
    ///
    /// The stamps are wall-clock Unix milliseconds (#312 review pass 3, S3): a stamp in the
    /// future (the clock was set back) counts as now, so it still holds its slot; a newest stamp
    /// more than a day ahead is a broken file. A file that is not there at all (a first run, or
    /// one someone deleted) waits out [`STORE_HOLD_OFF`]; a file that is there but unreadable,
    /// unparsable or clock-skewed has lost its history, so the day is treated as spent
    /// (#312 review pass 4, S-2).
    fn load_stored(&mut self) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let stored = match store.load() {
            Ok(Some(stored)) => stored,
            Ok(None) => {
                tracing::info!(
                    "the keyboard's still bookkeeping is not there; uploads wait ten minutes"
                );
                self.hold_off_until = Some(self.now + STORE_HOLD_OFF);
                return;
            }
            Err(e) => {
                self.lost_history(e);
                return;
            }
        };
        let now_ms = unix_ms_now();
        let newest = stored
            .attempts_ms
            .iter()
            .chain(stored.modes_13_ms.iter())
            .copied()
            .max()
            .unwrap_or(0);
        if newest > now_ms.saturating_add(ONE_DAY.as_millis() as u64) {
            self.lost_history(format!(
                "its newest stamp is {} ms in the future",
                newest - now_ms
            ));
            return;
        }
        let now = self.now;
        for stamp in stored.attempts_ms {
            // Clamped at the base: a stamp from the future cannot be mapped onto the caller's
            // clock, and counting it as now keeps its slot spent.
            let age = Duration::from_millis(now_ms.saturating_sub(stamp));
            if age >= ONE_DAY {
                continue;
            }
            let at = now.checked_sub(age).unwrap_or(now);
            self.attempts.push_back(Attempt { at, unix_ms: stamp });
        }
        for stamp in stored.modes_13_ms {
            let age = Duration::from_millis(now_ms.saturating_sub(stamp));
            if age >= ONE_HOUR {
                continue;
            }
            let at = now.checked_sub(age).unwrap_or(now);
            self.mode_13s.push_back(Attempt { at, unix_ms: stamp });
        }
        self.flash = match stored.picture {
            Some(hash) => Flash::Hashed(hash),
            None => Flash::Unknown,
        };
    }

    /// The store file is there but cannot be trusted: its history is gone, so the day is spent
    /// rather than opened again after ten minutes. A file that could be reset by writing
    /// rubbish into it would make the caps worthless (#312 review pass 4, S-2).
    fn lost_history(&mut self, why: String) {
        tracing::warn!(
            error = %why,
            "the keyboard's still bookkeeping cannot be trusted; no picture uploads for a day"
        );
        self.day_full_until = Some(self.now + LOST_HISTORY_HOLD_OFF);
        self.flash = Flash::Unknown;
        self.attempts.clear();
        self.mode_13s.clear();
    }

    /// Writes the counters and the picture's hash back, durably.
    ///
    /// The error is returned, not swallowed: an attempt that is not on the disk must not reach
    /// the flash, so [`Self::start_upload`] refuses to send page 0 (#312 review pass 3, B1).
    /// One line an hour is logged. A failed save refuses this attempt only: the next save is
    /// tried again once a second has passed, so a disk that comes back lets the picture return.
    fn persist(&mut self, now: Instant) -> Result<(), ()> {
        if self.save_retry_waiting(now) {
            return Err(());
        }
        let Some(store) = self.store.as_ref() else {
            return Ok(());
        };
        let stored = StoredStills {
            attempts_ms: self.attempts.iter().map(|a| a.unix_ms).collect(),
            picture: match &self.flash {
                Flash::Known(frame) => Some(picture_hash(frame)),
                Flash::Hashed(hash) => Some(*hash),
                Flash::Unknown => None,
            },
            modes_13_ms: self.mode_13s.iter().map(|m| m.unix_ms).collect(),
        };
        match store.save(&stored) {
            Ok(()) => {
                self.save_failed_at = None;
                Ok(())
            }
            Err(e) => {
                self.save_failed_at = Some(now);
                let quiet = self
                    .save_logged_at
                    .is_some_and(|at| now.saturating_duration_since(at) < ONE_HOUR);
                if !quiet {
                    self.save_logged_at = Some(now);
                    tracing::warn!(
                        error = %e,
                        "the keyboard's still bookkeeping cannot be written; no picture will be \
                         uploaded until it can be written"
                    );
                }
                Err(())
            }
        }
    }

    /// Whether a save failed less than a second ago, so saving waits: at most one retry a
    /// second, and no attempt goes out on a save that has not landed.
    fn save_retry_waiting(&self, now: Instant) -> bool {
        self.save_failed_at
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1))
    }

    fn check_id(&self, id: &DeviceId) -> Result<(), AdapterError> {
        if *id == device_id() {
            Ok(())
        } else {
            Err(AdapterError::UnknownDevice(id.clone()))
        }
    }

    fn open_and_init(&mut self) -> Result<(), AdapterError> {
        let mut dev = self
            .opener
            .open()
            .map_err(AdapterError::Protocol)?
            .ok_or(AdapterError::NotConnected)?;
        // The direct report on a (re)connect is never refused: it is what takes a board that
        // came up in its own mode back to the host's, and it is bounded by the reopen backoff
        // (#312 review pass 4, B-1). A send that fails is the link, not a refusal (#570).
        dev.send_feature(&direct_mode_report())
            .map_err(|e| io_failure(format!("the direct-mode report on connect failed: {e}")))?;
        self.dev = Some(dev);
        self.last_sent = None;
        self.seen_resume = crate::resume_epoch();
        self.direct_pending = false;
        self.sent_mode = Some(MODE_DIRECT);
        // The connection's still state starts over; the flash keeps what it was given, and the
        // gap, the hour's uploads and the still window stay with it.
        self.drop_picture(self.now);
        self.picture = Picture::default();
        self.live.reset();
        self.watch.restart();
        self.watch.failures = 0;
        self.watch.bound_logged = false;
        Ok(())
    }

    /// Reads the answer to a query in flight, before anything else is sent (another report would
    /// overwrite it). A mode other than direct arms the direct-mode report (#309). A bad answer
    /// changes nothing.
    ///
    /// A frame sooner than [`MODE_REPLY_GAP`] after the query sleeps the rest of it: under
    /// 30 ms, at most once a [`MODE_POLL`].
    fn read_mode(&mut self, now: Instant) {
        let Some(asked) = self.watch.asked.take() else {
            return;
        };
        std::thread::sleep(MODE_REPLY_GAP.saturating_sub(now.saturating_duration_since(asked)));
        let Some(dev) = self.dev.as_mut() else {
            return;
        };
        let mut buf = [0u8; REPORT_LEN];
        let read = dev.get_feature(&mut buf).and_then(|n| {
            light_mode_of(&buf[..n.min(REPORT_LEN)]).ok_or_else(|| "unexpected answer".into())
        });
        match read {
            Err(e) => self.watch.failed(&e),
            Ok(mode) => {
                self.watch.failures = 0;
                if mode != MODE_DIRECT {
                    tracing::info!(mode, "the keyboard left direct mode; setting it again");
                    self.watch.resends.push_back(now);
                    self.sent_mode = None;
                    self.direct_pending = true;
                }
            }
        }
    }

    /// Sends the light mode query when one is due, after the frame's own reports.
    fn ask_mode(&mut self, now: Instant) {
        if self.sent_mode != Some(MODE_DIRECT)
            || self.live.wanted
            || self.direct_pending
            || self.picture.upload.is_some()
            || self.watch.failures >= MODE_READ_FAILURES_MAX
        {
            return;
        }
        let due = *self.watch.due.get_or_insert(now + MODE_POLL);
        if now < due {
            return;
        }
        self.watch.due = Some(now + MODE_POLL);
        self.watch.resends.retain(|at| now.saturating_duration_since(*at) < ONE_HOUR);
        if self.watch.resends.len() >= MODE_RESENDS_PER_HOUR_MAX {
            if !self.watch.bound_logged {
                self.watch.bound_logged = true;
                tracing::warn!(
                    "the keyboard keeps leaving direct mode; it was set again \
                     {MODE_RESENDS_PER_HOUR_MAX} times in the last hour and is left alone until \
                     that passes"
                );
            }
            return;
        }
        match self.send_picture_report(&light_mode_query()) {
            Ok(()) => self.watch.asked = Some(now),
            Err(e) => self.watch.failed(&e),
        }
    }

    /// Takes the resume into account: a wake may have dropped the keyboard out of direct mode
    /// (and out of light mode 13), so the next write sets the mode again.
    ///
    /// A picture the flash holds stays known: after a resume whose frame did not move, the next
    /// still shows it again with light mode 13 instead of writing it again (#312 review S2).
    /// Every wake sets the mode again: the board's mode over a sleep is unknown, so correctness
    /// beats the count, and a resume storm is bounded only by the OS's event rate
    /// (#312 review pass 5, B-A).
    fn sync_resume(&mut self, now: Instant) {
        if crate::resume_epoch() != self.seen_resume {
            self.seen_resume = crate::resume_epoch();
            self.direct_pending = true;
            self.drop_picture(now);
            // The board may have lost its mode in any sleep, so nothing about it is known now.
            self.sent_mode = None;
            self.watch.restart();
            // The picture has to be shown again before its time on the board counts.
            self.picture.shown_at = None;
        }
    }

    /// Drops a picture in flight or on show: the whole-board colour owns the board again.
    ///
    /// An upload that stopped before its last page leaves part of a new picture over the old
    /// one, so the flash no longer holds a picture we know (#312 review S3); the next still
    /// writes all seven pages. A picture whose seven pages all went out is whole even if the
    /// mode report never did, so it stays known. A running adapter only comes here when the
    /// device goes (a disconnect, a resume, a failed colour), never because a frame moved.
    fn drop_picture(&mut self, now: Instant) {
        if let Some(upload) = self.picture.upload.take() {
            self.flash = if upload.next < PER_KEY_PAGES {
                Flash::Unknown
            } else {
                Flash::Known(upload.frame)
            };
            // A cancelled picture must not be shown from the file on the next start, and a
            // whole one may be. A failed save here only costs a rewrite later.
            let _ = self.persist(now);
        }
        self.end_shown();
    }

    /// Ends a picture on show, keeping a picture in flight: a frame that moves does not stop a
    /// write the flash has already paid for (#312 review B2).
    fn end_shown(&mut self) {
        self.picture.showing = false;
    }

    /// A shown picture the frame has moved away from: widen the still window, or reset it.
    ///
    /// Soon after a picture appears the effect is changing faster than its write is worth, so
    /// the next still has to hold twice as long; a picture that stayed a minute is a settled
    /// effect, and the next still is back to [`STILL_AFTER`]. Every abandon goes through here:
    /// an upload is never dropped half written (#312 review B2), so an effect that keeps moving
    /// gives up its window once per picture instead of once per frame.
    fn back_off(&mut self, now: Instant) {
        let Some(shown_at) = self.picture.shown_at.take() else {
            self.still_after = (self.still_after * 2).min(STILL_AFTER_MAX);
            return;
        };
        let shown_for = now.saturating_duration_since(shown_at);
        if shown_for >= STILL_LONG {
            self.still_after = STILL_AFTER;
        } else if shown_for < ABANDON_FAST {
            self.still_after = (self.still_after * 2).min(STILL_AFTER_MAX);
        }
    }

    /// Whether the flash already holds this still, within [`STILL_TOLERANCE`] of the picture
    /// written last: showing it again then costs no write at all.
    fn flash_holds(&self, frame: &[Rgb8]) -> bool {
        let slots = picture_slots(frame);
        match &self.flash {
            Flash::Known(picture) => !frames_differ(picture, &slots),
            Flash::Hashed(hash) => picture_hash(&slots) == *hash,
            Flash::Unknown => false,
        }
    }

    /// Whether the picture on show is still the frame the effect holds.
    fn picture_is_current(&self, latest: &[Rgb8]) -> bool {
        match &self.flash {
            Flash::Known(picture) => !frames_differ(picture, &picture_slots(latest)),
            _ => false,
        }
    }

    /// Whether a still may be attempted now: the last attempt is a [`UPLOAD_MIN_GAP`] back, the
    /// hour and the day have room, the board is confirmed in direct mode on this connection, and
    /// no missing or lost bookkeeping is holding us off.
    ///
    /// An attempt is counted before its first page goes out, so this is also what bounds a
    /// keyboard that refuses every page (#312 review B1). The mode gate is the pass-4 rule: the
    /// pages must never be written while the board is, or may be, showing a picture
    /// (#312 review pass 4, B-1).
    fn upload_allowed(&mut self, now: Instant) -> bool {
        if self.save_retry_waiting(now)
            || self.hold_off_until.is_some_and(|until| now < until)
            || self.day_full_until.is_some_and(|until| now < until)
        {
            return false;
        }
        if self.sent_mode != Some(MODE_DIRECT) {
            // A resume or a fresh connection has not set the mode yet: the next write does, and
            // the still can upload from the frame after.
            return false;
        }
        self.attempts.retain(|a| now.saturating_duration_since(a.at) < ONE_DAY);
        // The gap runs from the newest attempt, whatever order the file came in (a hand-edited
        // file must not defeat it, #312 review pass 3 N2).
        let gap_ok = self
            .attempts
            .iter()
            .map(|a| a.at)
            .max()
            .is_none_or(|last| now.saturating_duration_since(last) >= UPLOAD_MIN_GAP);
        let last_hour = self
            .attempts
            .iter()
            .filter(|a| now.saturating_duration_since(a.at) < ONE_HOUR)
            .count();
        gap_ok
            && last_hour < UPLOADS_PER_HOUR_MAX
            && self.attempts.len() < UPLOADS_PER_DAY_MAX
    }

    /// Sends a mode report, unless the board is already known to be in that mode on this
    /// connection.
    ///
    /// A send that errors leaves the mode *unknown* and arms the direct report (#312 review pass
    /// 5, B-B): the report may have landed, so nothing may be assumed from `sent_mode` until
    /// direct mode has gone out again.
    fn send_mode(&mut self, mode: u8) -> Result<(), String> {
        if self.sent_mode == Some(mode) {
            // Certain: nothing was sent, and the board is where the last acknowledged send put
            // it (a resume and a failed report both set `None`, so this is only ever a repeat).
            return Ok(());
        }
        let report = if mode == MODE_USER_PICTURE {
            user_picture_mode_report()
        } else {
            direct_mode_report()
        };
        self.watch.restart();
        match self.send_picture_report(&report) {
            Ok(()) => {
                self.sent_mode = Some(mode);
                Ok(())
            }
            Err(e) => {
                self.sent_mode = None;
                self.direct_pending = true;
                Err(e)
            }
        }
    }

    /// Whether a still may enter light mode 13 now, and records the entry if it does.
    ///
    /// This is the only mode report a budget refuses (#312 review pass 4, B-1): at most
    /// [`MODES_13_PER_HOUR_MAX`] entries a rolling hour. Past it the board stays in direct mode
    /// and the whole-board colour streams; the report that takes it out of a picture and the one
    /// that puts it back in direct mode on a (re)connect are never refused, because refusing
    /// them is what would leave a wrong picture on the board.
    fn may_enter_picture(&mut self, now: Instant) -> bool {
        self.mode_13s.retain(|m| now.saturating_duration_since(m.at) < ONE_HOUR);
        if self.mode_13s.len() >= MODES_13_PER_HOUR_MAX {
            return false;
        }
        self.mode_13s.push_back(Attempt { at: now, unix_ms: unix_ms_now() });
        if self.persist(now).is_err() {
            // The entry is not on the disk, so it must not be spent: put the stamp back and
            // refuse, exactly as `start_upload` does for its attempt. The caller keeps the
            // colour streaming (`show_picture`, `advance_upload`), and `persist` has already
            // told the log once an hour that no picture will be uploaded until the bookkeeping
            // can be written.
            self.mode_13s.pop_back();
            return false;
        }
        true
    }

    /// Sends the direct-mode report and forgets the last colour, so the colour follows.
    ///
    /// Never refused (#312 review pass 4, B-1): it is what leaves light mode 13, so a budget may
    /// not hold it back. It is skipped only when the board is already known to be in direct mode
    /// on this connection, and a failed send leaves the mode unknown and the report armed
    /// (#312 review pass 5, B-B).
    fn resend_direct(&mut self) -> Result<(), AdapterError> {
        if self.dev.is_none() {
            return Err(AdapterError::NotConnected);
        }
        if let Err(e) = self.send_mode(MODE_DIRECT) {
            self.dev = None;
            self.last_sent = None;
            self.direct_pending = true;
            return Err(io_failure(format!("the direct-mode report failed: {e}")));
        }
        self.direct_pending = false;
        self.last_sent = None;
        Ok(())
    }

    /// The whole-board path: one colour, skipped while it is unchanged within [`KEEPALIVE`].
    fn write_at(&mut self, color: Rgb8, now: Instant) -> Result<(), AdapterError> {
        if self.dev.is_none() {
            return Err(AdapterError::NotConnected);
        }
        self.now = now;
        // A diagnostic write owns the board: a picture on show, or an upload in flight, gives
        // way. The board is in light mode 13 then, and a colour report does not switch modes, so
        // the direct-mode report goes out first or the colour would not be shown (#312 review).
        let was_showing = self.picture.showing || self.picture.upload.is_some();
        self.drop_picture(now);
        self.sync_resume(now);
        // The colour below overwrites the answer to a query in flight.
        self.watch.restart();
        if was_showing {
            self.direct_pending = true;
        }
        if self.direct_pending {
            self.resend_direct()?;
        }
        self.send_color(color, now)
    }

    fn send_color(&mut self, color: Rgb8, now: Instant) -> Result<(), AdapterError> {
        let Some(dev) = self.dev.as_mut() else {
            return Err(AdapterError::NotConnected);
        };
        if let Some((last, at)) = self.last_sent {
            if last == color && now.saturating_duration_since(at) < KEEPALIVE {
                return Ok(());
            }
        }
        match dev.send_feature(&color_report(color)) {
            Ok(()) => {
                self.last_sent = Some((color, now));
                self.last_color = color;
                Ok(())
            }
            Err(e) => {
                self.dev = None;
                self.last_sent = None;
                // The upload in flight went with the device, and the last pages may be in the
                // flash: it holds nothing we can count on now.
                self.drop_picture(now);
                self.picture = Picture::default();
                // A failed HID call is the link, not the keyboard refusing the colour (#570).
                Err(io_failure(format!("the color report failed: {e}")))
            }
        }
    }

    /// One zone frame, on the path in use: a live per-key frame (#10), or, when live is off or
    /// refused, the whole-board colour or a still picture (#312).
    ///
    /// `colors` is in zone LED order: [`key_slot`], column-major from the bottom row. The clock
    /// is the caller's, so the tests drive seconds without sleeping.
    fn write_frame_at(&mut self, colors: &[Rgb8], now: Instant) -> Result<(), AdapterError> {
        if self.dev.is_none() {
            return Err(AdapterError::NotConnected);
        }
        self.now = now;
        self.sync_resume(now);
        self.read_mode(now);
        self.write_path_at(colors, now)?;
        self.ask_mode(now);
        Ok(())
    }

    /// [`write_frame_at`](Self::write_frame_at) without the mode read-back around it.
    fn write_path_at(&mut self, colors: &[Rgb8], now: Instant) -> Result<(), AdapterError> {
        if !self.live.wanted {
            // Live off, the default: exactly the adapter #312 shipped. `colors` is the 128-lamp
            // zone, already in the picture's slot order, and nothing of #10 runs.
            return self.write_still_path_with(colors, frame_color(colors), now);
        }
        // A live frame can only be judged by the keyboard's own lights. The adapter sees a
        // refusal as an error on the feature-report write and falls back (below); a board that
        // accepts `0x0F` and shows nothing returns no error over HID, so this branch keeps
        // sending and the keys stay dark. That case is UNKNOWN until the visual pass, and nothing
        // here detects it.
        if self.live_active() && self.write_live_at(colors, now)? {
            return Ok(());
        }
        // The old paths: the whole-board colour is the zone's mean, the stored still the zone's
        // cells in the picture's own slot order.
        self.write_still_path_with(&zone_to_picture(colors), frame_color(colors), now)
    }

    /// One live per-key frame (#10): paced to [`LIVE_FRAME_INTERVAL`], skipped when identical to
    /// the last one sent, and resent at least every [`LIVE_KEEPALIVE`]. `Ok(true)` when the frame
    /// is dealt with (sent or skipped), `Ok(false)` when a report was refused: the old paths take
    /// this frame and every one until the keyboard connects again.
    ///
    /// No flash is written, and nothing here sleeps: the seven pages are seven back to back
    /// feature reports (about 21 ms on the real board).
    fn write_live_at(&mut self, colors: &[Rgb8], now: Instant) -> Result<bool, AdapterError> {
        self.sync_resume(now);
        if self.direct_pending {
            // A resume (or a failed mode report) took the mode away: direct mode first, then
            // the frame, which the board has not seen in this mode yet.
            self.resend_direct()?;
            self.live.last = None;
        }
        let payload = Box::new(live_payload(colors));
        if let Some((last, at)) = &self.live.last {
            let since = now.saturating_duration_since(*at);
            if since < LIVE_FRAME_INTERVAL || (**last == *payload && since < LIVE_KEEPALIVE) {
                return Ok(true);
            }
        }
        for page in 0..LIVE_PAGES {
            if let Err(e) = self.send_picture_report(&sync_color_report(page, &payload)) {
                self.live_refused(&e);
                return Ok(false);
            }
        }
        self.live.last = Some((payload, now));
        self.last_color = frame_color(colors);
        Ok(true)
    }

    /// A live report the keyboard refused: the old paths take over until it connects again, and
    /// the refusal is logged once.
    fn live_refused(&mut self, why: &str) {
        self.live.failed = true;
        self.live.last = None;
        // The whole-board colour has not been sent on this footing yet.
        self.last_sent = None;
        if !self.live.warned {
            self.live.warned = true;
            tracing::warn!(
                error = %why,
                "the ROYUAN keyboard refused a live per-key frame; the whole-board color and \
                 stills take over until it connects again"
            );
        }
    }

    /// The whole-board colour, or a still picture over the keys (#312): the frame in the
    /// picture's slot order and its mean colour.
    ///
    /// The upload is a small state machine advanced by the frames the engine already streams:
    /// one page per [`PAGE_GAP`], then the mode report [`PICTURE_SETTLE`] after the last page.
    /// Nothing here sleeps, so the frame path never waits for the seconds an upload takes.
    ///
    /// Once an upload starts it finishes, whatever the frame does: the flash write is spent, so
    /// dropping the remaining pages would only leave a torn picture and buy nothing (#312 review
    /// B2). A frame that moves ends a picture *on show*, and each of those abandons widens the
    /// still window.
    fn write_still_path_with(
        &mut self,
        colors: &[Rgb8],
        mean: Rgb8,
        now: Instant,
    ) -> Result<(), AdapterError> {
        if self.dev.is_none() {
            return Err(AdapterError::NotConnected);
        }
        // Every stamp the adapter makes from here on is the caller's, so a test that drives
        // simulated time drives all of it (#312 review pass 4, S-3).
        self.now = now;
        self.sync_resume(now);

        // Where this frame stands against the one the still window began with.
        let moved = match self.picture.baseline.as_deref() {
            Some(baseline) => frames_differ(baseline, colors),
            None => true,
        };
        if moved {
            // A moving frame: the picture on show gives way. An upload in flight does not: its
            // pages still go out below.
            let was_showing = self.picture.showing;
            self.end_shown();
            self.picture.baseline = Some(colors.to_vec());
            self.picture.since = Some(now);
            self.picture.latest = Some(colors.to_vec());
            if was_showing {
                // Back to the whole-board colour now, not at the next keepalive.
                self.direct_pending = true;
                self.back_off(now);
            }
        } else {
            self.picture.latest = Some(colors.to_vec());
        }

        // The pages keep their own pace whether the frame moves or not, so a started upload
        // always reaches light mode 13.
        self.advance_upload(now);

        if self.picture.showing {
            if self.picture_is_current(colors) {
                // The board shows this still: nothing else goes out while it holds.
                return Ok(());
            }
            // The frame moved on while the picture was being written: the colour takes over,
            // and this abandon widens the window like any other.
            self.end_shown();
            self.direct_pending = true;
            self.back_off(now);
        }

        // A still long enough takes the board. The picture the flash already holds (even one a
        // previous run wrote) is shown again with light mode 13, which writes nothing; a new one
        // is attempted when the gap, the hour and the day allow it.
        if self.picture.upload.is_none() {
            let still_for = self
                .picture
                .since
                .map_or(Duration::ZERO, |since| now.saturating_duration_since(since));
            if still_for >= self.still_after {
                if let Some(frame) = self.picture.latest.clone() {
                    if self.flash_holds(&frame) {
                        self.show_picture(now);
                    } else if self.upload_allowed(now) {
                        self.start_upload(&frame, now);
                    }
                }
            }
        }

        // Until light mode 13 goes out the whole-board colour keeps streaming (#312 review S4):
        // what the board shows during the ~3 s of pages is UNKNOWN (docs/adapters.md, "Frame
        // rate"), so the colour it was already given is the one state we can count on.
        if self.picture.showing {
            return Ok(());
        }
        if self.direct_pending {
            self.resend_direct()?;
        }
        // The moving colour is the frame's per-channel mean: the same area average a one-LED
        // zone read from the whole rect before #312, so a moving effect looks as it always did.
        self.send_color(mean, now)
    }

    /// Shows the picture the flash already holds: light mode 13 again, no write and no wear.
    ///
    /// Entering the picture mode is the one report the budget may refuse (#312 review pass 4,
    /// B-1): past [`MODES_13_PER_HOUR_MAX`] entries the board stays in direct mode and the
    /// whole-board colour streams, and the picture waits in the flash for an hour with room.
    fn show_picture(&mut self, now: Instant) {
        if self.sent_mode != Some(MODE_USER_PICTURE) {
            if !self.may_enter_picture(now) {
                // No report this hour: the board keeps the mode it has and the colour streams.
                self.end_shown();
                self.direct_pending = true;
                self.back_off(now);
                return;
            }
            if self.send_mode(MODE_USER_PICTURE).is_err() {
                self.upload_failed();
                return;
            }
        }
        // The still is the picture the flash holds (that is why it is shown, not written), so
        // the frame is known again, not just its hash.
        if let Some(frame) = self.picture.latest.clone() {
            self.picture_shown(frame, now);
        }
    }

    /// Records that the picture is on show in light mode 13 from `now`.
    fn picture_shown(&mut self, frame: Vec<Rgb8>, now: Instant) {
        self.flash = Flash::Known(frame);
        // A whole picture is now in the flash, so the next run need not write it again.
        let _ = self.persist(now);
        self.picture.showing = true;
        self.picture.shown_at = Some(now);
        self.picture.warned = false;
        // Light mode 13 is the board's mode now: a direct-mode report after it would drop it.
        self.direct_pending = false;
    }

    /// Starts an upload of `frame`: counts the attempt, saves it, then sends its first page.
    ///
    /// The attempt is made durable *before* any page goes out (#312 review pass 3, B1): a save
    /// that fails means the counters cannot be trusted, so no page is sent at all and the flash
    /// gets nothing until a save lands. The flash is marked unknown in memory and in the file first, so
    /// a crash half way through the pages can never show the old picture (#312 review pass 3,
    /// S2). A failed page, page 0 included, leaves the flash unknown ([`Self::upload_failed`]).
    fn start_upload(&mut self, frame: &[Rgb8], now: Instant) {
        let frame = picture_slots(frame);
        let reports = Box::new(per_key_reports(&frame));
        self.flash = Flash::Unknown;
        self.attempts.push_back(Attempt { at: now, unix_ms: unix_ms_now() });
        if self.persist(now).is_err() {
            // Nothing was written to the flash, and the next attempt retries the save.
            self.attempts.pop_back();
            self.picture.upload = None;
            self.end_shown();
            self.direct_pending = true;
            return;
        }
        self.picture.upload = Some(Upload { frame, reports, next: 0, at: now });
        self.advance_upload(now);
    }

    /// Sends what the upload owes at `now`: at most one report per call, at the adapter's pace.
    fn advance_upload(&mut self, now: Instant) {
        loop {
            let Some(upload) = self.picture.upload.take() else {
                return;
            };
            if now < upload.at {
                self.picture.upload = Some(upload);
                return;
            }
            if upload.next < PER_KEY_PAGES {
                let report = upload.reports[upload.next];
                if self.send_picture_report(&report).is_err() {
                    self.picture.upload = Some(upload);
                    self.upload_failed();
                    return;
                }
                let next = upload.next + 1;
                // The settle runs from the last page; the pages are a page gap apart.
                let at = if next == PER_KEY_PAGES { now + PICTURE_SETTLE } else { now + PAGE_GAP };
                let whole = next == PER_KEY_PAGES;
                if whole {
                    // Page 6 landed, so the flash holds this picture whole: record its hash now,
                    // before the mode report, so the next run knows what is there (#312 review
                    // pass 3, S2).
                    self.flash = Flash::Known(upload.frame.clone());
                    let _ = self.persist(now);
                }
                self.picture.upload =
                    Some(Upload { frame: upload.frame, reports: upload.reports, next, at });
                continue;
            }
            // The pages are in; light mode 13 is the one report left, if the hour has room.
            if self.sent_mode != Some(MODE_USER_PICTURE) {
                if !self.may_enter_picture(now) {
                    self.picture.upload = None;
                    self.end_shown();
                    self.direct_pending = true;
                    self.back_off(now);
                    return;
                }
                if self.send_mode(MODE_USER_PICTURE).is_err() {
                    // All seven pages are in, so the picture is whole; it is just not shown.
                    self.picture.upload = Some(upload);
                    self.upload_failed();
                    return;
                }
            }
            self.picture.upload = None;
            self.picture_shown(upload.frame, now);
            return;
        }
    }

    /// A page or the mode report the keyboard refused: the whole-board colour takes over again,
    /// and the refusal is logged once.
    fn upload_failed(&mut self) {
        self.drop_picture(self.now);
        // The board may or may not have taken the last report: send direct mode, then the colour.
        self.direct_pending = true;
        self.last_sent = None;
        if !self.picture.warned {
            self.picture.warned = true;
            tracing::warn!(
                "the ROYUAN keyboard refused a per-key picture; the whole-board color takes over"
            );
        }
    }

    fn send_picture_report(&mut self, report: &[u8]) -> Result<(), String> {
        match self.dev.as_mut() {
            Some(dev) => dev.send_feature(report),
            None => Err("not connected".into()),
        }
    }

    /// The zone as the path in use shows it: the 21 by 6 grid of 126 lamps for live (#10), the
    /// 22 by 6 matrix of 128 lamps otherwise (the shape before #10, and the default).
    fn zone_info(&self) -> ZoneInfo {
        let (cols, lamps, map) = if self.live.wanted {
            (KEY_COLS, LIVE_SLOTS, key_map())
        } else {
            (LEGACY_KEY_COLS, PER_KEY_SLOTS, legacy_key_map())
        };
        ZoneInfo {
            index: 0,
            name: "Keyboard".into(),
            kind: ZoneKind::Matrix { width: cols as u32, height: KEY_ROWS as u32, map },
            led_count: lamps as u32,
            min_leds: lamps as u32,
            max_leds: lamps as u32,
            resizable: false,
        }
    }

    fn device_info(&self) -> DeviceInfo {
        DeviceInfo {
            id: device_id(),
            name: "ROYUAN MonsGeek Keyboard".into(),
            vendor: "ROYUAN".into(),
            kind: DeviceKind::Keyboard,
            adapter: "royuan".into(),
            adapter_index: 0,
            serial: String::new(),
            location: format!("hid:{VENDOR_ID:04x}:{PRODUCT_ID:04x}:if{INTERFACE}"),
            zones: vec![self.zone_info()],
            connected: true,
        }
    }
}

#[async_trait]
impl DeviceAdapter for RoyuanAdapter {
    fn name(&self) -> &'static str {
        "royuan"
    }

    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities {
            resizable_zones: false,
            identify: true,
            hardware_brightness: false,
            needs_elevation: false,
        }
    }

    async fn connect(&mut self) -> Result<(), AdapterError> {
        if self.dev.is_some() {
            return Ok(());
        }
        self.open_and_init()
    }

    async fn disconnect(&mut self) -> Result<(), AdapterError> {
        self.dev = None;
        self.last_sent = None;
        // The flash keeps what it was given, and the upload gap, the hour's count and the still
        // window stay with it, so a flapping device cannot buy uploads (#312 review S1).
        self.drop_picture(self.now);
        self.picture = Picture::default();
        self.sent_mode = None;
        self.live.reset();
        self.watch.restart();
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.dev.is_some()
    }

    async fn discover(&mut self) -> Result<Vec<DeviceInfo>, AdapterError> {
        if self.dev.is_some() || self.opener.present() {
            Ok(vec![self.device_info()])
        } else {
            Ok(Vec::new())
        }
    }

    async fn write_frame(&mut self, device: &DeviceId, colors: &[Rgb8]) -> Result<(), AdapterError> {
        self.check_id(device)?;
        self.write_frame_at(colors, Instant::now())
    }

    async fn set_zone_size(&mut self, device: &DeviceId, _zone: u32, _leds: u32) -> Result<(), AdapterError> {
        self.check_id(device)?;
        Err(AdapterError::Unsupported("the ROYUAN keyboard has a fixed key matrix"))
    }

    async fn identify(&mut self, device: &DeviceId, zone: u32, _led: u32) -> Result<(), AdapterError> {
        self.check_id(device)?;
        if zone != 0 {
            return Err(AdapterError::Zone { device: device.clone(), zone, reason: "no such zone".into() });
        }
        self.write_at(Rgb8::WHITE, Instant::now())
    }

    /// The colour last sent (the frame's mean), never what the board shows: the keys' colours
    /// cannot be read back, and a board that ignores a frame without an error looks the same from here.
    async fn read_back(&mut self, device: &DeviceId) -> Result<Vec<Rgb8>, AdapterError> {
        self.check_id(device)?;
        Ok(vec![self.last_color])
    }
}

impl crate::resume::ResumeBehavior for RoyuanAdapter {
    fn on_resume(&self) -> crate::resume::OnResume {
        // The keyboard may drop out of direct mode over a sleep (seen for the RAM in #5; not
        // yet seen for the keyboard), so the direct-mode report goes out again before the next
        // colour.
        crate::resume::OnResume::SetsModeAgain
    }
}

#[cfg(test)]
mod tests {
    // The serial guard is held across awaits on purpose: it keeps tests that count reports apart.
    #![allow(clippy::await_holding_lock)]
    use super::*;
    use std::sync::{Arc, Mutex};

    /// The keyboard's colour memory as the fake models it (#311): the stored picture the
    /// per-key reports fill in, page by page, and the light mode the last mode report set.
    struct Picture {
        bytes: [u8; PER_KEY_BYTES],
        seen: [bool; PER_KEY_PAGES],
        /// Pictures that arrived whole (all seven pages).
        complete: u32,
        /// The light mode the last valid `SET_LEDPARAM` named.
        mode: Option<u8>,
    }

    impl Default for Picture {
        fn default() -> Self {
            Self { bytes: [0; PER_KEY_BYTES], seen: [false; PER_KEY_PAGES], complete: 0, mode: None }
        }
    }

    impl Picture {
        /// The colour of each slot, in slot order.
        fn keys(&self) -> Vec<Rgb8> {
            self.bytes.chunks(3).map(|c| Rgb8::new(c[0], c[1], c[2])).collect()
        }

        /// Takes one report the way the documented firmware would: the checksum, the header
        /// and the page are checked, and a bad report changes nothing.
        fn accept(&mut self, data: &[u8]) -> Result<(), String> {
            if data.len() != REPORT_LEN || data[0] != 0 {
                return Err(format!("report is {} bytes, wanted {REPORT_LEN} with id 0", data.len()));
            }
            match data[1] {
                SET_USERPIC => {
                    let sum: u32 = data[1..8].iter().map(|b| u32::from(*b)).sum();
                    if data[8] != complement(sum) {
                        return Err("bad checksum".into());
                    }
                    let (len, page) = (usize::from(data[3]) | usize::from(data[4]) << 8, usize::from(data[5]));
                    if data[2] != 0 || len != PER_KEY_BYTES || page >= PER_KEY_PAGES || data[6] != 0 || data[7] != 0 {
                        return Err(format!("bad picture header (length {len}, page {page})"));
                    }
                    let start = page * PER_KEY_PAGE_DATA;
                    let n = PER_KEY_PAGE_DATA.min(PER_KEY_BYTES - start);
                    if data[9 + n..].iter().any(|b| *b != 0) {
                        return Err("bytes past the page's data are not zero".into());
                    }
                    self.bytes[start..start + n].copy_from_slice(&data[9..9 + n]);
                    self.seen[page] = true;
                    if self.seen.iter().all(|s| *s) {
                        self.complete += 1;
                        self.seen = [false; PER_KEY_PAGES];
                    }
                    Ok(())
                }
                SET_LEDPARAM => {
                    let sum: u32 = data[1..9].iter().map(|b| u32::from(*b)).sum();
                    if data[9] != complement(sum) {
                        return Err("bad checksum".into());
                    }
                    self.mode = Some(data[2]);
                    Ok(())
                }
                _ => Ok(()),
            }
        }
    }

    /// The keyboard's live frame as the fake models it (#10): the pages of the frame in
    /// progress, and the last frame whose seventh page landed.
    struct Screen {
        bytes: [u8; LIVE_PAYLOAD_BYTES],
        seen: [bool; LIVE_PAGES],
        /// Frames that arrived whole (all seven pages, the last flagged).
        complete: u32,
    }

    impl Default for Screen {
        fn default() -> Self {
            Self { bytes: [0; LIVE_PAYLOAD_BYTES], seen: [false; LIVE_PAGES], complete: 0 }
        }
    }

    impl Screen {
        /// The colour of each of the 126 slots of the last whole frame, in slot order.
        fn keys(&self) -> Vec<Rgb8> {
            self.bytes[..LIVE_SLOTS * 3].chunks(3).map(|c| Rgb8::new(c[0], c[1], c[2])).collect()
        }

        /// Takes one `0x0F` report the way the vendor's painter frames it: the checksum, the
        /// header, the length byte 56 and the last flag are checked, and a bad report changes
        /// nothing.
        fn accept(&mut self, data: &[u8]) -> Result<(), String> {
            let sum: u32 = data[1..8].iter().map(|b| u32::from(*b)).sum();
            if data[8] != complement(sum) {
                return Err("bad checksum".into());
            }
            let page = usize::from(data[3]);
            let last = page == LIVE_PAGES - 1;
            if data[2] != 0x01 || page >= LIVE_PAGES || data[4] != 56 || (data[5] == 1) != last
                || data[6] != 0 || data[7] != 0
            {
                return Err(format!("bad live header (page {page}, length {}, last {})", data[4], data[5]));
            }
            self.bytes[page * LIVE_PAGE_DATA..(page + 1) * LIVE_PAGE_DATA]
                .copy_from_slice(&data[9..9 + LIVE_PAGE_DATA]);
            self.seen[page] = true;
            if last && self.seen.iter().all(|s| *s) {
                self.complete += 1;
                self.seen = [false; LIVE_PAGES];
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct Shared {
        sent: Vec<Vec<u8>>,
        opens: u32,
        present: bool,
        fail_next_send: bool,
        /// The keyboard refuses every `SET_USERPIC` page (#312 review B1): a board whose flash
        /// write always fails. Direct mode and the whole-board colour still go through.
        refuse_pages: bool,
        /// Page-0 reports the fake refused: one per upload attempt on such a board.
        refused: usize,
        /// Picture-mode reports the fake applies and then refuses, as a write that timed out
        /// after it landed does (#312 review pass 5, B-B).
        refuse_picture_modes: usize,
        picture: Picture,
        /// The keyboard refuses every `0x0F` report (#10): a board that does not know the opcode.
        refuse_sync: bool,
        /// `0x0F` reports the fake refused.
        refused_sync: usize,
        screen: Screen,
        /// The answer to the light mode query, `None` for a board that answers with its mode.
        mode_reply: Option<Result<Vec<u8>, String>>,
        /// Light mode queries, kept apart from `sent`: they change nothing on the board.
        asked: usize,
        /// The query was the last report sent, so a read answers it.
        answering: bool,
    }

    struct FakeOpener(Arc<Mutex<Shared>>);
    struct FakeTransport(Arc<Mutex<Shared>>);

    impl Transport for FakeTransport {
        fn send_feature(&mut self, data: &[u8]) -> Result<(), String> {
            let mut s = self.0.lock().unwrap();
            if s.fail_next_send {
                s.fail_next_send = false;
                return Err("unplugged".into());
            }
            s.answering = data == light_mode_query();
            if s.answering {
                s.asked += 1;
                return Ok(());
            }
            if s.refuse_sync && data.get(1) == Some(&SYNC_COLOR) {
                s.refused_sync += 1;
                return Err("the opcode was refused".into());
            }
            if s.refuse_pages && data.get(1) == Some(&SET_USERPIC) {
                if data.get(5) == Some(&0) {
                    s.refused += 1;
                }
                return Err("the page was refused".into());
            }
            if s.refuse_picture_modes > 0
                && data.get(1) == Some(&SET_LEDPARAM)
                && data.get(2) == Some(&MODE_USER_PICTURE)
            {
                s.refuse_picture_modes -= 1;
                s.picture.accept(data)?;
                return Err("the report was not acknowledged".into());
            }
            if data.get(1) == Some(&SYNC_COLOR) && data.len() == REPORT_LEN && data[0] == 0 {
                s.screen.accept(data)?;
            } else {
                s.picture.accept(data)?;
            }
            s.sent.push(data.to_vec());
            Ok(())
        }

        fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize, String> {
            let s = self.0.lock().unwrap();
            assert!(s.answering, "a read with another report sent after the query");
            let reply = match &s.mode_reply {
                Some(reply) => reply.clone()?,
                // `87 15 04 04 07`, as read on the device (2026-11-13), after the report id.
                None => {
                    let mut r = vec![0; REPORT_LEN];
                    r[1..6].copy_from_slice(&[0x87, s.picture.mode.unwrap_or(0), 4, 4, 7]);
                    r
                }
            };
            buf[..reply.len()].copy_from_slice(&reply);
            Ok(reply.len())
        }
    }

    impl Opener for FakeOpener {
        fn present(&self) -> bool {
            self.0.lock().unwrap().present
        }
        fn open(&self) -> Result<Option<Box<dyn Transport>>, String> {
            let mut s = self.0.lock().unwrap();
            if !s.present {
                return Ok(None);
            }
            s.opens += 1;
            Ok(Some(Box::new(FakeTransport(self.0.clone()))))
        }
    }

    /// `note_resume` bumps a process-wide counter, so the tests that count reports run one at a time.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        crate::resume_serial()
    }

    /// The keyboard as the product builds it: live per-key OFF, the default. The whole-board
    /// colour and stills the #312 tests drive, through the real `write_frame_at`.
    /// [`rig_live`] is the one with the variable set.
    fn rig(present: bool) -> (RoyuanAdapter, Arc<Mutex<Shared>>) {
        let shared = Arc::new(Mutex::new(Shared { present, ..Default::default() }));
        (RoyuanAdapter::with_opener_live(Box::new(FakeOpener(shared.clone())), false), shared)
    }

    /// The keyboard with `CANVAS_RGB_ROYUAN_LIVE=1`: live per-key on.
    fn rig_live(present: bool) -> (RoyuanAdapter, Arc<Mutex<Shared>>) {
        let shared = Arc::new(Mutex::new(Shared { present, ..Default::default() }));
        (RoyuanAdapter::with_opener_live(Box::new(FakeOpener(shared.clone())), true), shared)
    }

    /// The keyboard as `rig` builds it, with a store beside it (#312 review S1).
    fn rig_stored(present: bool, store: FakeStore) -> (RoyuanAdapter, Arc<Mutex<Shared>>) {
        let shared = Arc::new(Mutex::new(Shared { present, ..Default::default() }));
        let mut adapter =
            RoyuanAdapter::with_store(Box::new(FakeOpener(shared.clone())), Box::new(store));
        adapter.set_live(false);
        (adapter, shared)
    }

    /// The still store the tests hold in memory: `None` stands for a file that is missing, and
    /// `broken` for a file that is there but cannot be parsed (#312 review pass 4, S-2).
    #[derive(Clone, Default)]
    struct FakeStore {
        stored: Arc<Mutex<Option<StoredStills>>>,
        save_fails: Arc<Mutex<bool>>,
        /// True when the file is there but will not parse.
        broken: Arc<Mutex<bool>>,
        /// How many saves were attempted, so a test can see that none happened.
        saves: Arc<Mutex<usize>>,
    }

    impl FakeStore {
        /// A store with a file holding `stored`.
        fn with(stored: StoredStills) -> Self {
            Self { stored: Arc::new(Mutex::new(Some(stored))), ..Default::default() }
        }

        /// A store whose file is missing.
        fn missing() -> Self {
            Self::default()
        }

        /// A store whose file is there but will not parse.
        fn broken() -> Self {
            Self { broken: Arc::new(Mutex::new(true)), ..Default::default() }
        }

        /// A store whose file exists but cannot be written.
        fn read_only(stored: StoredStills) -> Self {
            Self { save_fails: Arc::new(Mutex::new(true)), ..Self::with(stored) }
        }

        /// What the adapter last wrote, or the default when it wrote nothing.
        fn saved(&self) -> StoredStills {
            self.stored.lock().unwrap().clone().unwrap_or_default()
        }

        /// How many writes were attempted.
        fn saves(&self) -> usize {
            *self.saves.lock().unwrap()
        }
    }

    impl StillStore for FakeStore {
        fn load(&self) -> Result<Option<StoredStills>, String> {
            if *self.broken.lock().unwrap() {
                return Err("will not parse".to_string());
            }
            Ok(self.stored.lock().unwrap().clone())
        }

        fn save(&self, stored: &StoredStills) -> Result<(), String> {
            *self.saves.lock().unwrap() += 1;
            if *self.save_fails.lock().unwrap() {
                return Err("the disk is full".to_string());
            }
            *self.stored.lock().unwrap() = Some(stored.clone());
            Ok(())
        }
    }

    fn direct_count(s: &Shared) -> usize {
        s.sent.iter().filter(|r| r.as_slice() == direct_mode_report()).count()
    }

    fn userpic_count(s: &Shared) -> usize {
        s.sent.iter().filter(|r| r[1] == SET_USERPIC).count()
    }

    fn mode_count(s: &Shared) -> usize {
        s.sent
            .iter()
            .filter(|r| r[1] == SET_LEDPARAM && r[2] == MODE_USER_PICTURE)
            .count()
    }

    fn color_count(s: &Shared) -> usize {
        s.sent.iter().filter(|r| r[1] == 0x0E).count()
    }

    /// The clock the still tests drive: `t0` plus `ms`.
    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// Writes `frame` every 100 ms in `from..to` (the upper bound is exclusive), as the engine
    /// streams it. No real time passes: the clock is the caller's.
    fn hold(a: &mut RoyuanAdapter, frame: &[Rgb8], from: u64, to: u64, t0: Instant) {
        for ms in (from..to).step_by(100) {
            a.write_frame_at(frame, at(t0, ms)).unwrap();
        }
    }

    /// `distinct_frame()` moved in every channel by `by`: a new frame from the still it came
    /// from. (The channels wrap, so this is for frames that must differ, not for pinning the
    /// tolerance; [`grey_frame`] does that.)
    fn shifted_frame(by: u8) -> Vec<Rgb8> {
        distinct_frame()
            .into_iter()
            .map(|c| Rgb8::new(c.r.wrapping_add(by), c.g.wrapping_sub(by), c.b.wrapping_add(by)))
            .collect()
    }

    /// A flat mid grey frame: `grey_frame(101)` is exactly one step from `grey_frame(100)` in
    /// every channel, with no wrap-around, so it pins [`STILL_TOLERANCE`] on its own.
    fn grey_frame(level: u8) -> Vec<Rgb8> {
        vec![Rgb8::new(level, level, level); PER_KEY_SLOTS]
    }

    /// #309: the keyboard leaves direct mode while its handle stays open (an Fn lighting key,
    /// say). Colour reports keep succeeding and the keys stay dark until the mode is set again.
    #[tokio::test]
    async fn a_keyboard_that_leaves_direct_mode_is_put_back_309() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        a.connect().await.unwrap();
        let t0 = Instant::now();
        let red = [Rgb8::new(255, 0, 0)];
        hold(&mut a, &red, 0, 1_000, t0);
        s.lock().unwrap().picture.mode = Some(1);
        hold(&mut a, &[Rgb8::new(0, 255, 0)], 1_000, 1_500, t0);
        hold(&mut a, &red, 1_500, 1_900, t0);
        for ms in (1_900..12_000).step_by(100) {
            // A moving frame, so no stored picture takes the board.
            let c = Rgb8::new((ms / 100) as u8, 0, 0);
            a.write_frame_at(&[c], at(t0, ms)).unwrap();
        }
        let g = s.lock().unwrap();
        assert_eq!(g.picture.mode, Some(MODE_DIRECT), "the keys are still dark");
        assert_eq!(direct_count(&g), 2, "put back with one report");
    }

    /// Streams a moving frame every 100 ms in `from..to`, so no still takes the board.
    fn stream(a: &mut RoyuanAdapter, from: u64, to: u64, t0: Instant) {
        for ms in (from..to).step_by(100) {
            a.write_frame_at(&[Rgb8::new((ms / 100) as u8, 0, 0)], at(t0, ms)).unwrap();
        }
    }

    #[test]
    fn the_light_mode_query_bytes() {
        assert_eq!(light_mode_query()[..10], [0, 0x87, 0, 0, 0, 0, 0, 0, 0x78, 0]);
    }

    #[tokio::test]
    async fn a_mode_that_holds_is_asked_about_and_never_resent_309() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        a.connect().await.unwrap();
        stream(&mut a, 0, 60_100, Instant::now());
        let g = s.lock().unwrap();
        assert_eq!(direct_count(&g), 1);
        assert_eq!(g.asked, 12, "one query every MODE_POLL");
        assert_eq!(color_count(&g), 601, "the query cost no frame");
    }

    #[tokio::test]
    async fn a_board_that_keeps_leaving_is_resent_a_few_times_an_hour_309() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        a.connect().await.unwrap();
        let t0 = Instant::now();
        let leave = |a: &mut RoyuanAdapter, from: u64, to: u64| {
            for ms in (from..to).step_by(1_000) {
                s.lock().unwrap().picture.mode = Some(1);
                stream(a, ms, ms + 1_000, t0);
            }
        };
        leave(&mut a, 0, 3_000_000);
        assert_eq!(direct_count(&s.lock().unwrap()), 1 + MODE_RESENDS_PER_HOUR_MAX);
        let asked = s.lock().unwrap().asked;
        assert_eq!(asked, MODE_RESENDS_PER_HOUR_MAX, "past the bound nothing is asked");
        // A reconnect does not buy more.
        a.disconnect().await.unwrap();
        a.connect().await.unwrap();
        leave(&mut a, 3_000_000, 3_060_000);
        assert_eq!(direct_count(&s.lock().unwrap()), 2 + MODE_RESENDS_PER_HOUR_MAX);
        // The first resends leave the rolling hour.
        leave(&mut a, 3_700_000, 3_760_000);
        assert!(direct_count(&s.lock().unwrap()) > 2 + MODE_RESENDS_PER_HOUR_MAX);
    }

    #[tokio::test]
    async fn an_unusable_answer_changes_nothing_and_ends_the_asking_309() {
        let _serial = serial();
        let echo = light_mode_query().to_vec();
        let mut other = vec![0; REPORT_LEN];
        other[1] = 0x8F;
        for reply in [Err("timed out".into()), Ok(vec![0, 0x87]), Ok(echo), Ok(other)] {
            let (mut a, s) = rig(true);
            a.connect().await.unwrap();
            s.lock().unwrap().mode_reply = Some(reply.clone());
            let t0 = Instant::now();
            stream(&mut a, 0, 60_000, t0);
            assert!(a.is_connected(), "{reply:?}");
            {
                let g = s.lock().unwrap();
                assert_eq!(g.asked, MODE_READ_FAILURES_MAX as usize, "{reply:?}");
                assert_eq!(direct_count(&g), 1, "{reply:?}");
                assert_eq!(color_count(&g), 600, "{reply:?}: every frame still went out");
            }
            // A new connection asks again.
            a.disconnect().await.unwrap();
            a.connect().await.unwrap();
            s.lock().unwrap().mode_reply = None;
            stream(&mut a, 60_000, 66_000, t0);
            assert_eq!(s.lock().unwrap().asked, MODE_READ_FAILURES_MAX as usize + 1);
        }
    }

    /// The black of a pause, a lock or a quit is written once: a query in flight must not eat it.
    #[tokio::test]
    async fn a_frame_right_after_the_query_still_reaches_the_board_309() {
        let _serial = serial();
        for left in [false, true] {
            let (mut a, s) = rig(true);
            a.connect().await.unwrap();
            let t0 = Instant::now();
            stream(&mut a, 0, 5_100, t0);
            assert_eq!(s.lock().unwrap().asked, 1);
            if left {
                s.lock().unwrap().picture.mode = Some(1);
            }
            a.write_frame_at(&[Rgb8::BLACK], at(t0, 5_010)).unwrap();
            a.disconnect().await.unwrap();
            let g = s.lock().unwrap();
            assert_eq!(g.sent.last().unwrap(), &color_report(Rgb8::BLACK).to_vec());
            assert_eq!(g.picture.mode, Some(MODE_DIRECT));
        }
    }

    #[tokio::test]
    async fn nothing_is_asked_while_a_picture_uploads_309() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        a.connect().await.unwrap();
        let t0 = Instant::now();
        // The still window is 2 s, so the upload starts at 4.8 s and is still settling at 5 s.
        stream(&mut a, 0, 2_800, t0);
        hold(&mut a, &distinct_frame(), 2_800, 7_400, t0);
        {
            let g = s.lock().unwrap();
            assert_eq!(userpic_count(&g), PER_KEY_PAGES);
            assert_eq!(mode_count(&g), 0, "still settling");
            assert_eq!(g.asked, 0);
        }
        assert_eq!(s.lock().unwrap().picture.mode, Some(MODE_DIRECT));
    }

    #[tokio::test]
    async fn nothing_is_asked_in_light_mode_13_309() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        a.connect().await.unwrap();
        let t0 = Instant::now();
        hold(&mut a, &distinct_frame(), 0, 8_000, t0);
        assert_eq!(s.lock().unwrap().picture.mode, Some(MODE_USER_PICTURE));
        let asked = s.lock().unwrap().asked;
        hold(&mut a, &distinct_frame(), 8_000, 60_000, t0);
        assert_eq!(s.lock().unwrap().asked, asked);
    }

    #[tokio::test]
    async fn the_watch_starts_over_after_a_resume_and_a_reconnect_309() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        a.connect().await.unwrap();
        let t0 = Instant::now();
        stream(&mut a, 0, 5_100, t0);
        // The query is in flight when the machine sleeps: it is not read.
        s.lock().unwrap().picture.mode = Some(1);
        crate::note_resume();
        stream(&mut a, 5_100, 10_100, t0);
        assert_eq!(direct_count(&s.lock().unwrap()), 2);
        assert_eq!(s.lock().unwrap().asked, 1);
        stream(&mut a, 10_100, 10_300, t0);
        assert_eq!(s.lock().unwrap().asked, 2);
        a.disconnect().await.unwrap();
        a.connect().await.unwrap();
        stream(&mut a, 10_300, 15_300, t0);
        assert_eq!(s.lock().unwrap().asked, 2, "a whole interval after the connect");
        s.lock().unwrap().picture.mode = Some(1);
        stream(&mut a, 15_300, 16_000, t0);
        assert_eq!(s.lock().unwrap().picture.mode, Some(MODE_DIRECT));
    }

    #[tokio::test]
    async fn nothing_is_asked_while_live_frames_stream_309() {
        let _serial = serial();
        let (mut a, s) = rig_live(true);
        a.connect().await.unwrap();
        stream(&mut a, 0, 60_000, Instant::now());
        assert_eq!(s.lock().unwrap().asked, 0);
    }

    #[test]
    fn direct_mode_bytes() {
        let r = direct_mode_report();
        assert_eq!(r.len(), 65);
        assert_eq!(&r[..10], &[0x00, 0x07, 0x15, 0x04, 0x04, 0x07, 0x00, 0x00, 0x00, 0xD4]);
        assert!(r[10..].iter().all(|b| *b == 0));
    }

    #[test]
    fn color_bytes_and_checksums() {
        let black = color_report(Rgb8::new(0, 0, 0));
        assert_eq!(&black[..9], &[0x00, 0x0E, 0, 0, 0, 0, 0, 0, 0xF1]);
        assert!(black[9..].iter().all(|b| *b == 0));
        let red = color_report(Rgb8::new(0xFF, 0, 0));
        assert_eq!(&red[..9], &[0x00, 0x0E, 0xFF, 0, 0, 0, 0, 0, 0xF2]);
        let c = color_report(Rgb8::new(1, 2, 3));
        assert_eq!(c[2..5], [1, 2, 3]);
        assert_eq!(c[8], 255u8.wrapping_sub(0x0E + 6));
        assert_eq!(c.len(), 65);
    }

    #[tokio::test]
    async fn discover_empty_when_absent() {
        let _serial = serial();
        let (mut a, _) = rig(false);
        assert!(a.discover().await.unwrap().is_empty());
        assert!(matches!(a.connect().await, Err(AdapterError::NotConnected)));
        assert!(!a.is_connected());
    }

    #[tokio::test]
    async fn discover_describes_a_128_lamp_keyboard_and_a_126_lamp_one_with_live_on() {
        let _serial = serial();
        let (mut live, _) = rig_live(true);
        assert_eq!(live.discover().await.unwrap()[0].led_count(), LIVE_SLOTS as u32);
        let (mut a, _) = rig(true);
        let d = a.discover().await.unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].id, DeviceId("royuan:3151:4015".into()));
        assert_eq!(d[0].name, "ROYUAN MonsGeek Keyboard");
        assert_eq!(d[0].kind, DeviceKind::Keyboard);
        assert_eq!(d[0].led_count(), PER_KEY_SLOTS as u32);
        assert!(d[0].connected);
        assert_eq!(a.name(), "royuan");
    }

    #[tokio::test]
    async fn direct_mode_sent_once_per_connect() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        a.connect().await.unwrap();
        a.connect().await.unwrap();
        assert_eq!(direct_count(&s.lock().unwrap()), 1);
        a.disconnect().await.unwrap();
        assert!(!a.is_connected());
        a.connect().await.unwrap();
        assert_eq!(direct_count(&s.lock().unwrap()), 2);
    }

    #[tokio::test]
    async fn after_note_resume_the_next_write_sends_direct_mode_before_the_colour() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let id = device_id();
        a.connect().await.unwrap();
        let red = [Rgb8::new(255, 0, 0)];
        a.write_frame(&id, &red).await.unwrap();
        assert_eq!(direct_count(&s.lock().unwrap()), 1);
        a.write_frame(&id, &red).await.unwrap();
        assert_eq!(direct_count(&s.lock().unwrap()), 1, "no resume: no repeat");

        // The production path: the daemon calls note_resume; the adapter notices on its next write.
        crate::note_resume();
        a.write_frame(&id, &red).await.unwrap();
        let g = s.lock().unwrap();
        assert_eq!(direct_count(&g), 2, "direct mode went out again");
        let n = g.sent.len();
        assert_eq!(g.sent[n - 2].as_slice(), direct_mode_report(), "before the colour");
        assert_eq!(&g.sent[n - 2][1..10], &[0x07, 0x15, 0x04, 0x04, 0x07, 0x00, 0x00, 0x00, 0xD4]);
        assert_eq!(g.sent[n - 1].as_slice(), color_report(red[0]), "the colour follows");
        drop(g);
        a.write_frame(&id, &red).await.unwrap();
        assert_eq!(direct_count(&s.lock().unwrap()), 2, "once per resume");
    }

    #[tokio::test]
    async fn unchanged_colour_not_resent_within_a_second() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let id = device_id();
        a.connect().await.unwrap();
        let red = [Rgb8::new(255, 0, 0)];
        a.write_frame(&id, &red).await.unwrap();
        a.write_frame(&id, &red).await.unwrap();
        a.write_frame(&id, &red).await.unwrap();
        // direct mode + one colour
        assert_eq!(s.lock().unwrap().sent.len(), 2);
        // keepalive after a second
        let (c, at) = a.last_sent.unwrap();
        a.write_at(c, at + Duration::from_millis(999)).unwrap();
        assert_eq!(s.lock().unwrap().sent.len(), 2);
        a.write_at(c, at + Duration::from_secs(1)).unwrap();
        assert_eq!(s.lock().unwrap().sent.len(), 3);
    }

    #[tokio::test]
    async fn changed_colour_is_sent() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let id = device_id();
        a.connect().await.unwrap();
        a.write_frame(&id, &[Rgb8::new(255, 0, 0)]).await.unwrap();
        a.write_frame(&id, &[Rgb8::new(0, 255, 0)]).await.unwrap();
        {
            let g = s.lock().unwrap();
            assert_eq!(g.sent.len(), 3);
            assert_eq!(g.sent[2], color_report(Rgb8::new(0, 255, 0)).to_vec());
        }
        assert_eq!(a.read_back(&id).await.unwrap(), vec![Rgb8::new(0, 255, 0)]);
    }

    #[tokio::test]
    async fn empty_frame_sends_black() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let id = device_id();
        a.connect().await.unwrap();
        a.write_frame(&id, &[Rgb8::new(9, 9, 9)]).await.unwrap();
        a.write_frame(&id, &[]).await.unwrap();
        let g = s.lock().unwrap();
        assert_eq!(g.sent.last().unwrap(), &color_report(Rgb8::BLACK).to_vec());
    }

    #[tokio::test]
    async fn failed_send_closes_and_reconnect_resends_direct_mode() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let id = device_id();
        a.connect().await.unwrap();
        s.lock().unwrap().fail_next_send = true;
        assert!(a.write_frame(&id, &[Rgb8::new(1, 1, 1)]).await.is_err());
        assert!(!a.is_connected());
        assert!(matches!(
            a.write_frame(&id, &[Rgb8::new(1, 1, 1)]).await,
            Err(AdapterError::NotConnected)
        ));
        a.connect().await.unwrap();
        let g = s.lock().unwrap();
        assert_eq!(g.opens, 2);
        assert_eq!(direct_count(&g), 2);
    }

    /// #570: a replugged keyboard fails every call on its old handle (os error 1167). The colour
    /// write reported that as a protocol refusal, which reads as the device refusing the request;
    /// a link failure is `Io`, the error a caller closes and reopens a device on (#568).
    #[tokio::test]
    async fn a_dead_handle_on_the_colour_write_is_io_570() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let id = device_id();
        a.connect().await.unwrap();
        s.lock().unwrap().fail_next_send = true;
        let err = a.write_frame(&id, &[Rgb8::new(1, 2, 3)]).await.unwrap_err();
        assert!(
            matches!(err, AdapterError::Io(_)),
            "{err:?}: a dead handle must be an Io link failure, not a protocol refusal"
        );
        assert!(!a.is_connected(), "the dead handle is dropped");
    }

    /// #570: the same mistake in the report that puts the board in direct mode on a connect.
    #[tokio::test]
    async fn a_dead_handle_on_the_connect_report_is_io_570() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        s.lock().unwrap().fail_next_send = true;
        let err = a.connect().await.unwrap_err();
        assert!(
            matches!(err, AdapterError::Io(_)),
            "{err:?}: a dead handle must be an Io link failure, not a protocol refusal"
        );
        assert!(!a.is_connected());
    }

    /// #570: and in the direct-mode report a resume or a refused picture arms.
    #[tokio::test]
    async fn a_dead_handle_on_the_direct_report_is_io_570() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        a.open_and_init().expect("connect");
        // A resume: the mode is unknown, so the next write sends the direct report again.
        a.sent_mode = None;
        a.direct_pending = true;
        s.lock().unwrap().fail_next_send = true;
        let err = a.resend_direct().unwrap_err();
        assert!(
            matches!(err, AdapterError::Io(_)),
            "{err:?}: a dead handle must be an Io link failure, not a protocol refusal"
        );
        assert!(a.direct_pending, "the report stays armed for the next connection");
    }

    /// A frame with a distinct colour in every slot: red is the slot index, so no two match.
    fn distinct_frame() -> Vec<Rgb8> {
        (0..PER_KEY_SLOTS).map(|i| Rgb8::new(i as u8, 255 - i as u8, (i as u8).wrapping_mul(2))).collect()
    }

    /// Opens the fake the way the adapter does and returns its transport.
    fn open_fake(shared: &Arc<Mutex<Shared>>) -> Box<dyn Transport> {
        FakeOpener(shared.clone()).open().unwrap().unwrap()
    }

    #[test]
    fn per_key_report_bytes_and_checksum_for_a_known_frame() {
        // LED 9 red and LED 40 blue, the rest black: the frame the issue's device check sends.
        let mut frame = vec![Rgb8::BLACK; PER_KEY_SLOTS];
        frame[9] = Rgb8::new(255, 0, 0);
        frame[40] = Rgb8::new(0, 0, 255);
        let reports = per_key_reports(&frame);
        assert_eq!(reports.len(), 7);
        for (page, r) in reports.iter().enumerate() {
            assert_eq!(r.len(), 65);
            // [id, opcode, 0, len lo, len hi, page, 0, 0, checksum]; 0xFF - (0x0C + 0x80 + 0x01 + page).
            let ck = 0x72 - page as u8;
            assert_eq!(&r[..9], &[0x00, 0x0C, 0x00, 0x80, 0x01, page as u8, 0x00, 0x00, ck], "page {page}");
        }
        // Slot 9 is bytes 27..30 of the picture: the first report, data starting at byte 9.
        assert_eq!(&reports[0][9 + 27..9 + 30], &[255, 0, 0]);
        // Slot 40 is bytes 120..123: report 2 (bytes 112..168), offset 8; blue is the last of the three.
        assert_eq!(&reports[2][9 + 8..9 + 11], &[0, 0, 255]);
        // Every other data byte is zero.
        let lit: usize = reports.iter().flat_map(|r| r[9..].iter()).filter(|b| **b != 0).count();
        assert_eq!(lit, 2);
        // The last report carries 48 bytes, then zeros.
        assert_eq!(reports[6][8], 0x6C, "checksum of page 6");
        assert!(reports[6][9 + 48..].iter().all(|b| *b == 0));
    }

    #[test]
    fn per_key_report_pads_a_short_frame_with_black() {
        let reports = per_key_reports(&[Rgb8::new(1, 2, 3)]);
        assert_eq!(&reports[0][9..13], &[1, 2, 3, 0]);
        assert!(reports.iter().all(|r| r.len() == 65));
    }

    #[test]
    fn user_picture_mode_bytes_and_checksum() {
        let r = user_picture_mode_report();
        assert_eq!(&r[..10], &[0x00, 0x07, 0x0D, 0x03, 0x04, 0x00, 0x00, 0xC8, 0xC8, 0x54]);
        assert!(r[10..].iter().all(|b| *b == 0));
    }

    #[test]
    fn fake_decodes_a_full_frame_of_distinct_colours_to_the_right_keys() {
        let (_, shared) = rig(true);
        let mut dev = open_fake(&shared);
        let frame = distinct_frame();
        for r in per_key_reports(&frame) {
            dev.send_feature(&r).unwrap();
        }
        dev.send_feature(&user_picture_mode_report()).unwrap();
        let g = shared.lock().unwrap();
        assert_eq!(g.picture.complete, 1);
        assert_eq!(g.picture.keys(), frame);
        assert_eq!(g.picture.mode, Some(13));
        // Spot checks by index, so a shifted decode cannot match by accident.
        assert_eq!(g.picture.keys()[0], Rgb8::new(0, 255, 0));
        assert_eq!(g.picture.keys()[55], Rgb8::new(55, 200, 110));
        assert_eq!(g.picture.keys()[127], Rgb8::new(127, 128, 254));
    }

    #[test]
    fn fake_refuses_a_bad_per_key_report_and_keeps_the_picture() {
        let (_, shared) = rig(true);
        let mut dev = open_fake(&shared);
        let mut r = per_key_report(0, &[Rgb8::new(9, 9, 9)]);
        r[8] ^= 1;
        assert_eq!(dev.send_feature(&r).unwrap_err(), "bad checksum");
        let mut wrong_page = per_key_report(0, &[]);
        wrong_page[5] = 7;
        wrong_page[8] = complement(wrong_page[1..8].iter().map(|b| u32::from(*b)).sum());
        assert!(dev.send_feature(&wrong_page).unwrap_err().starts_with("bad picture header"));
        assert!(dev.send_feature(&r[..64]).is_err());
        let g = shared.lock().unwrap();
        assert!(g.sent.is_empty(), "refused reports are not recorded");
        assert!(g.picture.keys().iter().all(|c| *c == Rgb8::BLACK));
        assert_eq!(g.picture.complete, 0);
    }

    #[test]
    fn a_picture_with_a_page_missing_is_not_complete() {
        let (_, shared) = rig(true);
        let mut dev = open_fake(&shared);
        let frame = distinct_frame();
        for (page, r) in per_key_reports(&frame).iter().enumerate() {
            if page != 3 {
                dev.send_feature(r).unwrap();
            }
        }
        assert_eq!(shared.lock().unwrap().picture.complete, 0);
        dev.send_feature(&per_key_report(3, &frame)).unwrap();
        assert_eq!(shared.lock().unwrap().picture.complete, 1);
    }

    #[test]
    fn live_slots_run_up_each_column_from_the_bottom_row() {
        // Row 0 is the top row; a column's slots start at its bottom row.
        assert_eq!(key_slot(5, 0), Some(0), "the bottom row of the first column is slot 0");
        assert_eq!(key_slot(0, 0), Some(5), "the top row of the first column is slot 5");
        assert_eq!(key_slot(5, 1), Some(6), "the next column starts at the bottom again");
        assert_eq!(key_slot(0, 20), Some(125), "the last cell is the last slot");
        assert_eq!((KEY_ROWS, KEY_COLS, LIVE_SLOTS), (6, 21, 126));
        // The one observed column (N, H, Y, 6, F5 from the bottom, 2026-11-16) takes five
        // consecutive slots of one column: rows 4 to 0 of column 6 hold slots 37 to 41 in
        // order. Which key is on which row there is the stagger UNKNOWN beyond this column.
        let column: Vec<usize> = (0..KEY_ROWS).rev().filter_map(|row| key_slot(row, 6)).collect();
        assert_eq!(column, vec![36, 37, 38, 39, 40, 41]);
        for slot in 0..LIVE_SLOTS {
            let (row, col) = slot_position(slot);
            assert_eq!(key_slot(row, col), Some(slot));
            assert!(row < KEY_ROWS && col < KEY_COLS);
        }
    }

    #[test]
    fn a_cell_outside_the_grid_has_no_slot() {
        // A seventh row would alias the next column's top key.
        assert_eq!(key_slot(KEY_ROWS, 0), None);
        assert_eq!(key_slot(0, KEY_COLS), None);
        assert_eq!(key_slot(0, usize::MAX), None);
        assert_eq!(key_slot(usize::MAX, 0), None);
    }

    #[test]
    fn slots_run_down_each_column() {
        // The matrix while live is off: the one the adapter had before #10 (copied from main).
        assert_eq!(legacy_key_slot(0, 0), Some(0));
        assert_eq!(legacy_key_slot(5, 0), Some(5));
        assert_eq!(legacy_key_slot(0, 1), Some(6));
        // The two keys confirmed on a FUN60 Pro by the monsgeek-rgb notes (A = 9, B = 40) are the
        // second column's home-row key and the seventh column's bottom-letter-row key.
        assert_eq!(legacy_slot_position(9), (3, 1));
        assert_eq!(legacy_slot_position(40), (4, 6));
        for slot in 0..PER_KEY_SLOTS {
            let (row, col) = legacy_slot_position(slot);
            assert_eq!(legacy_key_slot(row, col), Some(slot));
            assert!(col < LEGACY_KEY_COLS);
        }
        assert_eq!(LEGACY_KEY_COLS, 22);
    }

    #[test]
    fn a_key_outside_the_matrix_has_no_slot() {
        // A seventh row would alias the next column's top key.
        assert_eq!(legacy_key_slot(KEY_ROWS, 0), None);
        // Column 21 holds slots 126 and 127 only.
        assert_eq!(legacy_key_slot(1, 21), Some(127));
        assert_eq!(legacy_key_slot(2, 21), None);
        assert_eq!(legacy_key_slot(0, LEGACY_KEY_COLS), None);
        assert_eq!(legacy_key_slot(0, usize::MAX), None);
    }

    #[test]
    fn per_key_report_drops_colours_past_the_last_slot() {
        let mut frame = vec![Rgb8::new(9, 9, 9); PER_KEY_SLOTS];
        frame[PER_KEY_SLOTS - 1] = Rgb8::new(1, 2, 3);
        let exact = per_key_reports(&frame);
        frame.extend([Rgb8::new(200, 100, 50); 10]);
        assert_eq!(per_key_reports(&frame), exact, "colours past slot 127 change no byte");
        // Slot 127 is the last 3 of page 6's 48 data bytes; the rest of the report is zero.
        assert_eq!(&exact[6][9 + 45..9 + 48], &[1, 2, 3]);
        assert!(exact[6][9 + 48..].iter().all(|b| *b == 0));
    }

    #[tokio::test]
    async fn unsupported_and_unknown() {
        let _serial = serial();
        let (mut a, _) = rig(true);
        let id = device_id();
        assert!(matches!(a.set_zone_size(&id, 0, 5).await, Err(AdapterError::Unsupported(_))));
        let other = DeviceId("x".into());
        assert!(matches!(a.write_frame(&other, &[]).await, Err(AdapterError::UnknownDevice(_))));
    }

    // ---- #312: stills on change

    /// The still tests stream at 10 fps, slower than the engine: one page of an upload a frame.
    const FRAME_MS: u64 = 100;
    /// Frames in one simulated hour at [`FRAME_MS`].
    const HOUR_FRAMES: u64 = 3_600_000 / FRAME_MS;
    /// Frames in one simulated day at [`FRAME_MS`].
    const DAY_FRAMES: u64 = 24 * HOUR_FRAMES;

    /// A breathing frame: every key the same colour, `level` of full brightness at the peak, at
    /// `hz` cycles a second.
    fn breathing_frame(t: f64, hz: f64, level: f64) -> Vec<Rgb8> {
        let swing = level * 255.0 * (1.0 + (std::f64::consts::TAU * hz * t).cos()) / 2.0;
        let v = swing.round().clamp(0.0, 255.0) as u8;
        vec![Rgb8::new(v, v, v); PER_KEY_SLOTS]
    }

    /// A ramp of `step_per_s` steps a second: the whole board climbs from black to white and
    /// starts again, a drift no still window can follow for long.
    fn ramp_frame(t: f64, step_per_s: f64) -> Vec<Rgb8> {
        let v = (t * step_per_s).rem_euclid(255.0).round() as u8;
        vec![Rgb8::new(v, v, v); PER_KEY_SLOTS]
    }

    /// Streams `frame(t)` every [`FRAME_MS`] of the simulated clock for `frames` frames.
    fn simulate(a: &mut RoyuanAdapter, t0: Instant, frames: u64, frame: impl Fn(f64) -> Vec<Rgb8>) {
        for i in 0..frames {
            let ms = i * FRAME_MS;
            let f = frame(ms as f64 / 1000.0);
            a.write_frame_at(&f, at(t0, ms)).expect("a frame");
        }
    }

    /// What a run of frames did to the flash: attempts started, whole pictures written, pages.
    #[derive(Debug, PartialEq, Eq)]
    struct Wear {
        attempts: usize,
        pictures: u32,
        pages: usize,
    }

    /// Runs `frames` of `frame` on a fresh keyboard and reports what it wrote.
    fn wear_of(frames: u64, frame: impl Fn(f64) -> Vec<Rgb8>) -> Wear {
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        simulate(&mut a, t0, frames, frame);
        let g = s.lock().unwrap();
        Wear { attempts: upload_count(&g), pictures: g.picture.complete, pages: userpic_count(&g) }
    }

    /// How many uploads started: the page-0 reports.
    fn upload_count(s: &Shared) -> usize {
        s.sent.iter().filter(|r| r[1] == SET_USERPIC && r[5] == 0).count()
    }

    #[test]
    fn an_animated_frame_never_uploads() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        // Every frame moves by more than one step in every channel for six seconds.
        for step in 0..60u32 {
            let frame: Vec<Rgb8> = (0..PER_KEY_SLOTS)
                .map(|slot| {
                    let n = slot as u32 + step * 17;
                    Rgb8::new((n & 0xFF) as u8, (n.wrapping_mul(3) & 0xFF) as u8, (n.wrapping_mul(7) & 0xFF) as u8)
                })
                .collect();
            a.write_frame_at(&frame, at(t0, 100 * u64::from(step))).expect("a frame");
        }
        let g = s.lock().unwrap();
        assert_eq!(g.picture.complete, 0, "an animated effect never uploads a picture");
        assert_eq!(userpic_count(&g), 0, "no page of a picture went out");
        assert_eq!(mode_count(&g), 0, "the board never entered light mode 13");
        assert!(color_count(&g) > 0, "the whole-board colour kept streaming");
    }

    #[test]
    fn a_frame_still_for_two_seconds_uploads_once() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        // Two seconds of one unchanged frame: nothing is uploaded yet.
        hold(&mut a, &frame, 0, 2000, t0);
        assert_eq!(userpic_count(&s.lock().unwrap()), 0, "a still alone waits for two seconds");
        // The still crosses 2 s here: the first page goes out.
        a.write_frame_at(&frame, at(t0, 2000)).expect("the trigger frame");
        assert_eq!(userpic_count(&s.lock().unwrap()), 1, "page 0 goes out at two seconds");
        // Pages 1 to 6, 100 ms apart, then light mode 13 two seconds after page 6.
        hold(&mut a, &frame, 2100, 4700, t0);
        let g = s.lock().unwrap();
        assert_eq!(g.picture.complete, 1, "one whole picture arrived");
        assert_eq!(g.picture.keys(), frame, "every key got its slot's colour");
        assert_eq!(g.picture.mode, Some(13), "light mode 13 shows it");
        assert_eq!(userpic_count(&g), PER_KEY_PAGES, "seven pages once");
        assert_eq!(mode_count(&g), 1, "one mode report");
    }

    #[test]
    fn two_changes_inside_ten_seconds_upload_once_the_last() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let first = distinct_frame();
        hold(&mut a, &first, 0, 4700, t0);
        assert_eq!(s.lock().unwrap().picture.complete, 1, "the first still uploaded");
        // Two changes inside the 10 s after that upload (it went out at 2 s).
        let second = shifted_frame(40);
        let third = shifted_frame(80);
        hold(&mut a, &second, 5000, 7000, t0);
        hold(&mut a, &third, 7000, 12000, t0);
        assert_eq!(
            userpic_count(&s.lock().unwrap()),
            PER_KEY_PAGES,
            "the deferred still does not upload early"
        );
        // The gap ends at 12 s; the latest still goes out then.
        hold(&mut a, &third, 12000, 17000, t0);
        let g = s.lock().unwrap();
        assert_eq!(g.picture.complete, 2, "one upload before the changes and one after the gap");
        assert_eq!(g.picture.keys(), third, "the latest still is the one on the board");
        assert_eq!(userpic_count(&g), 2 * PER_KEY_PAGES, "two uploads, seven pages each");
    }

    #[test]
    fn moving_again_returns_to_the_whole_board_colour() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 4700, t0);
        assert_eq!(s.lock().unwrap().picture.mode, Some(13), "the still shows");
        let colours = color_count(&s.lock().unwrap());
        // Still frames leave the board alone: no whole-board colour while the picture shows.
        hold(&mut a, &frame, 4700, 6000, t0);
        assert_eq!(color_count(&s.lock().unwrap()), colours, "the colour is silent while the still shows");
        // The frame moves: direct mode and the whole-board colour go out in that write.
        let moving = shifted_frame(60);
        let before = s.lock().unwrap().sent.len();
        a.write_frame_at(&moving, at(t0, 6000)).expect("the moving frame");
        let g = s.lock().unwrap();
        let sent = &g.sent[before..];
        assert_eq!(sent.len(), 2, "direct mode, then the colour, at once");
        assert_eq!(sent[0].as_slice(), direct_mode_report());
        assert_eq!(sent[1].as_slice(), color_report(frame_color(&moving)));
        assert_eq!(g.picture.mode, Some(21), "the board is back in canvas-rgb's own mode");
    }

    #[test]
    fn the_live_matrix_names_every_lamp_once_and_has_no_gaps() {
        let _serial = serial();
        let (a, _) = rig_live(true);
        let map = key_map();
        assert_eq!(map.len(), KEY_ROWS * KEY_COLS);
        assert!(map.iter().all(|entry| entry.is_some()), "which positions hold no key is UNKNOWN");
        let mut slots: Vec<u32> = map.iter().flatten().copied().collect();
        slots.sort_unstable();
        assert_eq!(slots, (0..LIVE_SLOTS as u32).collect::<Vec<_>>(), "each lamp once");
        for row in 0..KEY_ROWS {
            for col in 0..KEY_COLS {
                assert_eq!(
                    map[row * KEY_COLS + col],
                    key_slot(row, col).map(|slot| slot as u32),
                    "row {row}, column {col}"
                );
            }
        }
        // Column-major from the bottom: the bottom-left cell is slot 0, the top-left slot 5.
        assert_eq!(map[5 * KEY_COLS], Some(0));
        assert_eq!(map[0], Some(5));
        assert_eq!(map[KEY_COLS - 1], Some(125));
        let zone = &a.device_info().zones[0];
        assert_eq!(zone.led_count, LIVE_SLOTS as u32);
        assert_eq!(zone.kind, ZoneKind::Matrix { width: 21, height: 6, map });
    }

    #[tokio::test]
    async fn a_live_fallback_frame_reaches_the_right_keys_by_the_key_map() {
        // The fallback (live on, the board refuses `0x0F`): a zone frame is a still, and every
        // matrix cell's colour reaches the picture slot the picture gives that cell (checked on
        // the device, 2026-11-13: slot 9 is A, the cell at row 3, column 1).
        let _serial = serial();
        let (mut a, s) = rig_live(true);
        s.lock().unwrap().refuse_sync = true;
        a.connect().await.unwrap();
        let map = key_map();
        let frame: Vec<Rgb8> = (0..LIVE_SLOTS)
            .map(|led| Rgb8::new((led * 3) as u8, (255 - led) as u8, (led / 2) as u8))
            .collect();
        let t0 = Instant::now();
        for ms in (0..4700).step_by(100) {
            a.write_frame_at(&frame, at(t0, ms)).unwrap();
        }
        let g = s.lock().unwrap();
        assert_eq!(g.picture.complete, 1);
        let keys = g.picture.keys();
        for row in 0..KEY_ROWS {
            for col in 0..KEY_COLS {
                let led = map[row * KEY_COLS + col].unwrap() as usize;
                assert_eq!(keys[still_slot(row, col)], frame[led], "cell row {row}, column {col}");
            }
        }
        // A is row 3, column 1: the live grid's slot 8, the picture's slot 9.
        assert_eq!(map[3 * KEY_COLS + 1], Some(8));
        assert_eq!(keys[9], frame[8]);
        // Slots the grid does not reach stay black.
        assert_eq!(&keys[126..], &[Rgb8::BLACK, Rgb8::BLACK]);
    }

    #[test]
    fn a_distinct_colour_frame_reaches_the_right_keys_by_the_key_map() {
        // Live off (the default): copied from main, 128 lamps in the picture's own slot order.
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let map = legacy_key_map();
        let frame: Vec<Rgb8> = (0..PER_KEY_SLOTS)
            .map(|slot| Rgb8::new((slot * 3) as u8, (255 - slot) as u8, (slot / 2) as u8))
            .collect();
        hold(&mut a, &frame, 0, 4700, t0);
        let g = s.lock().unwrap();
        assert_eq!(g.picture.complete, 1);
        let keys = g.picture.keys();
        // A is the second column's home-row key: row 3, column 1, slot 9 (checked on the device).
        assert_eq!(map[3 * LEGACY_KEY_COLS + 1], Some(9));
        assert_eq!(keys[9], frame[9]);
        // B is row 4, column 6, slot 40.
        assert_eq!(map[4 * LEGACY_KEY_COLS + 6], Some(40));
        assert_eq!(keys[40], frame[40]);
        // Every key the map names carries its slot's colour.
        for (entry, slot) in map.iter().enumerate() {
            if let Some(slot) = slot {
                assert_eq!(keys[*slot as usize], frame[*slot as usize], "map entry {entry}");
            }
        }
    }

    #[test]
    fn gaps_in_the_matrix_are_skipped() {
        // Live off (the default): copied from main, the 22 by 6 matrix with four gaps.
        let _serial = serial();
        let (a, _) = rig(true);
        let map = legacy_key_map();
        assert_eq!(map.len(), KEY_ROWS * LEGACY_KEY_COLS);
        assert_eq!(
            map.iter().filter(|entry| entry.is_none()).count(),
            KEY_ROWS * LEGACY_KEY_COLS - PER_KEY_SLOTS,
            "the four positions past slot 127 are gaps"
        );
        for row in 0..KEY_ROWS {
            for col in 0..LEGACY_KEY_COLS {
                assert_eq!(
                    map[row * LEGACY_KEY_COLS + col],
                    legacy_key_slot(row, col).map(|slot| slot as u32),
                    "row {row}, column {col}"
                );
            }
        }
        // The last column holds the last two slots on its top rows, and gaps below them.
        assert_eq!(map[21], Some(126));
        assert_eq!(map[LEGACY_KEY_COLS + 21], Some(127));
        assert_eq!(map[2 * LEGACY_KEY_COLS + 21], None);
        // The zone the editor sees has one LED per key, not one per position.
        let zone = &a.device_info().zones[0];
        assert_eq!(zone.led_count, PER_KEY_SLOTS as u32);
        assert_eq!(zone.kind, ZoneKind::Matrix { width: 22, height: 6, map });
    }

    #[test]
    fn a_refused_upload_falls_back_to_one_colour() {
        let _serial = serial();
        let logs = crate::test_logs::LogBuf::default();
        let _guard = logs.install();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 2100, t0);
        assert_eq!(userpic_count(&s.lock().unwrap()), 1, "page 0 went out");
        // The keyboard refuses page 1.
        s.lock().unwrap().fail_next_send = true;
        hold(&mut a, &frame, 2100, 2400, t0);
        let g = s.lock().unwrap();
        assert_eq!(g.picture.complete, 0, "no picture arrived");
        assert_ne!(g.picture.mode, Some(13), "the board never entered light mode 13");
        assert_eq!(
            g.sent.last().unwrap(),
            &color_report(frame_color(&frame)).to_vec(),
            "the whole-board colour took over"
        );
        assert!(g.sent.iter().rev().any(|r| r.as_slice() == direct_mode_report()), "direct mode again");
        drop(g);
        assert!(a.is_connected(), "a refused page does not cost the device");
        let text = logs.text();
        assert_eq!(text.matches("per-key picture").count(), 1, "the refusal is logged once: {text}");
    }

    #[test]
    fn device_id_and_zone_index_are_unchanged() {
        let (a, _) = rig(true);
        let d = a.device_info();
        assert_eq!(d.id, DeviceId("royuan:3151:4015".into()));
        assert_eq!(d.zones.len(), 1);
        let zone = &d.zones[0];
        assert_eq!(zone.index, 0, "the zone index stays 0");
        assert_eq!(zone.name, "Keyboard");
        // Live off, the default: the zone is the one main shipped, 22 by 6 and 128 lamps.
        assert_eq!(zone.kind, ZoneKind::Matrix { width: 22, height: 6, map: legacy_key_map() });
        assert_eq!(zone.led_count, PER_KEY_SLOTS as u32);
        assert_eq!(zone.min_leds, PER_KEY_SLOTS as u32);
        assert_eq!(zone.max_leds, PER_KEY_SLOTS as u32);
        assert!(!zone.resizable);
        // With the variable set the zone is the 21 by 6 grid of 126 lamps, and nothing else changes.
        let (live, _) = rig_live(true);
        let zone = &live.device_info().zones[0];
        assert_eq!(zone.kind, ZoneKind::Matrix { width: 21, height: 6, map: key_map() });
        assert_eq!((zone.led_count, zone.min_leds, zone.max_leds), (126, 126, 126));
        assert_eq!((zone.index, zone.name.as_str()), (0, "Keyboard"));
    }

    #[test]
    fn a_frame_longer_or_shorter_than_the_key_count_never_panics() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        for (i, len) in [0usize, 1, 127, 128, 129, 1000].into_iter().enumerate() {
            let frame: Vec<Rgb8> =
                (0..len).map(|n| Rgb8::new((n & 0xFF) as u8, 7, 9)).collect();
            let expected = color_report(frame_color(&frame)).to_vec();
            a.write_frame_at(&frame, at(t0, 500 * i as u64)).expect("a frame of any length");
            let g = s.lock().unwrap();
            assert_eq!(g.sent.last().unwrap(), &expected, "a {len}-colour frame averages");
        }
        assert_eq!(s.lock().unwrap().picture.complete, 0, "no still ran long enough to upload");
    }

    // ---- #312 review pass 2: flash wear, over an hour and over a day (B1, B2)

    #[test]
    fn a_dim_breathing_effect_uploads_a_handful_of_pictures_a_day() {
        let _serial = serial();
        // 5% of full brightness at 0.1 Hz: a 13-step swing over ten seconds, the effect the
        // review measured at 360 uploads an hour (one every ten seconds, all day).
        let dim = |t: f64| breathing_frame(t, 0.1, 0.05);
        // One picture, in the first hour, and never another: the frame moves away while its
        // picture is being written, so the abandon doubles the window to 4 s, and the swing
        // never holds within a step that long again. Before pass 2 the window never saw those
        // abandons at all, so this effect sat on the hourly cap forever.
        let hour = Wear { attempts: 1, pictures: 1, pages: PER_KEY_PAGES };
        assert_eq!(wear_of(HOUR_FRAMES, dim), hour, "a dim breathing effect in an hour");
        assert_eq!(wear_of(DAY_FRAMES, dim), hour, "and in a day");
    }

    #[test]
    fn a_slow_ramp_uploads_a_handful_of_pictures_a_day() {
        let _serial = serial();
        // A step every 2.5 s: a still holds within one step for five seconds, the review's 0.4
        // steps a second, 360 uploads an hour before the caps.
        let ramp = |t: f64| ramp_frame(t, 0.4);
        // Two: the first still uploads and shows; the frame moves, the window doubles to 4 s and
        // a second picture goes up; its abandon doubles to 8 s, which the ramp never holds.
        let day = Wear { attempts: 2, pictures: 2, pages: 2 * PER_KEY_PAGES };
        assert_eq!(wear_of(HOUR_FRAMES, ramp), day, "a slow ramp in an hour");
        assert_eq!(wear_of(DAY_FRAMES, ramp), day, "and in a day");
    }

    #[test]
    fn a_wide_slow_breathing_effect_uploads_a_handful_of_pictures_a_day() {
        let _serial = serial();
        // Black to white and back over 50 s: a peak holds within a step for about 2.8 s.
        let wide = |t: f64| breathing_frame(t, 0.02, 1.0);
        let day = Wear { attempts: 1, pictures: 1, pages: PER_KEY_PAGES };
        assert_eq!(wear_of(HOUR_FRAMES, wide), day, "a wide breathing effect in an hour");
        assert_eq!(wear_of(DAY_FRAMES, wide), day, "and in a day");
    }

    #[test]
    fn a_static_rainbow_uploads_once_a_day() {
        let _serial = serial();
        let frame = distinct_frame();
        let day = Wear { attempts: 1, pictures: 1, pages: PER_KEY_PAGES };
        assert_eq!(wear_of(HOUR_FRAMES, |_| frame.clone()), day, "a static rainbow in an hour");
        assert_eq!(wear_of(DAY_FRAMES, |_| frame.clone()), day, "and in a day");
    }

    /// A keyboard that leaves and comes back every five seconds, for `spans` of five seconds.
    fn flapping(spans: u64) -> Wear {
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        let frame = distinct_frame();
        for i in 0..spans {
            let t = i * 5000;
            a.open_and_init().expect("the keyboard came back");
            hold(&mut a, &frame, t, t + 2500, t0);
        }
        let g = s.lock().unwrap();
        Wear { attempts: upload_count(&g), pictures: g.picture.complete, pages: userpic_count(&g) }
    }

    #[test]
    fn a_flapping_device_uploads_at_most_the_caps() {
        let _serial = serial();
        // Each connection gets a fresh still window, so the gap and the caps are all that hold
        // it: four an hour, twenty-four a day, and a picture is never whole because the
        // keyboard leaves in the middle of its pages.
        assert_eq!(flapping(720).attempts, UPLOADS_PER_HOUR_MAX, "one hour of flapping");
        assert_eq!(flapping(17_280).attempts, UPLOADS_PER_DAY_MAX, "one day of flapping");
    }

    /// A still frame for `frames`, on a keyboard that refuses every picture page.
    fn refused_pages(frames: u64) -> (Wear, usize, bool, usize, usize) {
        let shared =
            Arc::new(Mutex::new(Shared { present: true, refuse_pages: true, ..Default::default() }));
        let mut a = RoyuanAdapter::with_opener(Box::new(FakeOpener(shared.clone())));
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        simulate(&mut a, t0, frames, |_| frame.clone());
        let connected = a.is_connected();
        let attempts = a.attempts.len();
        let g = shared.lock().unwrap();
        let wear = Wear { attempts, pictures: g.picture.complete, pages: userpic_count(&g) };
        (wear, g.refused, connected, direct_count(&g), color_count(&g))
    }

    #[test]
    fn a_keyboard_that_refuses_every_page_uploads_at_most_the_caps() {
        let _serial = serial();
        let logs = crate::test_logs::LogBuf::default();
        let _guard = logs.install();
        // Before pass 2 a refused page 0 was not counted and did not start the gap, so the next
        // frame tried the flash again: an erroring endpoint wrote once per frame.
        let (hour, hour_refused, connected, direct, colors) = refused_pages(HOUR_FRAMES);
        assert_eq!(
            hour_refused, UPLOADS_PER_HOUR_MAX,
            "page-0 sends in an hour with every page refused"
        );
        assert_eq!(hour.attempts, UPLOADS_PER_HOUR_MAX, "and the attempts they count as");
        assert_eq!(hour.pages, 0, "no page ever landed");
        assert!(connected, "a refused page does not cost the device");
        assert!(direct > 0, "direct mode goes back out");
        assert!(colors > 0, "and the whole-board colour streams again");
        let (day, day_refused, ..) = refused_pages(DAY_FRAMES);
        assert_eq!(day.attempts, UPLOADS_PER_DAY_MAX, "attempts in a day with every page refused");
        assert_eq!(day_refused, day.attempts, "one page-0 send per attempt, all day");
        assert_eq!(
            logs.text().matches("per-key picture").count(),
            2,
            "one refusal line per run, not one per attempt"
        );
    }

    // ---- #312 review pass 2: the counters and the picture across a restart (S1)

    #[test]
    fn a_picture_a_previous_run_wrote_is_shown_again_without_a_write() {
        let _serial = serial();
        let frame = distinct_frame();
        // The first run writes the picture and leaves the file behind.
        let store = FakeStore::with(StoredStills::default());
        {
            let (mut a, s) = rig_stored(true, store.clone());
            let t0 = Instant::now();
            a.open_and_init().expect("connect");
            hold(&mut a, &frame, 0, 4700, t0);
            assert_eq!(s.lock().unwrap().picture.complete, 1, "the first run wrote it");
        }
        let saved = store.saved();
        assert_eq!(saved.picture, Some(picture_hash(&frame)), "the file holds its hash");
        assert_eq!(saved.attempts_ms.len(), 1, "and the attempt");
        // A daemon restart: the same still comes back, and only light mode 13 goes out.
        let (mut b, s) = rig_stored(true, store);
        let t0 = Instant::now();
        b.open_and_init().expect("connect");
        hold(&mut b, &frame, 0, 12_000, t0);
        let g = s.lock().unwrap();
        assert_eq!(upload_count(&g), 0, "the picture was not written again");
        assert_eq!(mode_count(&g), 1, "light mode 13 showed it");
        assert_eq!(g.picture.mode, Some(13));
    }

    #[test]
    fn the_attempts_a_previous_run_made_still_count() {
        let _serial = serial();
        let frame = distinct_frame();
        // Four attempts in the last hour: the hour is spent, so the first frees at 30 minutes.
        let now = unix_ms_now();
        let hour = 3_600_000u64;
        let stored = StoredStills {
            attempts_ms: vec![now - hour / 2, now - hour / 3, now - hour / 6, now - 60_000],
            picture: None,
            modes_13_ms: Vec::new(),
        };
        let (mut a, s) = rig_stored(true, FakeStore::with(stored));
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        simulate(&mut a, t0, 25 * 60 * 10, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 0, "no attempt while the stored hour is spent");
        // The oldest stored attempt is half an hour old, so the hour frees at 30 minutes.
        simulate(&mut a, at(t0, 25 * 60 * 1000), 6 * 60 * 10, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 1, "an attempt once the hour frees");
        // The same over a day: twenty-four stored attempts spend the day, and only the oldest
        // ageing out of the rolling window (at about 55 minutes) frees one write.
        let stored = StoredStills {
            attempts_ms: (0..24).map(|k| now - hour * k - 60_000).collect(),
            picture: None,
            modes_13_ms: Vec::new(),
        };
        let (mut b, s) = rig_stored(true, FakeStore::with(stored));
        let t0 = Instant::now();
        b.open_and_init().expect("connect");
        simulate(&mut b, t0, DAY_FRAMES, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 1, "only the slot that ages out is used");
    }

    #[test]
    fn stamps_from_the_future_count_as_now() {
        let _serial = serial();
        let frame = distinct_frame();
        // The clock was set back: four attempts "an hour ahead" count from now, so the hour is
        // spent for the whole hour that follows (#312 review pass 3, S3).
        let now = unix_ms_now();
        let hour = 3_600_000u64;
        let stored = StoredStills {
            attempts_ms: (0..4).map(|k| now + hour - k).collect(),
            picture: None,
            modes_13_ms: Vec::new(),
        };
        let (mut a, s) = rig_stored(true, FakeStore::with(stored));
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        simulate(&mut a, t0, 30 * 60 * 10, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 0, "the future stamps hold their slots");
        simulate(&mut a, at(t0, 30 * 60 * 1000), 35 * 60 * 10, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 1, "and free again an hour on");
    }

    #[test]
    fn a_file_whose_newest_stamp_is_a_day_ahead_is_broken() {
        let _serial = serial();
        let frame = distinct_frame();
        let now = unix_ms_now();
        let future = StoredStills {
            attempts_ms: vec![now + 25 * 3_600_000],
            picture: None,
            modes_13_ms: Vec::new(),
        };
        let (mut a, s) = rig_stored(true, FakeStore::with(future));
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        simulate(&mut a, t0, 6000, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 0, "a day-ahead stamp is a broken file");
        // Broken means the history is lost, so the day is spent, not just the ten minutes.
        simulate(&mut a, at(t0, 600_000), 4000, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 0, "and the day stays spent");
    }

    #[test]
    fn a_missing_file_waits_ten_minutes() {
        let _serial = serial();
        let frame = distinct_frame();
        let (mut a, s) = rig_stored(true, FakeStore::missing());
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        // Nothing may be written until the hold-off ends: a missing file cannot buy attempts.
        simulate(&mut a, t0, 6000, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 0, "no attempt inside the hold-off");
        // Ten minutes after the start, one still is written, all seven pages.
        simulate(&mut a, at(t0, 600_000), 4000, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 1, "an attempt once the hold-off ends");
        assert_eq!(userpic_count(&s.lock().unwrap()), PER_KEY_PAGES, "and it is whole");
    }

    #[test]
    fn a_broken_file_spends_the_day() {
        let _serial = serial();
        let frame = distinct_frame();
        // A file that is there but has lost its history: the day is spent, not a fresh start
        // after ten minutes (#312 review pass 4, S-2).
        let (mut a, s) = rig_stored(true, FakeStore::broken());
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        simulate(&mut a, t0, HOUR_FRAMES, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 0, "no write in the first hour");
        simulate(&mut a, at(t0, 3_600_000), DAY_FRAMES - HOUR_FRAMES - 12, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 0, "nor in the rest of the day");
        simulate(&mut a, at(t0, 86_399_000), 200, |_| frame.clone());
        assert_eq!(upload_count(&s.lock().unwrap()), 1, "and one the day after");
    }

    #[test]
    fn a_file_store_round_trips_and_a_missing_file_is_none() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-stills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("royuan-stills.json");
        let store = FileStillStore::new(&path);
        assert_eq!(store.load().expect("no file is not an error"), None, "a missing file is None");
        let stored = StoredStills {
            attempts_ms: vec![1_700_000_000_000, 1_700_000_010_000],
            picture: Some(42),
            modes_13_ms: vec![1_700_000_020_000],
        };
        store.save(&stored).expect("the file is written");
        assert_eq!(store.load().expect("the file reads"), Some(stored));
        // A file that will not parse is an error, not a silent reset.
        std::fs::write(&path, b"{ not json").expect("the broken file is written");
        assert!(store.load().is_err(), "a broken file does not load");
        // An empty object parses but has none of the three fields: that is a broken file, not an
        // empty history, or a truncated write would reset the counters with no hold-off.
        std::fs::write(&path, b"{}").expect("the empty object is written");
        assert!(store.load().is_err(), "an empty object is broken");
        // A file from before the picture-mode stamps is broken too: the shape is required.
        std::fs::write(&path, b"{\"attempts_ms\":[],\"picture\":null}").expect("the old shape");
        assert!(store.load().is_err(), "a file without the mode stamps is broken");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_store_that_cannot_be_written_stops_every_upload() {
        let _serial = serial();
        let logs = crate::test_logs::LogBuf::default();
        let _guard = logs.install();
        // A full disk or a read-only folder: the attempt cannot be made durable, so no page may
        // go out, all day (#312 review pass 3, B1).
        let store = FakeStore::read_only(StoredStills::default());
        let (mut a, s) = rig_stored(true, store.clone());
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        simulate(&mut a, t0, DAY_FRAMES, |_| frame.clone());
        let g = s.lock().unwrap();
        assert_eq!(userpic_count(&g), 0, "not one page: an unsaved attempt never starts");
        assert!(color_count(&g) > 0, "the whole-board colour keeps streaming");
        assert_eq!(g.picture.mode, Some(21), "and the board stays in direct mode");
        assert_eq!(g.picture.complete, 0);
        drop(g);
        assert!(a.is_connected(), "the device stays usable");
        let saves = store.saves();
        assert!(saves > 1, "the write is retried, not latched for the run: {saves}");
        assert!(saves <= 24 * 3600 + 10, "at most one save a second over the day: {saves}");
        assert_eq!(
            logs.text().matches("cannot be written").count(),
            24,
            "one line an hour over the simulated day, not one a frame"
        );
    }

    #[test]
    fn a_crash_after_page_three_leaves_nothing_to_show() {
        let _serial = serial();
        let first = distinct_frame();
        let second = shifted_frame(60);
        let store = FakeStore::with(StoredStills::default());
        {
            let (mut a, s) = rig_stored(true, store.clone());
            let t0 = Instant::now();
            a.open_and_init().expect("connect");
            // A whole picture first, so the file has a hash to go stale.
            hold(&mut a, &first, 0, 4700, t0);
            assert_eq!(s.lock().unwrap().picture.complete, 1, "the first picture is up");
            assert_eq!(store.saved().picture, Some(picture_hash(&first)), "the file knows it");
            // A second still starts at 12 s (the gap); pages 0 to 3 land, then the adapter is
            // dropped without a disconnect: a crash.
            hold(&mut a, &second, 4700, 12_400, t0);
            assert_eq!(
                userpic_count(&s.lock().unwrap()),
                PER_KEY_PAGES + 4,
                "four pages of the second landed"
            );
        }
        let saved = store.saved();
        assert_eq!(
            saved.picture, None,
            "the file no longer claims the old picture is what the flash holds"
        );
        assert_eq!(saved.attempts_ms.len(), 2, "and both attempts are on the disk");
        // The next start: the hash is unknown, so it writes all seven pages of the still it is
        // handed, and no mode 13 goes out over a picture that is half of one frame and half of
        // another.
        let (mut b, s) = rig_stored(true, FakeStore::with(saved));
        let t0 = Instant::now();
        b.open_and_init().expect("connect");
        hold(&mut b, &second, 0, 10_000, t0);
        assert_eq!(mode_count(&s.lock().unwrap()), 0, "no mode 13 over a torn picture");
        hold(&mut b, &second, 10_000, 16_000, t0);
        let g = s.lock().unwrap();
        assert_eq!(userpic_count(&g), PER_KEY_PAGES, "all seven pages again, within the gap");
        assert_eq!(mode_count(&g), 1, "and mode 13 only once they are in");
        assert_eq!(g.picture.complete, 1);
    }

    #[test]
    fn a_still_the_flash_already_holds_is_shown_again_without_a_write() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 4700, t0);
        assert_eq!(s.lock().unwrap().picture.complete, 1, "the still uploaded");
        // The frame moves for one write and comes back: the flash still holds it.
        a.write_frame_at(&shifted_frame(60), at(t0, 4700)).expect("a moving frame");
        hold(&mut a, &frame, 4800, 13000, t0);
        let g = s.lock().unwrap();
        // The one write of the picture, and the mode report that showed it the second time.
        assert_eq!(upload_count(&g), 1, "the picture in the flash was not written again");
        assert_eq!(userpic_count(&g), PER_KEY_PAGES, "seven pages, once");
        assert_eq!(mode_count(&g), 2, "light mode 13 showed it again");
        assert_eq!(g.picture.mode, Some(13));
    }

    #[test]
    fn a_still_window_that_keeps_losing_its_picture_waits_longer() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let first = distinct_frame();
        hold(&mut a, &first, 0, 4700, t0);
        assert_eq!(s.lock().unwrap().picture.mode, Some(13), "the first still shows");
        // The effect moves away 100 ms after the picture appeared: the window doubles to 4 s.
        let mut step = 0u32;
        let mut ms = 4700;
        while ms < 12500 {
            a.write_frame_at(&shifted_frame((10 + step) as u8), at(t0, ms)).expect("a moving frame");
            step += 1;
            ms += 500;
        }
        // A still from 12.5 s: two seconds is no longer enough, four is.
        let second = shifted_frame(200);
        hold(&mut a, &second, 12500, 16000, t0);
        assert_eq!(upload_count(&s.lock().unwrap()), 1, "two seconds is not enough any more");
        hold(&mut a, &second, 16000, 17000, t0);
        assert_eq!(upload_count(&s.lock().unwrap()), 2, "four seconds is");
    }

    #[test]
    fn a_picture_that_stayed_a_minute_puts_the_window_back_to_two_seconds() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 4700, t0);
        // Away and back: the window doubles, then the picture shows again and stays.
        a.write_frame_at(&shifted_frame(60), at(t0, 4700)).expect("a moving frame");
        hold(&mut a, &frame, 4800, 80000, t0);
        assert_eq!(s.lock().unwrap().picture.mode, Some(13), "the picture shows again");
        // It stayed well past a minute, so the next still is back to two seconds.
        a.write_frame_at(&shifted_frame(120), at(t0, 80000)).expect("a moving frame");
        let next = shifted_frame(200);
        hold(&mut a, &next, 80500, 84000, t0);
        assert_eq!(upload_count(&s.lock().unwrap()), 2, "two seconds is enough again");
    }

    // ---- #312 review: a resume (S2)

    #[test]
    fn a_resume_with_the_picture_in_flash_shows_it_again_without_uploading() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 4700, t0);
        assert_eq!(s.lock().unwrap().picture.complete, 1, "the still uploaded");
        // The machine sleeps and wakes with the frame where it was.
        crate::note_resume();
        a.write_frame_at(&frame, at(t0, 5000)).expect("the frame after the resume");
        {
            let g = s.lock().unwrap();
            assert_eq!(upload_count(&g), 1, "the picture in the flash was not written again");
            assert_eq!(mode_count(&g), 2, "light mode 13 showed it again");
            assert_eq!(g.picture.mode, Some(13));
        }
        // The frame moved while the machine woke: the colour takes the board, still no write.
        let moved = shifted_frame(60);
        a.write_frame_at(&moved, at(t0, 5100)).expect("a moving frame");
        let g = s.lock().unwrap();
        let n = g.sent.len();
        assert_eq!(g.sent[n - 2].as_slice(), direct_mode_report(), "direct mode first");
        assert_eq!(g.sent[n - 1].as_slice(), color_report(frame_color(&moved)), "then the colour");
        assert_eq!(upload_count(&g), 1, "and still no write");
    }

    // ---- #312 review pass 2: a cut-off upload (S3, and B2's "an upload finishes")

    #[tokio::test]
    async fn an_upload_cut_off_at_page_three_is_never_shown_and_is_written_again() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.connect().await.expect("connect");
        let first = distinct_frame();
        hold(&mut a, &first, 0, 4700, t0);
        assert_eq!(s.lock().unwrap().picture.complete, 1, "the first picture is up");
        // Another still starts at 12 s; four of its pages go out before the keyboard goes away,
        // so the flash holds new pages over the picture that was there.
        let second = shifted_frame(60);
        hold(&mut a, &second, 4700, 12_400, t0);
        a.disconnect().await.expect("the keyboard goes");
        {
            let g = s.lock().unwrap();
            assert_eq!(userpic_count(&g), PER_KEY_PAGES + 4, "pages 0 to 3 of the second landed");
            assert_eq!(mode_count(&g), 1, "a torn picture is never shown");
        }
        a.connect().await.expect("the keyboard comes back");
        // The first still comes back. The flash holds half of another picture, so its seven
        // pages have to go again: light mode 13 would show a torn picture.
        hold(&mut a, &first, 12_500, 26_000, t0);
        let g = s.lock().unwrap();
        assert_eq!(userpic_count(&g), PER_KEY_PAGES + 4 + PER_KEY_PAGES, "all seven pages again");
        assert_eq!(g.picture.complete, 2, "and the first picture is whole on the board again");
        assert_eq!(g.picture.keys(), first);
        assert_eq!(mode_count(&g), 2, "light mode 13 only ever for a whole picture");
    }

    #[test]
    fn a_frame_that_moves_during_an_upload_does_not_stop_it() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        // The still crosses two seconds, then the frame moves before the pages are all out.
        hold(&mut a, &frame, 0, 2100, t0);
        assert_eq!(userpic_count(&s.lock().unwrap()), 1, "page 0 went out");
        a.write_frame_at(&shifted_frame(60), at(t0, 2150)).expect("a moving frame");
        hold(&mut a, &shifted_frame(60), 2300, 6000, t0);
        let g = s.lock().unwrap();
        // The picture was finished and shown, then the moving frame took the board back.
        assert_eq!(g.picture.complete, 1, "the whole picture was written");
        assert_eq!(userpic_count(&g), PER_KEY_PAGES, "seven pages, none dropped");
        assert_eq!(mode_count(&g), 1, "and light mode 13 showed it");
        assert_eq!(g.picture.mode, Some(21), "before the colour took over");
    }

    // ---- #312 review: the look during an upload (S4)

    #[test]
    fn the_whole_board_colour_keeps_streaming_until_the_picture_shows() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 2100, t0);
        assert_eq!(userpic_count(&s.lock().unwrap()), 1, "page 0 went out at two seconds");
        let during = color_count(&s.lock().unwrap());
        // The pages go out over the next 2.5 s, and the colour keeps streaming meanwhile.
        hold(&mut a, &frame, 2100, 4500, t0);
        assert_eq!(mode_count(&s.lock().unwrap()), 0, "the picture is not shown yet");
        let more = color_count(&s.lock().unwrap());
        assert!(more > during, "the whole-board colour kept streaming: {during} to {more}");
        // Light mode 13 goes out at 4.6 s, and the board is the picture's from then.
        hold(&mut a, &frame, 4600, 6000, t0);
        assert_eq!(mode_count(&s.lock().unwrap()), 1, "the picture shows");
        assert_eq!(color_count(&s.lock().unwrap()), more, "and the colour stops");
    }

    // ---- #312 review: nits

    #[test]
    fn a_one_step_drift_is_the_same_still_and_three_steps_is_a_new_one() {
        let frame = grey_frame(100);
        assert!(!frames_differ(&frame, &grey_frame(101)), "one step is the same still");
        assert!(frames_differ(&frame, &grey_frame(103)), "three steps is a new frame");
        assert!(!frames_differ(&frame, &grey_frame(99)), "and one step down is still one step");
        assert!(frames_differ(&frame, &vec![Rgb8::new(100, 100, 100); PER_KEY_SLOTS - 1]), "a length change");
    }

    #[test]
    fn a_three_step_drift_starts_the_still_window_again() {
        let _serial = serial();
        // A one-step drift keeps the still going: it crosses two seconds at 2 s.
        let (mut a, s1) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        hold(&mut a, &grey_frame(100), 0, 1900, t0);
        a.write_frame_at(&grey_frame(101), at(t0, 2000)).expect("a drifted frame");
        assert_eq!(upload_count(&s1.lock().unwrap()), 1, "one step is the same still");
        // Three steps is a new still, and its window starts over.
        let (mut b, s2) = rig(true);
        let t0 = Instant::now();
        b.open_and_init().expect("connect");
        hold(&mut b, &grey_frame(100), 0, 1900, t0);
        b.write_frame_at(&grey_frame(103), at(t0, 1900)).expect("a changed frame");
        b.write_frame_at(&grey_frame(103), at(t0, 2000)).expect("a still 0.1 s along");
        assert_eq!(upload_count(&s2.lock().unwrap()), 0, "three steps is a new still");
        hold(&mut b, &grey_frame(103), 2100, 3900, t0);
        b.write_frame_at(&grey_frame(103), at(t0, 3900)).expect("two seconds of the new still");
        assert_eq!(upload_count(&s2.lock().unwrap()), 1, "and it uploads at two seconds");
    }

    #[test]
    fn a_refusal_on_a_later_page_falls_back_to_one_colour() {
        let _serial = serial();
        let logs = crate::test_logs::LogBuf::default();
        let _guard = logs.install();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 2400, t0);
        assert_eq!(userpic_count(&s.lock().unwrap()), 4, "pages 0 to 3 went out");
        // The keyboard refuses page 4, half way through the picture.
        s.lock().unwrap().fail_next_send = true;
        hold(&mut a, &frame, 2400, 2600, t0);
        let g = s.lock().unwrap();
        assert_eq!(g.picture.complete, 0, "no whole picture arrived");
        assert_eq!(mode_count(&g), 0, "light mode 13 never went out");
        // The board never left direct mode, so no mode report goes out either: only the colour.
        assert_eq!(g.picture.mode, Some(21), "the board is still in direct mode");
        assert_eq!(g.sent.last().unwrap().as_slice(), color_report(frame_color(&frame)), "the colour");
        assert_eq!(direct_count(&g), 1, "the one direct report was the connection's");
        drop(g);
        assert!(a.is_connected(), "a refused page does not cost the device");
        let text = logs.text();
        assert_eq!(text.matches("per-key picture").count(), 1, "the refusal is logged once: {text}");
        // And the torn picture is written out in full by the next still.
        hold(&mut a, &frame, 2600, 15000, t0);
        assert_eq!(userpic_count(&s.lock().unwrap()), 4 + PER_KEY_PAGES, "seven pages again");
    }

    // ---- #312 review passes 3 and 4: every mode report is bounded (S1, B-1)

    /// The target for mode reports in an hour: the picture entries (12), the reports that leave
    /// a picture (12) and the reconnect directs (bounded by the reopen backoff) must stay under
    /// this (#312 review pass 4, B-1).
    const MODE_REPORTS_TARGET: usize = 40;

    /// Mode reports the keyboard sent: direct mode and light mode 13 together.
    fn mode_reports(s: &Shared) -> usize {
        direct_count(s) + mode_count(s)
    }

    #[test]
    fn a_dim_breathing_effect_spends_a_few_mode_reports_an_hour() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        simulate(&mut a, t0, HOUR_FRAMES, |t| breathing_frame(t, 0.1, 0.05));
        let g = s.lock().unwrap();
        // One entry into 13, one report leaving it, and the connection's own: 3.
        assert_eq!(mode_reports(&g), 3, "{} mode reports in an hour", mode_reports(&g));
        assert_eq!(mode_count(&g), 1, "one picture in the hour");
        assert!(color_count(&g) > 0, "and the colour streamed all hour");
    }

    #[test]
    fn a_keyboard_that_keeps_dropping_stays_under_the_mode_target() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        let frame = distinct_frame();
        // The composite's own policy decides when an open may be tried, and each connection
        // lasts five seconds before it drops (#312 review pass 3, S1c).
        let mut policy = RetryPolicy::new();
        let mut ms = 0u64;
        while ms < 3_600_000 {
            if !policy.may_open(at(t0, ms)) {
                ms += 100;
                continue;
            }
            a.open_and_init().expect("the keyboard came back");
            policy.connected(at(t0, ms));
            hold(&mut a, &frame, ms, ms + 5000, t0);
            policy.dropped(at(t0, ms + 5000), at(t0, ms));
            ms += 5000;
        }
        let g = s.lock().unwrap();
        // Sixteen opens at the backoff's pace, twelve picture entries (the cap), and no leaves
        // (the device goes instead of the frame moving): 28.
        assert!(
            mode_reports(&g) <= MODE_REPORTS_TARGET,
            "{} mode reports in an hour of dropping",
            mode_reports(&g)
        );
        assert!(mode_count(&g) <= MODES_13_PER_HOUR_MAX, "the pictures stay inside their cap");
        assert!(policy.delay() > RETRY, "and the wait grew: {:?}", policy.delay());
    }

    #[test]
    fn a_resume_every_three_seconds_sets_the_mode_on_every_wake() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        let mut ms = 0u64;
        while ms < 3_600_000 {
            // A wake, with the engine streaming across it.
            crate::note_resume();
            let end = ms + 3000;
            while ms < end {
                a.write_frame_at(&frame, at(t0, ms)).expect("a frame");
                ms += 100;
            }
        }
        let g = s.lock().unwrap();
        // Every wake sets the mode again (the board may have lost it in any sleep), so the count
        // is bounded only by the OS's event rate: here 1,200 wakes, minus the 12 a picture takes,
        // plus the connection's own report.
        assert_eq!(direct_count(&g), 1_189, "one direct report per wake");
        assert_eq!(mode_count(&g), MODES_13_PER_HOUR_MAX, "and the pictures stay inside their cap");
    }

    #[test]
    fn a_mode_report_that_repeats_the_board_is_not_sent() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 4700, t0);
        assert_eq!(mode_count(&s.lock().unwrap()), 1, "the picture went up");
        // The same still arrives again while the picture shows: no report, and no colour.
        let before = s.lock().unwrap().sent.len();
        hold(&mut a, &frame, 4700, 7000, t0);
        assert_eq!(s.lock().unwrap().sent.len(), before, "nothing repeats while it holds");
        // A picture rebuilt from the same still is shown by the mode it is already in.
        a.write_frame_at(&shifted_frame(60), at(t0, 7000)).expect("a moving frame");
        hold(&mut a, &frame, 7100, 12_500, t0);
        let g = s.lock().unwrap();
        assert_eq!(g.picture.mode, Some(13), "the picture is back");
        assert_eq!(mode_count(&g), 2, "one entry for the first picture, one for this one");
        assert_eq!(direct_count(&g), 2, "and one direct report in between");
    }

    #[test]
    fn no_upload_while_the_board_is_or_may_be_showing_a_picture() {
        let _serial = serial();
        let (mut a, _) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        // Nothing has been attempted, so only the mode decides.
        a.sent_mode = Some(MODE_USER_PICTURE);
        assert!(!a.upload_allowed(at(t0, 120_000)), "the board shows a picture");
        a.sent_mode = None;
        assert!(!a.upload_allowed(at(t0, 120_000)), "a resume has not set the mode yet");
        a.sent_mode = Some(MODE_DIRECT);
        assert!(a.upload_allowed(at(t0, 120_000)), "direct mode is confirmed, so a still may go");
    }

    #[test]
    fn the_picture_budget_frees_a_slot_when_the_oldest_entry_ages_out() {
        let (mut a, _) = rig(true);
        let t0 = Instant::now();
        for i in 0..MODES_13_PER_HOUR_MAX as u64 {
            assert!(a.may_enter_picture(at(t0, i * 1000)), "entry {i}");
        }
        assert!(!a.may_enter_picture(at(t0, 11_000)), "the hour is full");
        // One second short of an hour after the oldest entry: still full.
        assert!(!a.may_enter_picture(at(t0, 3_599_000)), "full one second short of the hour");
        // Exactly an hour after the oldest: that slot is free, and only that one.
        assert!(a.may_enter_picture(at(t0, 3_600_000)), "the oldest has aged out");
        assert!(!a.may_enter_picture(at(t0, 3_600_500)), "and the next one is still inside");
    }

    #[test]
    fn a_full_picture_budget_never_keeps_a_shown_picture_on_the_board() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 4700, t0);
        assert_eq!(s.lock().unwrap().picture.mode, Some(13), "a picture is up");
        // The reviewer's sequence: the budget fills while the picture shows.
        for i in 0..(MODES_13_PER_HOUR_MAX as u64 - 1) {
            assert!(a.may_enter_picture(at(t0, 4700 + i)));
        }
        assert!(!a.may_enter_picture(at(t0, 4700)), "and the hour's entries are spent");
        // The effect moves: the board leaves light mode 13 at the first moving frame.
        a.write_frame_at(&shifted_frame(60), at(t0, 4800)).expect("the first moving frame");
        {
            let g = s.lock().unwrap();
            assert_eq!(g.picture.mode, Some(21), "the board leaves the picture at once");
            assert_eq!(g.sent.last().unwrap()[1], 0x0E, "the colour follows it");
        }
        // And it stays out: the effect keeps moving, and the hour has no entries left.
        hold(&mut a, &shifted_frame(60), 4900, 24_900, t0);
        let g = s.lock().unwrap();
        assert_eq!(g.picture.mode, Some(21), "and never comes back to a stale picture");
        assert_eq!(mode_count(&g), 1, "one entry all hour");
        assert_eq!(direct_count(&g), 2, "the connection's report and the one that left");
        assert_eq!(g.sent.last().unwrap()[1], 0x0E, "the colour streams");
    }

    #[test]
    fn a_second_wake_after_the_board_lost_its_mode_still_sets_it() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        // The first wake, a second after the connection: its report goes out.
        crate::note_resume();
        a.write_frame_at(&frame, at(t0, 1000)).expect("a frame after the wake");
        assert_eq!(direct_count(&s.lock().unwrap()), 2, "the connect's report and the wake's");
        // The sleep drops the board out of direct mode, and the machine wakes again a minute
        // later: nothing may be assumed about the board's mode.
        s.lock().unwrap().picture.mode = None;
        crate::note_resume();
        a.write_frame_at(&frame, at(t0, 60_000)).expect("a frame after the second wake");
        let g = s.lock().unwrap();
        assert_eq!(direct_count(&g), 3, "the second wake sets the mode again");
        assert_eq!(g.picture.mode, Some(21), "and the board is in direct mode");
        assert_eq!(g.sent.last().unwrap()[1], 0x0E, "the colour follows it");
    }

    #[test]
    fn a_picture_report_that_lands_and_errors_is_undone_by_direct_mode() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        // The picture's pages go out; the mode report that shows it lands on the board but the
        // send reports an error (a write that timed out after it was taken), and so does the
        // adapter's retry in the same frame.
        hold(&mut a, &frame, 0, 2100, t0);
        s.lock().unwrap().refuse_picture_modes = 3;
        hold(&mut a, &frame, 2100, 4700, t0);
        // Every report the adapter sent landed, so the board is showing the picture; nothing may
        // assume it is in direct mode, and the direct report goes out in that same frame.
        let g = s.lock().unwrap();
        assert_eq!(g.picture.mode, Some(21), "the board is back in direct mode in the frame that failed");
        assert_eq!(g.sent.last().unwrap()[1], 0x0E, "and the colour is streaming");
        drop(g);
        // A moving frame keeps it there.
        a.write_frame_at(&shifted_frame(60), at(t0, 4800)).expect("a moving frame");
        let g = s.lock().unwrap();
        assert_eq!(g.picture.mode, Some(21), "and it stays in direct mode");
        assert_eq!(g.sent.last().unwrap()[1], 0x0E, "with the colour");
    }

    #[test]
    fn a_reconnect_with_a_full_picture_budget_still_sends_direct() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 4700, t0);
        for i in 0..(MODES_13_PER_HOUR_MAX as u64 - 1) {
            assert!(a.may_enter_picture(at(t0, 4700 + i)));
        }
        assert!(!a.may_enter_picture(at(t0, 4700)), "the hour's entries are spent");
        // The keyboard comes back and must be put into direct mode, budget or no budget.
        a.write_frame_at(&frame, at(t0, 5000)).expect("a frame");
        a.open_and_init().expect("the keyboard came back");
        let g = s.lock().unwrap();
        assert_eq!(direct_count(&g), 2, "the connection's reports, never refused");
        drop(g);
        assert_eq!(a.sent_mode, Some(MODE_DIRECT), "and the board is in direct mode");
        // With the mode confirmed, a still may upload again from the next frame.
        hold(&mut a, &shifted_frame(90), 5100, 6000, t0);
        assert!(a.attempts.len() <= 2, "the reconnect did not block the picture caps");
    }

    #[test]
    fn the_picture_mode_entries_survive_a_restart() {
        let _serial = serial();
        let frame = distinct_frame();
        let store = FakeStore::with(StoredStills::default());
        {
            let (mut a, _) = rig_stored(true, store.clone());
            let t0 = Instant::now();
            a.open_and_init().expect("connect");
            // Twelve entries, a minute apart, as twelve shows would have been.
            for i in 0..MODES_13_PER_HOUR_MAX as u64 {
                assert!(a.may_enter_picture(at(t0, i * 60_000)), "entry {i}");
            }
        }
        let saved = store.saved();
        assert_eq!(saved.modes_13_ms.len(), MODES_13_PER_HOUR_MAX, "the entries are on the disk");
        // A restart inside the hour: no thirteenth entry, so no picture is shown.
        let (mut b, s) = rig_stored(true, FakeStore::with(saved));
        let t0 = Instant::now();
        b.open_and_init().expect("connect");
        hold(&mut b, &frame, 0, 20_000, t0);
        let g = s.lock().unwrap();
        assert_eq!(mode_count(&g), 0, "the hour's pictures stay spent across the restart");
        assert_eq!(g.picture.mode, Some(21), "so the board keeps the colour");
        assert!(color_count(&g) > 0);
    }

    #[test]
    fn an_entry_that_cannot_be_saved_does_not_enter_the_picture_mode() {
        let _serial = serial();
        let store = FakeStore::read_only(StoredStills::default());
        let (mut a, _) = rig_stored(true, store.clone());
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        assert!(!a.may_enter_picture(at(t0, 0)), "an unsaved entry must not be spent");
        assert!(a.mode_13s.is_empty(), "the stamp is taken back");
        assert!(store.saved().modes_13_ms.is_empty(), "nothing reached the disk");
        assert!(!a.may_enter_picture(at(t0, 1000)), "a store that still cannot be written refuses again");
        assert!(a.mode_13s.is_empty(), "the stamp is still taken back");
    }

    #[test]
    fn an_entry_comes_back_once_the_save_works_again() {
        let _serial = serial();
        let store = FakeStore::with(StoredStills::default());
        *store.save_fails.lock().unwrap() = true;
        let (mut a, _) = rig_stored(true, store.clone());
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        assert!(!a.may_enter_picture(at(t0, 0)), "the unsaved entry is refused");
        let saves = store.saves();
        assert!(!a.may_enter_picture(at(t0, 500)), "and within the second no save is retried");
        assert_eq!(store.saves(), saves, "a dead disk is not hammered");
        // The disk works again; a second later the save is tried and the entry stands.
        *store.save_fails.lock().unwrap() = false;
        assert!(a.may_enter_picture(at(t0, 1000)), "the picture comes back");
        assert_eq!(store.saved().modes_13_ms.len(), 1, "the entry is on the disk");
    }

    #[test]
    fn the_retry_wait_doubles_while_the_keyboard_keeps_dropping() {
        let t0 = Instant::now();
        let mut policy = RetryPolicy::new();
        assert_eq!(policy.delay(), RETRY, "the first wait");
        assert!(policy.may_open(t0), "the first open needs no wait");
        let mut at = t0;
        let mut seen = Vec::new();
        for _ in 0..8 {
            policy.connected(at);
            let opened = at;
            at += Duration::from_secs(5); // up for five seconds, then it drops
            policy.dropped(at, opened);
            seen.push(policy.delay());
            assert!(!policy.may_open(at), "no open right after a drop");
            at += policy.delay();
            assert!(policy.may_open(at), "and open again once the wait is over");
        }
        let expected: Vec<Duration> = [10u64, 20, 40, 80, 160, 300, 300, 300]
            .into_iter()
            .map(Duration::from_secs)
            .collect();
        assert_eq!(seen, expected, "5 s, doubling to the five-minute ceiling");
        // A keyboard that stays up for five minutes starts again from the short wait.
        policy.connected(at);
        let opened = at;
        at += SETTLED;
        policy.dropped(at, opened);
        assert_eq!(policy.delay(), RETRY, "a settled keyboard is not punished");
    }

    #[test]
    fn an_empty_object_in_the_file_spends_the_day() {
        let _serial = serial();
        let dir = std::env::temp_dir().join(format!("canvas-rgb-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the folder is created");
        let path = dir.join("royuan-stills.json");
        std::fs::write(&path, b"{}").expect("the empty object is written");
        let shared = Arc::new(Mutex::new(Shared { present: true, ..Default::default() }));
        let mut a = RoyuanAdapter::with_store(
            Box::new(FakeOpener(shared.clone())),
            Box::new(FileStillStore::new(&path)),
        );
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        simulate(&mut a, t0, 6000, |_| frame.clone());
        assert_eq!(
            upload_count(&shared.lock().unwrap()),
            0,
            "a file without its fields is broken, so no uploads for a day"
        );
        simulate(&mut a, at(t0, 600_000), 4000, |_| frame.clone());
        assert_eq!(upload_count(&shared.lock().unwrap()), 0, "and it is still the same day");
        simulate(&mut a, at(t0, 86_400_000), 4000, |_| frame.clone());
        assert_eq!(upload_count(&shared.lock().unwrap()), 1, "one still the day after");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ending_a_shown_picture_for_a_diagnostic_sends_direct_mode_first() {
        let _serial = serial();
        let (mut a, s) = rig(true);
        let t0 = Instant::now();
        a.open_and_init().expect("connect");
        let frame = distinct_frame();
        hold(&mut a, &frame, 0, 4700, t0);
        assert_eq!(s.lock().unwrap().picture.mode, Some(13), "the picture shows");
        // Identify: one white colour. In light mode 13 a colour is not shown, so the direct-mode
        // report has to go first.
        a.write_at(Rgb8::WHITE, at(t0, 4800)).expect("a diagnostic colour");
        let g = s.lock().unwrap();
        let n = g.sent.len();
        assert_eq!(g.sent[n - 2].as_slice(), direct_mode_report(), "direct mode first");
        assert_eq!(g.sent[n - 1].as_slice(), color_report(Rgb8::WHITE), "then the colour");
        assert_eq!(g.picture.mode, Some(21), "the board is back in direct mode");
    }

    // ---- #10: live per-key frames (0x0F)

    fn sync_count(s: &Shared) -> usize {
        s.sent.iter().filter(|r| r[1] == SYNC_COLOR).count()
    }

    /// A zone frame with a distinct colour in every lamp.
    fn lamp_frame() -> Vec<Rgb8> {
        (0..LIVE_SLOTS).map(|i| Rgb8::new(i as u8, 255 - i as u8, (i as u8).wrapping_mul(2))).collect()
    }

    /// Connects `a` and returns the clock's start.
    async fn live_up(a: &mut RoyuanAdapter) -> Instant {
        a.connect().await.unwrap();
        Instant::now()
    }

    #[test]
    fn a_live_frame_is_seven_exact_reports_for_a_known_frame() {
        // Slot 0 (1, 2, 3), slot 9 red, slot 125 (7, 8, 9), the rest black.
        let mut frame = vec![Rgb8::BLACK; LIVE_SLOTS];
        frame[0] = Rgb8::new(1, 2, 3);
        frame[9] = Rgb8::new(255, 0, 0);
        frame[125] = Rgb8::new(7, 8, 9);
        let reports = sync_color_reports(&frame);
        assert_eq!(reports.len(), 7);
        for (page, r) in reports.iter().enumerate() {
            assert_eq!(r.len(), 65, "page {page}");
            let last = u8::from(page == 6);
            // 255 - (0x0F + 0x01 + page + 0x38 + last): 0xB7 on page 0, one less a page, and
            // page 6 also carries the last flag.
            let ck = 0xB7 - page as u8 - last;
            assert_eq!(
                &r[..9],
                &[0x00, 0x0F, 0x01, page as u8, 56, last, 0x00, 0x00, ck],
                "page {page}: the length byte is 56 on every page"
            );
        }
        assert_eq!(reports[6][8], 0xB0, "page 6 checksum, last flag included");
        // Slot 0 is the first three data bytes; slot 9 is data bytes 27..30 of page 0.
        assert_eq!(&reports[0][9..12], &[1, 2, 3]);
        assert_eq!(&reports[0][9 + 27..9 + 30], &[255, 0, 0]);
        // Slot 125 is bytes 375..378, page 6 (bytes 336..392), offset 39.
        assert_eq!(&reports[6][9 + 39..9 + 42], &[7, 8, 9]);
        // Page 6 carries 42 colour bytes and 14 of padding, and nothing else is lit.
        assert!(reports[6][9 + 42..].iter().all(|b| *b == 0));
        let lit: usize = reports.iter().flat_map(|r| r[9..].iter()).filter(|b| **b != 0).count();
        assert_eq!(lit, 3 + 1 + 3, "only the three painted lamps carry bytes");
    }

    #[test]
    fn a_live_frame_pads_a_short_frame_and_drops_extra_colours() {
        let short = sync_color_reports(&[Rgb8::new(4, 5, 6)]);
        assert_eq!(&short[0][9..13], &[4, 5, 6, 0]);
        let exact = lamp_frame();
        let mut long = exact.clone();
        long.extend([Rgb8::new(200, 100, 50); 10]);
        assert_eq!(sync_color_reports(&long), sync_color_reports(&exact), "past slot 125 changes no byte");
    }

    #[test]
    fn the_fake_refuses_a_bad_live_report() {
        let (_, shared) = rig_live(true);
        let mut dev = open_fake(&shared);
        let good = sync_color_reports(&lamp_frame());
        let mut bad_sum = good[0];
        bad_sum[8] ^= 1;
        assert_eq!(dev.send_feature(&bad_sum).unwrap_err(), "bad checksum");
        let mut short_len = good[6];
        short_len[4] = 42;
        short_len[8] = complement(short_len[1..8].iter().map(|b| u32::from(*b)).sum());
        assert!(dev.send_feature(&short_len).unwrap_err().starts_with("bad live header"));
        let mut early_last = good[2];
        early_last[5] = 1;
        early_last[8] = complement(early_last[1..8].iter().map(|b| u32::from(*b)).sum());
        assert!(dev.send_feature(&early_last).unwrap_err().starts_with("bad live header"));
        assert_eq!(shared.lock().unwrap().screen.complete, 0);
        for r in good {
            dev.send_feature(&r).unwrap();
        }
        let g = shared.lock().unwrap();
        assert_eq!(g.screen.complete, 1);
        assert_eq!(g.screen.keys(), lamp_frame());
    }

    #[test]
    fn a_zone_frame_becomes_the_picture_by_cell() {
        let frame = lamp_frame();
        let picture = zone_to_picture(&frame);
        assert_eq!(picture.len(), PER_KEY_SLOTS);
        // The bottom-left lamp (slot 0) is the picture's slot 5; the top-left (slot 5) is slot 0.
        assert_eq!(picture[5], frame[0]);
        assert_eq!(picture[0], frame[5]);
        assert_eq!(picture[11], frame[6]);
        assert_eq!(picture[120], frame[125]);
        assert_eq!(&picture[126..], &[Rgb8::BLACK, Rgb8::BLACK], "the slots past the grid are black");
        let mut long = frame.clone();
        long.extend([Rgb8::WHITE; 4]);
        assert_eq!(zone_to_picture(&long), picture, "colours past the grid are dropped");
        assert_eq!(zone_to_picture(&[]), vec![Rgb8::BLACK; PER_KEY_SLOTS]);
    }

    #[tokio::test]
    async fn live_frames_land_column_major_from_the_bottom_row() {
        let _serial = serial();
        let (mut a, s) = rig_live(true);
        let t0 = live_up(&mut a).await;
        assert!(a.live_active(), "live is on with the variable set");
        // The engine's job: each matrix cell's colour goes to the LED the map names.
        let map = key_map();
        let mut frame = vec![Rgb8::BLACK; LIVE_SLOTS];
        for row in 0..KEY_ROWS {
            for col in 0..KEY_COLS {
                let led = map[row * KEY_COLS + col].unwrap() as usize;
                frame[led] = Rgb8::new(row as u8 * 40 + 1, col as u8 * 10 + 1, 9);
            }
        }
        a.write_frame_at(&frame, t0).unwrap();
        let g = s.lock().unwrap();
        assert_eq!(g.screen.complete, 1);
        let screen = g.screen.keys();
        for row in 0..KEY_ROWS {
            for col in 0..KEY_COLS {
                // Slot = column * 6 + (5 - row): up each column, the bottom row first.
                assert_eq!(
                    screen[col * 6 + (5 - row)],
                    Rgb8::new(row as u8 * 40 + 1, col as u8 * 10 + 1, 9),
                    "row {row}, column {col}"
                );
            }
        }
        // The bottom-left cell is slot 0 and the top-left cell is slot 5.
        assert_eq!(screen[0], Rgb8::new(5 * 40 + 1, 1, 9));
        assert_eq!(screen[5], Rgb8::new(1, 1, 9));
    }

    #[tokio::test]
    async fn while_live_is_on_no_picture_and_no_whole_board_colour_goes_out() {
        let _serial = serial();
        let (mut a, s) = rig_live(true);
        let t0 = live_up(&mut a).await;
        // A still for 12 s (the stills path would upload at 2 s), then a moving frame for 6 s
        // (the whole-board path would stream 0x0E).
        let still = lamp_frame();
        for ms in (0..12_000).step_by(50) {
            a.write_frame_at(&still, at(t0, ms)).unwrap();
        }
        for step in 0..60u32 {
            let moving: Vec<Rgb8> = (0..LIVE_SLOTS)
                .map(|i| Rgb8::new(((i as u32 + step * 17) & 0xFF) as u8, (step * 3) as u8, 5))
                .collect();
            a.write_frame_at(&moving, at(t0, 12_000 + 100 * u64::from(step))).unwrap();
        }
        let g = s.lock().unwrap();
        assert_eq!(userpic_count(&g), 0, "no SET_USERPIC page while live works");
        assert_eq!(g.picture.complete, 0, "no stored picture");
        assert_eq!(mode_count(&g), 0, "the board never entered light mode 13");
        assert_eq!(color_count(&g), 0, "no whole-board 0x0E colour");
        assert_eq!(direct_count(&g), 1, "direct mode went out once, on connect");
        assert!(g.screen.complete > 60, "frames streamed: {}", g.screen.complete);
        assert_eq!(sync_count(&g), g.screen.complete as usize * LIVE_PAGES, "whole frames only");
    }

    #[tokio::test]
    async fn live_off_keeps_the_old_paths() {
        let _serial = serial();
        let (mut a, s) = rig_live(true);
        a.set_live(false);
        let id = device_id();
        a.connect().await.unwrap();
        a.write_frame(&id, &lamp_frame()).await.unwrap();
        let g = s.lock().unwrap();
        assert_eq!(sync_count(&g), 0, "no 0x0F report with live off");
        assert_eq!(color_count(&g), 1, "the whole-board colour instead");
        assert_eq!(g.sent.last().unwrap(), &color_report(frame_color(&lamp_frame())).to_vec());
    }

    #[tokio::test]
    async fn an_identical_frame_is_skipped_and_resent_at_the_keepalive() {
        let _serial = serial();
        let (mut a, s) = rig_live(true);
        let t0 = live_up(&mut a).await;
        let frame = lamp_frame();
        let frames = |s: &Arc<Mutex<Shared>>| s.lock().unwrap().screen.complete;
        a.write_frame_at(&frame, t0).unwrap();
        assert_eq!(frames(&s), 1, "the first frame goes out");
        // The same frame at every step up to the keepalive: skipped.
        for ms in [10, 33, 50, 99] {
            a.write_frame_at(&frame, at(t0, ms)).unwrap();
        }
        assert_eq!(frames(&s), 1, "an identical frame inside the keepalive is not sent");
        // At the keepalive the picture is sent again, so a still picture stays lit.
        a.write_frame_at(&frame, at(t0, LIVE_KEEPALIVE.as_millis() as u64)).unwrap();
        assert_eq!(frames(&s), 2, "resent at the keepalive");
        a.write_frame_at(&frame, at(t0, 199)).unwrap();
        assert_eq!(frames(&s), 2);
        a.write_frame_at(&frame, at(t0, 200)).unwrap();
        assert_eq!(frames(&s), 3, "and again a keepalive later");
        let g = s.lock().unwrap();
        assert_eq!(g.screen.keys(), frame, "the board shows the frame");
        assert_eq!(sync_count(&g), 3 * LIVE_PAGES);
    }

    #[tokio::test]
    async fn a_changed_frame_goes_out_at_the_frame_interval_and_not_sooner() {
        let _serial = serial();
        let (mut a, s) = rig_live(true);
        let t0 = live_up(&mut a).await;
        let first = lamp_frame();
        let second = shifted_frame(40);
        let third = shifted_frame(80);
        let frames = |s: &Arc<Mutex<Shared>>| s.lock().unwrap().screen.complete;
        a.write_frame_at(&first, t0).unwrap();
        // A change 10 ms after a send is paced out; the engine's next frame carries it.
        a.write_frame_at(&second[..LIVE_SLOTS], at(t0, 10)).unwrap();
        assert_eq!(frames(&s), 1, "a frame inside the interval is dropped");
        let interval = LIVE_FRAME_INTERVAL.as_millis() as u64;
        a.write_frame_at(&second[..LIVE_SLOTS], at(t0, interval - 1)).unwrap();
        assert_eq!(frames(&s), 1);
        a.write_frame_at(&second[..LIVE_SLOTS], at(t0, interval)).unwrap();
        assert_eq!(frames(&s), 2, "the changed frame goes out at the interval, before the keepalive");
        assert_eq!(s.lock().unwrap().screen.keys(), second[..LIVE_SLOTS].to_vec());
        a.write_frame_at(&third[..LIVE_SLOTS], at(t0, 2 * interval)).unwrap();
        assert_eq!(frames(&s), 3);
        assert_eq!(s.lock().unwrap().screen.keys(), third[..LIVE_SLOTS].to_vec());
    }

    #[tokio::test]
    async fn a_refused_live_report_falls_back_to_the_whole_board_colour_and_stills() {
        let _serial = serial();
        let logs = crate::test_logs::LogBuf::default();
        let _guard = logs.install();
        let (mut a, s) = rig_live(true);
        let t0 = live_up(&mut a).await;
        s.lock().unwrap().refuse_sync = true;
        let frame = lamp_frame();
        a.write_frame_at(&frame, t0).unwrap();
        {
            let g = s.lock().unwrap();
            assert_eq!(g.refused_sync, 1, "the first page was refused");
            assert_eq!(g.screen.complete, 0);
            assert_eq!(
                g.sent.last().unwrap(),
                &color_report(frame_color(&frame)).to_vec(),
                "the same frame went out as the whole-board colour"
            );
        }
        assert!(!a.live_active(), "live is off for this connection");
        assert!(a.is_connected(), "a refused opcode does not cost the device");
        // Later frames do not try the opcode again, and a still reaches the flash as before.
        for ms in (100..4_800).step_by(100) {
            a.write_frame_at(&frame, at(t0, ms)).unwrap();
        }
        {
            let g = s.lock().unwrap();
            assert_eq!(g.refused_sync, 1, "no more 0x0F attempts on this connection");
            assert_eq!(g.picture.complete, 1, "the still path uploaded the picture");
            assert_eq!(g.picture.keys(), zone_to_picture(&frame), "in the picture's slot order");
            assert_eq!(g.picture.mode, Some(13));
        }
        assert_eq!(logs.text().matches("live per-key").count(), 1, "the refusal is logged once");
        // A new connection tries live again, and a board that takes it lights per key.
        s.lock().unwrap().refuse_sync = false;
        a.disconnect().await.unwrap();
        a.connect().await.unwrap();
        assert!(a.live_active());
        a.write_frame_at(&frame, at(t0, 10_000)).unwrap();
        assert_eq!(s.lock().unwrap().screen.complete, 1);
    }

    #[tokio::test]
    async fn the_first_live_frame_after_a_resume_follows_direct_mode_at_once() {
        let _serial = serial();
        let (mut a, s) = rig_live(true);
        let t0 = live_up(&mut a).await;
        let frame = lamp_frame();
        a.write_frame_at(&frame, t0).unwrap();
        crate::note_resume();
        // 5 ms later: inside the interval, but the board lost its mode, so direct mode and the
        // frame go out now.
        let before = s.lock().unwrap().sent.len();
        a.write_frame_at(&frame, at(t0, 5)).unwrap();
        let g = s.lock().unwrap();
        let sent = &g.sent[before..];
        assert_eq!(sent.len(), 1 + LIVE_PAGES, "direct mode, then the seven pages");
        assert_eq!(sent[0].as_slice(), direct_mode_report());
        assert!(sent[1..].iter().all(|r| r[1] == SYNC_COLOR));
        assert_eq!(g.screen.complete, 2);
    }

    #[tokio::test]
    async fn read_back_after_a_live_frame_is_its_mean() {
        let _serial = serial();
        let (mut a, _) = rig_live(true);
        let t0 = live_up(&mut a).await;
        let frame = lamp_frame();
        a.write_frame_at(&frame, t0).unwrap();
        assert_eq!(a.read_back(&device_id()).await.unwrap(), vec![frame_color(&frame)]);
    }

    // ------------------------------------------------ live off is the adapter main shipped (#10)

    /// A 128-lamp frame, different for every `n`, in the picture's slot order.
    fn golden_frame(n: u32) -> Vec<Rgb8> {
        (0..PER_KEY_SLOTS as u32)
            .map(|i| {
                Rgb8::new(((i * 7 + n * 13) % 256) as u8, ((i * 3 + n) % 256) as u8, ((255 - i + n * 5) % 256) as u8)
            })
            .collect()
    }

    /// A report as hex, trailing zero bytes cut.
    fn golden_hex(report: &[u8]) -> String {
        let end = report.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
        report[..end].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The zone the adapter shows and every report it writes for a fixed run of frames: five
    /// moving frames, a still held long enough to be uploaded and shown, a moving frame again,
    /// and a one-colour frame. `write_frame_at` is the real path; the clock is simulated.
    fn golden_run(mut a: RoyuanAdapter, s: &Arc<Mutex<Shared>>) -> (String, Vec<String>) {
        let t0 = Instant::now();
        let zone = {
            let z = &a.device_info().zones[0];
            let ZoneKind::Matrix { width, height, map } = &z.kind else { panic!("a matrix zone") };
            let cells: Vec<String> = map
                .chunks(*width as usize)
                .map(|row| {
                    row.iter().map(|c| c.map_or("-".to_string(), |v| v.to_string())).collect::<Vec<_>>().join(",")
                })
                .collect();
            format!(
                "{width}x{height} leds {}/{}/{} resizable {}\n{}",
                z.led_count,
                z.min_leds,
                z.max_leds,
                z.resizable,
                cells.join("\n")
            )
        };
        a.open_and_init().expect("connect");
        for step in 0..5u64 {
            a.write_frame_at(&golden_frame(step as u32), at(t0, step * 100)).unwrap();
        }
        let still = golden_frame(9);
        for ms in (500..4700).step_by(100) {
            a.write_frame_at(&still, at(t0, ms)).unwrap();
        }
        a.write_frame_at(&golden_frame(20), at(t0, 6000)).unwrap();
        a.write_frame_at(&[Rgb8::new(10, 20, 30)], at(t0, 6100)).unwrap();
        let sent = s.lock().unwrap().sent.iter().map(|r| golden_hex(r)).collect();
        (zone, sent)
    }

    /// The zone `origin/main` shows for the keyboard: 22 by 6, 128 lamps, picture slot order
    /// down each column, four gaps (captured by running this test's run against main's
    /// `royuan.rs`).
    #[rustfmt::skip]
    const GOLDEN_MAIN_ZONE: [&str; 7] = [
        "22x6 leds 128/128/128 resizable false",
        "0,6,12,18,24,30,36,42,48,54,60,66,72,78,84,90,96,102,108,114,120,126",
        "1,7,13,19,25,31,37,43,49,55,61,67,73,79,85,91,97,103,109,115,121,127",
        "2,8,14,20,26,32,38,44,50,56,62,68,74,80,86,92,98,104,110,116,122,-",
        "3,9,15,21,27,33,39,45,51,57,63,69,75,81,87,93,99,105,111,117,123,-",
        "4,10,16,22,28,34,40,46,52,58,64,70,76,82,88,94,100,106,112,118,124,-",
        "5,11,17,23,29,35,41,47,53,59,65,71,77,83,89,95,101,107,113,119,125,-",
    ];

    /// Every report `origin/main` writes for the run in [`golden_run`], as hex with the trailing
    /// zeros cut: direct mode, the whole-board colour, the seven picture pages and light mode 13.
    #[rustfmt::skip]
    const GOLDEN_MAIN_REPORTS: [&str; 22] = [
        "000715040407000000d4",
        "000e776bc00000004f",
        "000e786abb00000054",
        "000e796bb600000057",
        "000e7c6cb100000058",
        "000e7f6bac0000005b",
        "000e866e930000006a",
        "000e866e930000006a",
        "000c0080010000007275092c7c0c2b830f2a8a12299115289818279f1b26a61e25ad2124b42423bb2722c22a21c92d20d0301fd7331ede361de5391cec3c1bf33f",
        "000e866e930000006a",
        "000c008001010000711afa42190145180848170f4b16164e151d51142454132b5712325a11395d1040600f47630e4e660d55690c5c6c0b636f0a6a720971750878",
        "000c0080010200007078077f7b06867e058d81049484039b8702a28a01a98d00b090ffb793febe96fdc599fccc9cfbd39ffadaa2f9e1a5f8e8a8f7efabf6f6aef5",
        "000c0080010300006ffdb1f404b4f30bb7f212baf119bdf020c0ef27c3ee2ec6ed35c9ec3ccceb43cfea4ad2e951d5e858d8e75fdbe666dee56de1e474e4e37be7",
        "000c0080010400006ee282eae189ede090f0df97f3de9ef6dda5f9dcacfcdbb3ffdaba02d9c105d8c808d7cf0bd6d60ed5dd11d4e414d3eb17d2f21ad1f91dd0",
        "000c0080010500006d20cf0723ce0e26cd1529cc1c2ccb232fca2a32c93135c83838c73f3bc6463ec54d41c45444c35b47c2624ac1694dc07050bf7753be7e56bd",
        "000c0080010600006c8559bc8c5cbb935fba9a62b9a165b8a868b7af6bb6b66eb5bd71b4c474b3cb77b2d27ab1d97db0e080afe783aeee86ad",
        "000e866e930000006a",
        "000e866e930000006a",
        "00070d03040000c8c854",
        "000715040407000000d4",
        "000e77715c000000ad",
        "000e0a141e000000b5",
    ];

    #[test]
    fn live_off_is_the_adapter_main_shipped_byte_for_byte() {
        // The variable is unset: same zone shape, same lamps, same reports as `origin/main`.
        let _serial = serial();
        let (a, s) = rig(true);
        let (zone, sent) = golden_run(a, &s);
        assert_eq!(zone, GOLDEN_MAIN_ZONE.join("
"), "the zone is main's 22 by 6 of 128 lamps");
        assert_eq!(sent.len(), GOLDEN_MAIN_REPORTS.len(), "the same number of reports: {sent:#?}");
        for (i, (got, want)) in sent.iter().zip(GOLDEN_MAIN_REPORTS).enumerate() {
            assert_eq!(got, want, "report {i}");
        }
        assert!(
            sent.iter().all(|r| !r.starts_with("000f")),
            "no 0x0F live report goes out while live is off"
        );
    }

    #[test]
    fn the_variable_is_read_as_one_and_nothing_else() {
        assert!(live_from(Some("1")));
        assert!(live_from(Some(" 1 ")));
        for off in [None, Some(""), Some("0"), Some("true"), Some("on"), Some("11")] {
            assert!(!live_from(off), "{off:?} leaves live off");
        }
        // An adapter built the usual way takes the setting from the process environment, once.
        let shared = Arc::new(Mutex::new(Shared::default()));
        let built = RoyuanAdapter::with_opener(Box::new(FakeOpener(shared)));
        assert_eq!(built.live.wanted, live_from(std::env::var(LIVE_ENV).ok().as_deref()));
    }
}
