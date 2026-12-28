//! `GET /api/v1/drivers` and `PUT /api/v1/drivers/{id}` (#1168).

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::Json;
use canvas_proto::device::{DriversResponse, SetDriverRequest, UntestedDriverInfo};

use crate::api::{ApiFailure, ApiResult, ObjectJson};
use crate::state::App;

/// `GET /api/v1/drivers` (#1168).
///
/// Lists untested drivers whose HID device is currently present in Windows' read-only HID
/// enumeration. Never opens any device.
pub async fn list_drivers(State(app): State<Arc<App>>) -> ApiResult<Json<DriversResponse>> {
    let answer = app
        .untested
        .list(&app)
        .await
        .map_err(|e| ApiFailure::service_unavailable("could not list drivers").logged(e))?;
    Ok(Json(answer))
}

/// `PUT /api/v1/drivers/{id}` (#1168).
///
/// Switches one untested driver on or off for the device's current firmware release.
pub async fn put_driver(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    ObjectJson(request): ObjectJson<SetDriverRequest>,
) -> ApiResult<Json<UntestedDriverInfo>> {
    // Its own task: a client that gives up must not leave the switch half done.
    let switching =
        tokio::spawn(async move { app.untested.set_driver(&app, &id, request.on).await });
    let info = switching
        .await
        .map_err(|e| ApiFailure::internal("could not switch the driver").logged(e))??;
    Ok(Json(info))
}
