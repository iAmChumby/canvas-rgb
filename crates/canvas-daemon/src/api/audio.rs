//! The audio-source routes (#166): the picker list, the pick, and the live test.
//!
//! `PUT /audio/source` is the only writer of `ConfigFile.audio_source`; it
//! takes the store lock, saves, and reopens the capture if it runs. The test
//! lease is a set keyed by id, so two editor windows each hold their own.

use axum::extract::{Query, State};
use axum::Json;
use canvas_proto::audio::{AudioEndpoint, AudioSource, AudioSources, AudioTestLease, AudioTestRequest, AudioTestState, ResolvedAudioSource};
use serde::Deserialize;
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult};
use crate::capture::audio::{healed_pick, list_saved_missing};
use crate::state::App;

/// Saves the device's name over a `name_hint` that holds its raw id (#878). A failed save is
/// logged and the list still answers; the next listing tries again.
async fn heal_name_hint(app: &Arc<App>, endpoints: &[AudioEndpoint]) {
    let old = app.inputs.requested();
    let Some(new) = healed_pick(&old, endpoints) else { return };
    let (from, to) = (old.clone(), new.clone());
    let saved = crate::store_io::store_save(
        app,
        |store| {
            if store.config.audio_source == from {
                store.config.audio_source = to;
            }
            Ok(())
        },
        |store| {
            store
                .save_config()
                .map_err(|e| ApiFailure::internal(crate::api::unwritten("save the audio source")).logged(e))
        },
    )
    .await;
    if saved.is_ok() {
        app.inputs.rename_requested(&old, new);
    }
}

/// `GET /api/v1/audio/sources`: enumerates on demand (and after a device
/// notification); the daemon never does so on a timer (the editor re-reads this list while a
/// device is picked). The saved device is listed even when it is away (#880). COM work runs on a
/// blocking thread.
pub async fn get_sources(State(app): State<Arc<App>>) -> ApiResult<Json<AudioSources>> {
    let inputs = Arc::clone(&app.inputs);
    let endpoints = tokio::task::spawn_blocking(move || inputs.backend().enumerate())
        .await
        .map_err(|e| ApiFailure::internal(format!("the audio enumeration did not finish: {e}")))?;
    let mut endpoints = endpoints;
    heal_name_hint(&app, &endpoints).await;
    let inputs = Arc::clone(&app.inputs);
    let resolved = tokio::task::spawn_blocking(move || inputs.backend().resolve(&inputs.requested()))
        .await
        .map_err(|e| ApiFailure::internal(format!("the audio resolve did not finish: {e}")))?;
    // The API reads the same resolved value the log reads: record it so the
    // two cannot disagree.
    app.inputs.record_resolved_public(&resolved);
    // After the resolve: the saved device is listed for the picker and never captured from.
    list_saved_missing(&mut endpoints, &resolved.requested);
    Ok(Json(AudioSources { endpoints, current: resolved }))
}

