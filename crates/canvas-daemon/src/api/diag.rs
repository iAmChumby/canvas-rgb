//! The diagnostic routes: the readback and the sensor-failure switch.

use axum::extract::State;
use axum::Json;
use canvas_proto::api::{DiagBundle, ReadbackDevice, ReadbackResponse};
use canvas_proto::fans::TempSource;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::ThreadId;

use crate::api::{ApiFailure, ApiResult};
use crate::state::App;

/// A test-only gate in the two diagnostics bundle routes (#649).
///
/// Production never creates it: [`pass_bundle_gate`] looks the gate up with `OnceLock::get`,
/// which finds nothing unless a test called [`bundle_gate`], and a gate that is not held passes
/// at once. A test holds it to learn that the bundle work started, which thread runs it, and to
/// park it while proving the runtime still serves other tasks. It is a type of its own, not
/// `#[cfg(test)]`, so a test in `tests/` reaches it the way it reaches the daemon's other seams.
#[derive(Debug, Clone, Default)]
pub struct BundleGate {
    inner: Arc<BundleGateInner>,
}

#[derive(Debug, Default)]
struct BundleGateInner {
    state: Mutex<BundleGateState>,
    changed: Condvar,
    /// The bundle work has reached the gate; a test awaits this instead of polling a clock.
    entered: tokio::sync::Notify,
}

#[derive(Debug, Default)]
struct BundleGateState {
    held: bool,
    released: bool,
    /// The runtime's thread, as the test named it. Work that reaches the gate there is reported
    /// but not parked, so a handler that runs it inline fails the test instead of freezing it.
    runtime_thread: Option<ThreadId>,
    /// The thread the bundle work last reached the gate on.
    work_thread: Option<ThreadId>,
}

static BUNDLE_GATE: OnceLock<BundleGate> = OnceLock::new();

/// The diagnostics bundle gate. Calling this creates it, so only a test does; until then the
/// routes find no gate and skip it.
pub fn bundle_gate() -> &'static BundleGate {
    BUNDLE_GATE.get_or_init(BundleGate::default)
}

impl BundleGate {
    /// Parks the bundle work here until [`BundleGate::release`] is called. `runtime_thread` is
    /// the thread this test drives its runtime on: work that arrives there is reported and let
    /// through, never parked.
    pub fn hold(&self, runtime_thread: ThreadId) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.held = true;
        state.released = false;
        state.runtime_thread = Some(runtime_thread);
        state.work_thread = None;
    }

    /// Lets the parked work finish.
    pub fn release(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.released = true;
        self.inner.changed.notify_all();
    }

    /// Waits until the bundle work reaches the gate. The notification is stored, so a test that
    /// awaits after the work arrived still sees it.
    pub async fn entered(&self) {
        let notified = self.inner.entered.notified();
        let seen = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .work_thread
            .is_some();
        if seen {
            return;
        }
        notified.await;
    }

    /// The thread the bundle work last reached the gate on. `None` before it does.
    pub fn work_thread(&self) -> Option<ThreadId> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner()).work_thread
    }

    /// Called by a route on the thread that does the file work.
    fn pass(&self) {
        let current = std::thread::current().id();
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.work_thread = Some(current);
        self.inner.entered.notify_one();
        let on_runtime = state.runtime_thread == Some(current);
        if state.held && !state.released && !on_runtime {
            while state.held && !state.released {
                state = self.inner.changed.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            state.held = false;
            state.released = false;
        }
    }
}

/// Passes the bundle work through the test gate, when a test created one. A daemon never
/// creates it, so this is one atomic load that finds nothing.
fn pass_bundle_gate() {
    if let Some(gate) = BUNDLE_GATE.get() {
        gate.pass();
    }
}

/// `GET /api/v1/diag/bundle`: the file list and sizes before anything is saved (#575).
///
/// The listing reads every log from disk, so it runs on the blocking pool (#631).
pub async fn bundle_list(State(_app): State<Arc<App>>) -> ApiResult<Json<DiagBundle>> {
    let list = tokio::task::spawn_blocking(|| {
        pass_bundle_gate();
        canvas_diag::bundle::Bundle::new().list()
    })
    .await
    .map_err(|e| ApiFailure::internal(format!("the diagnostics listing task ended: {e}")))?;
    Ok(Json(list))
}

/// `POST /api/v1/diag/bundle`: writes the scrubbed, aliased zip to the app's one diagnostics
/// folder and answers with its path. The handler takes no body at all (P2): a caller cannot name
/// a destination, so a typo cannot write over a config file. An accidental body is ignored.
///
/// The read-and-zip runs on the blocking pool (#631): the daemon's runtime has two workers and a
/// large log or a slow disk must not hold either of them.
pub async fn bundle_write(State(app): State<Arc<App>>) -> ApiResult<Json<DiagBundle>> {
    // The guard lives for this one statement: it is never held across an await.
    let scrubber = app.scrubber.lock().unwrap_or_else(|e| e.into_inner()).clone();
    write_bundle_with(scrubber, || {}).await
}

