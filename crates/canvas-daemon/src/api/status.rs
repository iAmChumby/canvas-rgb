//! `GET /api/v1/status` and `POST /api/v1/quit`.

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use canvas_proto::api::routes;
use canvas_proto::config::OnQuit;
use std::sync::Arc;

use crate::state::App;

/// `GET /api/v1/status`. The only route that needs no token.
///
/// A daemon whose render engine has never answered says so (a 503) instead of
/// answering zeros that look like a measurement (#241). So does one that is stopping: the app,
/// opened again right after a quit, must not take it for a daemon that is up (#949).
pub async fn status(State(app): State<Arc<App>>) -> Response {
    if app.shutting_down.load(std::sync::atomic::Ordering::SeqCst) != 0 {
        return crate::api::ApiFailure::service_unavailable("the daemon is stopping").into_response();
    }
    match app.status().await {
        Some(status) => axum::Json(status).into_response(),
        None => crate::api::ApiFailure::service_unavailable(crate::state::ENGINE_NOT_ANSWERING)
            .into_response(),
    }
}

/// `POST /api/v1/quit`.
///
/// Applies `settings.on_quit` (black by default, G3), tells the service the daemon is
/// quitting on purpose, and asks the daemon to exit.
pub async fn quit(State(app): State<Arc<App>>) -> Response {
    let on_quit = app.store.read().await.config.settings.on_quit;

    match on_quit {
        OnQuit::Black => {
            app.identify.stop();
            app.identify.paint_solid(app.engine.as_ref(), canvas_proto::Rgb8::BLACK);
            tracing::info!("quit: wrote black to every device");
        }
        OnQuit::LeaveLastFrame => {
            tracing::info!("quit: leaving the last frame on the devices");
        }
    }

    // Tell the service not to restart us (G3).
    crate::pipe_client::notify_quitting(&app).await;

    app.shutting_down.store(1, std::sync::atomic::Ordering::SeqCst);
    let _ = routes::QUIT;

    // Ask the main task to stop; it does the actual exit. If it cannot be asked (its receiver is
    // gone), the reply says so instead of claiming the daemon is quitting.
    if crate::logging::warn_if_err("the quit request could not reach the main task", app.quit_tx.send(())).is_none() {
        app.shutting_down.store(0, std::sync::atomic::Ordering::SeqCst);
        return crate::api::ApiFailure::internal("the daemon could not be asked to stop; it is still running")
            .into_response();
    }

    axum::Json(serde_json::json!({ "quitting": true })).into_response()
}
