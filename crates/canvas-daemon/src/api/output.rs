//! `GET/PATCH /api/v1/output`: the global power state, brightness and warmth (#50).

use axum::extract::State;
use axum::Json;
use crate::api::ObjectJson;
use canvas_proto::api::{OutputState, PatchOutput, Power};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::api::ApiResult;
use crate::state::App;

/// `GET /api/v1/output`.
pub async fn get_output(State(app): State<Arc<App>>) -> Json<OutputState> {
    let state = app.store.read().await;
    let (power, brightness) = app.effective_output(&state.config.settings);
    let state = OutputState {
        power,
        brightness,
        warmth: state.config.settings.warmth,
    };
    Json(state)
}

/// How many PATCHes have put each value on the lights and are not saved or refused yet.
#[derive(Debug, Default)]
pub struct OutputPending {
    brightness: u32,
    warmth: u32,
    power: u32,
    /// The power state the lights hold outside a blackout: the newest one asked for or settled.
    wanted: Option<Power>,
    /// Why the lights are held black; empty outside a blackout.
    held: BTreeSet<Hold>,
    /// Holds a power request ended that is not saved yet, each with the number of that request. A
    /// save that lands forgets those of its own request and older ones, never a newer one's; what
    /// is left when the last request settles is put back.
    lifted: BTreeMap<Hold, u64>,
    /// Numbers the power requests.
    asked: u64,
}

/// One reason to hold the lights black. The blackout ends when the last one does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Hold {
    /// A suspend or shutdown.
    Suspend,
    /// The session is locked, and "black on lock and monitors off" is on.
    Lock,
    /// The monitors are off, and "black on lock and monitors off" is on.
    MonitorsOff,
}

/// One PATCH's values on the lights, until its write settles.
///
/// The one rule (#473): when a PATCH settles, each of its values that no newer PATCH is waiting
/// on goes on the lights as it is stored. So the last to settle leaves the lights and the store
/// agreeing, whichever writes failed, and a drag never jumps back while one is waiting. A settle
/// never switches the lights on over a blackout.
struct Pending {
    app: Arc<App>,
    brightness: bool,
    warmth: bool,
    power: bool,
    /// What is stored once the write has settled. Dropped without it, only the count goes down.
    stored: Option<(Power, u8, u16)>,
    /// Whether the write landed.
    saved: bool,
    /// This request's number among the power requests.
    number: u64,
}

impl Pending {
    fn put_on(app: &Arc<App>, patch: &PatchOutput) -> Self {
        let mut count = app.output_pending.lock().unwrap_or_else(|e| e.into_inner());
        let mut pending = Self {
            app: Arc::clone(app),
            brightness: patch.brightness.is_some(),
            warmth: patch.warmth.is_some(),
            power: patch.power.is_some(),
            stored: None,
            saved: false,
            number: 0,
        };
        let quiet = app.quitting();
        if let Some(brightness) = patch.brightness {
            count.brightness += 1;
            if !quiet {
                app.engine.set_brightness(brightness);
            }
        }
        if let Some(warmth) = patch.warmth {
            count.warmth += 1;
            if !quiet {
                app.engine.set_warmth(warmth);
            }
        }
        if let Some(power) = patch.power {
            count.power += 1;
            count.asked += 1;
            pending.number = count.asked;
            let mut lifted = std::mem::take(&mut count.lifted);
            lifted.extend(count.held.iter().map(|hold| (*hold, pending.number)));
            if !quiet {
                drive(app, &mut count, power);
            }
            count.lifted = lifted;
        }
        pending
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let mut count = self.app.output_pending.lock().unwrap_or_else(|e| e.into_inner());
        count.brightness -= u32::from(self.brightness);
        count.warmth -= u32::from(self.warmth);
        count.power -= u32::from(self.power);
        // A saved request ended its holds for good; those no save covered are back once the last
        // request has settled (#947).
        if self.saved {
            count.lifted.retain(|_, number| *number > self.number);
        }
        if self.power && count.power == 0 && !count.lifted.is_empty() {
            let lifted = std::mem::take(&mut count.lifted);
            count.held.extend(lifted.into_keys());
            black(&self.app);
        }
        let Some((power, brightness, warmth)) = self.stored else { return };
        if self.app.quitting() {
            return;
        }
        if self.brightness && count.brightness == 0 {
            self.app.engine.set_brightness(brightness);
        }
        if self.warmth && count.warmth == 0 {
            self.app.engine.set_warmth(warmth);
        }
        if self.power && count.power == 0 && count.wanted != Some(power) {
            if !count.held.is_empty() {
                // The end of the blackout puts it on.
                count.wanted = Some(power);
            } else {
                drive(&self.app, &mut count, power);
            }
        }
    }
}

