//! `GET/PATCH /api/v1/output`: the global power state, brightness and warmth (#50).

use axum::extract::State;
use axum::Json;
use canvas_proto::api::{OutputState, PatchOutput, Power};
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
}

/// One PATCH's values on the lights, until its write settles.
///
/// The one rule (#473): when a PATCH settles, each of its values that no newer PATCH is waiting
/// on goes on the lights as it is stored. So the last to settle leaves the lights and the store
/// agreeing, whichever writes failed, and a drag never jumps back while one is waiting.
struct Pending {
    app: Arc<App>,
    brightness: bool,
    warmth: bool,
    power: bool,
    /// What is stored once the write has settled. Dropped without it, only the count goes down.
    stored: Option<(Power, u8, u16)>,
}

impl Pending {
    fn put_on(app: &Arc<App>, patch: &PatchOutput) -> ApiResult<Self> {
        let mut count = app.output_pending.lock().unwrap_or_else(|e| e.into_inner());
        let pending = Self {
            app: Arc::clone(app),
            brightness: patch.brightness.is_some(),
            warmth: patch.warmth.is_some(),
            power: patch.power.is_some(),
            stored: None,
        };
        if let Some(brightness) = patch.brightness {
            count.brightness += 1;
            app.engine.set_brightness(brightness);
        }
        if let Some(warmth) = patch.warmth {
            count.warmth += 1;
            app.engine.set_warmth(warmth);
        }
        if let Some(power) = patch.power {
            count.power += 1;
            apply_power(app, power)?;
        }
        Ok(pending)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let mut count = self.app.output_pending.lock().unwrap_or_else(|e| e.into_inner());
        count.brightness -= u32::from(self.brightness);
        count.warmth -= u32::from(self.warmth);
        count.power -= u32::from(self.power);
        let Some((power, brightness, warmth)) = self.stored else { return };
        if self.brightness && count.brightness == 0 {
            self.app.engine.set_brightness(brightness);
        }
        if self.warmth && count.warmth == 0 {
            self.app.engine.set_warmth(warmth);
        }
        if self.power && count.power == 0 {
            if let Err(e) = apply_power(&self.app, power) {
                tracing::warn!(error = %e.message, "the stored power state could not be put back");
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
    Json(patch): Json<PatchOutput>,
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
    // The lights change at once, so a drag is seen while the disk is slow (#473).
    let mut pending = Pending::put_on(&app, &patch)?;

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

/// Applies a power state to the engine and logs why.
pub fn apply_power(app: &Arc<App>, power: Power) -> ApiResult<()> {
    match power {
        Power::Paused => {
            // Paused writes black once, then stops the render loop.
            app.identify.stop();
            app.identify.paint_solid(app.engine.as_ref(), canvas_proto::Rgb8::BLACK);
            app.engine.set_power(Power::Paused);
            tracing::info!(reason = "requested", "output paused");
        }
        Power::Running => {
            app.engine.set_power(Power::Running);
            tracing::info!(reason = "requested", "output resumed");
        }
    }
    Ok(())
}