/// The bundle write on the blocking pool. `before_write` runs on the blocking thread just before
/// the bundle is read and zipped; it is the seam a test uses to hold the write and to see which
/// thread it runs on (`tests/diag_bundle_blocking.rs`). Production passes a closure that does
/// nothing. The route test (`tests/diag_bundle_route.rs`) holds the same work through
/// [`bundle_gate`], which is consulted here so the handler itself cannot skip it.
pub async fn write_bundle_with(
    scrubber: canvas_diag::scrub::Scrubber,
    before_write: impl FnOnce() + Send + 'static,
) -> ApiResult<Json<DiagBundle>> {
    let result = tokio::task::spawn_blocking(move || {
        pass_bundle_gate();
        before_write();
        canvas_diag::bundle::Bundle::new().write(&scrubber)
    })
    .await
    .map_err(|e| ApiFailure::internal(format!("the diagnostics bundle task ended: {e}")))?
    .map_err(|e| ApiFailure::internal(format!("the diagnostics bundle could not be written: {e}")))?;
    Ok(Json(result))
}
/// `GET /api/v1/diag/readback`.
///
/// The colours as the hardware side reports them (OpenRGB's REQUEST_CONTROLLER_DATA).
///
/// The readback runs on a task of its own (#308): a client that goes away in the middle of
/// it must not cancel a request OpenRGB already answered. A cancelled request breaks the
/// OpenRGB link (the reply may still come, and it would answer the next request), and
/// every light would pause for one reconnect.
pub async fn readback(State(app): State<Arc<App>>) -> ApiResult<Json<ReadbackResponse>> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    let for_the_work = Arc::clone(&app);
    tokio::spawn(async move {
        let _ = reply.send(read_the_colours(&for_the_work).await);
    });
    let devices = answer
        .await
        .map_err(|_| ApiFailure::internal("the readback task ended"))?;
    Ok(Json(ReadbackResponse { devices }))
}

/// The colours of every device the daemon knows, as the hardware side reports them.
///
/// A device that cannot be read is left out and the reason is logged: the answer is what
/// the hardware says, not a guess.
async fn read_the_colours(app: &Arc<App>) -> Vec<ReadbackDevice> {
    let devices = app.devices.read().await.clone();
    let mut out = Vec::new();
    for device in devices {
        let colors = {
            let mut adapter = app.adapter.lock().await;
            adapter.read_back(&device.id).await
        };
        let colors = match colors {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(device = %device.id, error = %e, "the readback failed");
                continue;
            }
        };
        out.push(ReadbackDevice {
            device_id: device.id.0.clone(),
            name: device.name.clone(),
            colors,
        });
    }
    out
}

/// The body of `POST /api/v1/diag/fail-sensor`.
#[derive(Debug, Clone, Deserialize)]
pub struct FailSensorRequest {
    /// `cpu`, `gpu` or `board:<name>`.
    pub source: String,
    /// True to fail the sensor, false to clear the failure.
    #[serde(default)]
    pub failed: bool,
}

/// Parses the CLI's sensor argument into a [`TempSource`].
pub fn parse_source(source: &str) -> Option<TempSource> {
    let source = source.trim();
    match source.to_ascii_lowercase().as_str() {
        "cpu" => Some(TempSource::Cpu),
        "gpu" => Some(TempSource::Gpu),
        other => other
            .strip_prefix("board:")
            .map(|name| TempSource::Board(name.trim().to_string())),
    }
}

/// `POST /api/v1/diag/fail-sensor`.
///
/// Tells the service to treat a temperature source as failed (the safety test).
pub async fn fail_sensor(
    State(app): State<Arc<App>>,
    Json(request): Json<FailSensorRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let source = parse_source(&request.source)
        .ok_or_else(|| ApiFailure::validation(format!("unknown sensor source {}", request.source)))?;
    let response = crate::pipe_client::send(
        &app,
        &canvas_proto::pipe::PipeRequest::FailSensor { source: source.clone(), failed: request.failed },
    )
    .await
    .map_err(|e| ApiFailure::service_unavailable(format!("the fan service is not reachable: {e}")))?;
    // Issue #225: the service's refusal is the answer, not a toggle that happened.
    crate::api::fans::expect_ok(response)?;

    tracing::info!(?source, failed = request.failed, "the sensor failure was toggled");
    Ok(Json(serde_json::json!({ "ok": true, "source": source, "failed": request.failed })))
}

/// The query the readback accepts (`?device=` to pick one).
#[derive(Debug, Deserialize)]
pub struct ReadbackQuery {
    pub device: Option<String>,
}

/// A helper for the CLI: the query string for the readback.
pub fn readback_query(device: Option<&str>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(device) = device {
        map.insert("device".to_string(), device.to_string());
    }
    map
}