/// `PATCH /api/v1/output`.
///
/// `power: "paused"` writes black once and then stops the render loop; `"running"`
/// resumes it. `brightness` is 0..100. `warmth` is kelvin,
/// [`canvas_proto::consts::WARMTH_MIN`]..=[`canvas_proto::consts::WARMTH_OFF`].
#[axum::debug_handler]
pub async fn patch_output(
    State(app): State<Arc<App>>,
    ObjectJson(patch): ObjectJson<PatchOutput>,
) -> ApiResult<Json<OutputState>> {
    // Everything is validated before anything is applied: a refused PATCH changes nothing.
    if let Some(brightness) = patch.brightness {
        if brightness > 100 {
            return Err(crate::api::ApiFailure::validation(format!(
                "brightness must be 0..100, got {brightness}"
            )));
        }
    }
    if let Some(warmth) = patch.warmth {
        validate_warmth(warmth)?;
    }
    crate::unit::on_its_own("saving the lighting output", patch_the_output(app, patch)).await
}

/// The change and its save, on their own task: the lights show the new values before the save, so
/// a request that goes away in between must still be saved.
async fn patch_the_output(app: Arc<App>, patch: PatchOutput) -> ApiResult<Json<OutputState>> {
    // The lights change at once, so a drag is seen while the disk is slow (#473).
    let mut pending = Pending::put_on(&app, &patch);

    // Persist. The memory change and the disk write move together off the runtime worker;
    // the store lock is free while the disk is busy (#241).
    let touched = patch.brightness.is_some() || patch.warmth.is_some() || patch.power.is_some();
    let saving = Arc::clone(&app);
    crate::store_io::store_save(
        &app,
        |store| {
            if let Some(brightness) = patch.brightness {
                store.config.settings.brightness = brightness;
            }
            if let Some(warmth) = patch.warmth {
                store.config.settings.warmth = warmth;
            }
            if let Some(power) = patch.power {
                store.config.settings.power = power;
            }
            // A saved Settings field changed, so the Settings page of another window is told
            // (#473): its next save from the older rev is refused instead of overwriting this.
            if touched {
                store.config.settings.rev = store.config.settings.rev.saturating_add(1);
            }
            Ok(())
        },
        move |store| {
            let written = store.save_config();
            // What is stored once this write has settled: the new values, or, after a failed
            // write, the ones still published.
            let settings = match written {
                Ok(()) => {
                    // The owner's choice replaces what safe start holds only once it is saved.
                    saving.owner_chose_output(patch.power.is_some(), patch.brightness.is_some());
                    store.config.settings.clone()
                }
                Err(_) => saving.store.blocking_read().config.settings.clone(),
            };
            let (power, brightness) = saving.effective_output(&settings);
            pending.stored = Some((power, brightness, settings.warmth));
            pending.saved = written.is_ok();
            drop(pending);
            written.map_err(|e| {
                crate::api::ApiFailure::internal(crate::api::unwritten("save the lighting output")).logged(e)
            })
        },
    )
    .await?;

    Ok(Json(get_output(State(app)).await.0))
}

/// #50: the warmth stage takes [`canvas_proto::consts::WARMTH_MIN`]..=[`canvas_proto::consts::WARMTH_OFF`] kelvin.
pub fn validate_warmth(warmth: u16) -> ApiResult<()> {
    use canvas_proto::consts::{WARMTH_MIN, WARMTH_OFF};
    if !(WARMTH_MIN..=WARMTH_OFF).contains(&warmth) {
        return Err(crate::api::ApiFailure::validation(format!(
            "warmth must be {WARMTH_MIN}..={WARMTH_OFF} K, got {warmth}"
        )));
    }
    Ok(())
}