/// `PUT /api/v1/audio/source`: the only writer of the pick.
pub async fn put_source(
    State(app): State<Arc<App>>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<ResolvedAudioSource>> {
    // `AudioSource` is also the shape saved in `config.toml`, so it stays lenient for
    // files; the route refuses an unknown field by name, by `kind` (#913 A-256).
    let allowed: &[&str] = match body.get("kind").and_then(|kind| kind.as_str()) {
        Some("endpoint") => &["kind", "id", "flow", "name_hint"],
        _ => &["kind"],
    };
    crate::api::strict_object_keys(&body, "audio source", allowed)?;
    let source: AudioSource = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the audio source does not parse: {e}")))?;
    crate::unit::on_its_own("saving the audio source", async move {
        let persisted = source.clone();
        crate::store_io::store_save(
            &app,
            |store| {
                store.config.audio_source = persisted;
                Ok(())
            },
            |store| {
                store
                    .save_config()
                    .map_err(|e| ApiFailure::internal(crate::api::unwritten("save the audio source")).logged(e))
            },
        )
        .await?;
        // Resolve the new pick first (nit), then apply it, so the answer and the
        // just-opened capture cannot disagree across two different enumerations.
        let inputs = Arc::clone(&app.inputs);
        let pick = source.clone();
        let resolved = tokio::task::spawn_blocking(move || inputs.backend().resolve(&pick))
            .await
            .map_err(|e| ApiFailure::internal(format!("the audio resolve did not finish: {e}")))?;
        // Only the pick that is still the saved one is applied: a slow device can answer after a
        // later pick was saved. The store is held for reading so none is saved in between.
        let store = app.store.read().await;
        if store.config.audio_source == source {
            app.inputs.set_requested(source);
            app.inputs.record_resolved_public(&resolved);
        }
        drop(store);
        Ok(Json(resolved))
    })
    .await
}

/// `PUT /api/v1/audio/test`: takes a test lease.
pub async fn put_test(
    State(app): State<Arc<App>>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<AudioTestLease>> {
    // Read as a value so a non-object body is refused here too (#913 A-256): as a
    // struct-from-sequence `[]` would otherwise read as `listen: false`.
    crate::api::strict_object_keys(&body, "audio test", &["listen"])?;
    let request: AudioTestRequest = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the audio test body does not parse: {e}")))?;
    let lease_id = app.inputs.take_lease(request.listen);
    Ok(Json(AudioTestLease { lease_id }))
}

/// Query of `GET /api/v1/audio/test?lease=<id>`.
#[derive(Debug, Deserialize)]
pub struct TestQuery {
    pub lease: String,
}

/// `GET /api/v1/audio/test?lease=<id>`: reads and renews the lease; an
/// unknown or expired lease answers 410.
pub async fn get_test(
    State(app): State<Arc<App>>,
    Query(query): Query<TestQuery>,
) -> ApiResult<Json<AudioTestState>> {
    if !app.inputs.renew_lease(&query.lease) {
        return Err(ApiFailure::new(
            axum::http::StatusCode::GONE,
            canvas_proto::api::error_codes::GONE,
            "the audio test lease is unknown or expired; take a new one",
        ));
    }
    Ok(Json(app.inputs.test_state()))
}

/// `DELETE /api/v1/audio/test?lease=<id>`: releases a lease now (S2), so
/// turning Listen off closes the microphone at once. Idempotent.
pub async fn delete_test(
    State(app): State<Arc<App>>,
    Query(query): Query<TestQuery>,
) -> Json<serde_json::Value> {
    app.inputs.release_lease(&query.lease);
    Json(serde_json::json!({ "ok": true }))
}

/// How often the daemon checks the audio leases. One second, like the draft
/// sweeper: a lease ends `AUDIO_TEST_LEASE` after its last renewal.
pub const SWEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// Starts the task that ends a test lease whose renewal stopped, so the
/// capture stops within `AUDIO_TEST_LEASE` plus this of the last poll.
pub fn spawn_sweeper(app: Arc<App>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(SWEEP_INTERVAL);
        // Lease expiry compares deadlines, so missed ticks after a sleep are
        // skipped, not burst through back to back.
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if app.shutting_down.load(std::sync::atomic::Ordering::SeqCst) != 0 {
                return;
            }
            sweep_once(&app).await;
        }
    });
}

/// One sweep: expired leases end and the refcount re-runs. Panic-guarded like
/// the draft sweeper, so one panic never stops the sweeper for good.
async fn sweep_once(app: &Arc<App>) {
    let sweep_app = Arc::clone(app);
    match tokio::spawn(async move { sweep_app.inputs.sweep_leases().await }).await {
        Ok(_) => {}
        Err(error) if error.is_panic() => {
            let payload = error.into_panic();
            tracing::error!(
                panic = %crate::panic_payload_text(&payload),
                "the audio lease sweeper panicked; the sweep continues"
            );
        }
        Err(error) => {
            tracing::error!(
                error = %error,
                "the audio lease sweeper's sweep did not finish; the sweep continues"
            );
        }
    }
}