/// Applies a power state to the engine and logs why. Someone asked for it, so it also ends a
/// blackout: a shutdown that was cancelled sends no resume.
pub fn apply_power(app: &Arc<App>, power: Power) {
    let mut count = app.output_pending.lock().unwrap_or_else(|e| e.into_inner());
    drive(app, &mut count, power);
}

/// [`apply_power`] for a change nobody asked for as such (safe start, a config import): under a
/// lock or monitors-off hold it is kept for the end of the hold and the lights stay black.
pub(crate) fn follow_power(app: &Arc<App>, power: Power) {
    let mut count = app.output_pending.lock().unwrap_or_else(|e| e.into_inner());
    if count.held.contains(&Hold::Lock) || count.held.contains(&Hold::MonitorsOff) {
        count.wanted = Some(power);
    } else {
        drive(app, &mut count, power);
    }
}

fn drive(app: &Arc<App>, count: &mut OutputPending, power: Power) {
    count.wanted = Some(power);
    count.held.clear();
    count.lifted.clear();
    // Quit stops the lights: nothing is put on the engine after it has begun.
    if app.quitting() {
        return;
    }
    match power {
        Power::Paused => {
            // Paused writes black once, then stops the render loop.
            app.identify.stop();
            app.identify.paint_solid(app.engine.as_ref(), canvas_proto::Rgb8::BLACK);
            app.engine.set_power(Power::Paused);
            tracing::info!(reason = "requested", "output paused");
        }
        Power::Running => {
            run(app, Power::Running);
            tracing::info!(reason = "requested", "output resumed");
        }
    }
}

/// Black and parked until every hold has ended ([`unpark`]) or someone asks for a state.
pub(crate) fn park(app: &Arc<App>, hold: Hold) {
    let mut count = app.output_pending.lock().unwrap_or_else(|e| e.into_inner());
    count.held.insert(hold);
    black(app);
}

/// The end of one hold. When it was the last, the lights take what is wanted now, or `stored`
/// when nothing has asked for a state since the start, and this answers true. A resume under
/// another hold writes black again: the sleep reset the controllers.
pub(crate) fn unpark(app: &Arc<App>, hold: Hold, stored: Power) -> bool {
    let mut count = app.output_pending.lock().unwrap_or_else(|e| e.into_inner());
    count.lifted.remove(&hold);
    // A resume is applied even with nothing held, as it always was. The end of a lock or
    // monitors-off that never held (the setting is off, or its start was lost) does nothing.
    if !count.held.remove(&hold) && hold != Hold::Suspend {
        return false;
    }
    if !count.held.is_empty() {
        if hold == Hold::Suspend {
            black(app);
        }
        return false;
    }
    run(app, count.wanted.unwrap_or(stored));
    true
}

/// "Black on lock and monitors off" is off: its holds end. A suspend's stays.
pub(crate) fn release_screen_holds(app: &Arc<App>, stored: Power) {
    unpark(app, Hold::Lock, stored);
    unpark(app, Hold::MonitorsOff, stored);
}

/// Whether the lights are held black right now.
pub(crate) fn is_held(app: &Arc<App>) -> bool {
    !app.output_pending.lock().unwrap_or_else(|e| e.into_inner()).held.is_empty()
}

/// Whether the lights should be dark: held, or paused. `stored` answers until a state is asked for.
pub(crate) fn is_dark(app: &Arc<App>, stored: Power) -> bool {
    let count = app.output_pending.lock().unwrap_or_else(|e| e.into_inner());
    !count.held.is_empty() || count.wanted.unwrap_or(stored) == Power::Paused
}

/// The engine's power outside a hold. The rings take frames again only once it runs: ending
/// paused, the hold's black frame may still be unwritten.
fn run(app: &Arc<App>, power: Power) {
    app.engine.set_power(power);
    if power == Power::Running {
        app.identify.shield_rings(false);
    } else {
        // An engine already paused writes nothing, and a sleep loses the controllers' black.
        app.identify.paint_solid(app.engine.as_ref(), canvas_proto::Rgb8::BLACK);
    }
}

fn black(app: &Arc<App>) {
    app.identify.shield_rings(true);
    app.identify.stop();
    app.identify.paint_solid(app.engine.as_ref(), canvas_proto::Rgb8::BLACK);
    app.engine.set_power(Power::Paused);
}
