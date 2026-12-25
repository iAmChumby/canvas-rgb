//! The update route (#43): the tray and the CLI hand a downloaded installer to the service
//! through the daemon, because the pipe admits only the daemon the service launched.

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use crate::api::ObjectJson;
use canvas_proto::api::{error_codes, InstallUpdateRequest, InstallUpdateResponse};
use canvas_proto::pipe::{PipeRequest, PipeResponse};
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult};
use crate::state::App;

/// The longest `.sig` text the route accepts. A real minisign signature is a few hundred bytes.
pub const MAX_SIGNATURE_BYTES: usize = 4096;

/// Checks the body before the service sees it: an absolute installer path and a signature
/// that is present and of sane size. The service re-checks everything that matters.
pub fn validate(request: &InstallUpdateRequest) -> Result<(), String> {
    if request.installer.trim().is_empty() || !std::path::Path::new(&request.installer).is_absolute() {
        return Err(format!("the installer path must be absolute: {}", request.installer));
    }
    if request.signature.trim().is_empty() {
        return Err("the signature is empty".to_string());
    }
    if request.signature.len() > MAX_SIGNATURE_BYTES {
        return Err(format!("the signature is longer than {MAX_SIGNATURE_BYTES} bytes"));
    }
    Ok(())
}

/// `POST /api/v1/update/install`.
///
/// 202 once the service runs setup; 422 for a refused file, signature or version; 409 while an
/// install runs. The statuses tell the tray whether the request reached the service:
///
/// - 503 only when nothing was sent: the pipe could not be opened, or the service refused
///   the greeting before any request (`Refused`, A-177); the tray then falls back to the
///   permission prompt.
/// - 502 when the exchange broke after the pipe opened, or the service answered with something
///   that is not an answer to this request: setup may be running, so the tray never falls back.
/// - Every other refusal by the service (`unauthorized` 403, `internal` and any other code 500)
///   is a refusal, never a reason to fall back.
pub async fn install(
    State(app): State<Arc<App>>,
    ObjectJson(request): ObjectJson<InstallUpdateRequest>,
) -> ApiResult<(StatusCode, Json<InstallUpdateResponse>)> {
    validate(&request).map_err(ApiFailure::validation)?;

    let answer = crate::pipe_client::send(
        &app,
        &PipeRequest::InstallUpdate {
            installer: request.installer.clone(),
            signature: request.signature.clone(),
        },
    )
    .await
    .map_err(pipe_failure)?;

    match answer {
        PipeResponse::UpdateStarted { version } => {
            tracing::info!(%version, installer = %request.installer, "the service started the update");
            Ok((StatusCode::ACCEPTED, Json(InstallUpdateResponse { version })))
        }
        PipeResponse::Error { code, message } => {
            tracing::warn!(%code, %message, installer = %request.installer, "the service refused the update");
            Err(match code.as_str() {
                error_codes::VALIDATION => ApiFailure::validation(message),
                error_codes::CONFLICT => ApiFailure::conflict(message),
                error_codes::UNAUTHORIZED => ApiFailure::new(StatusCode::FORBIDDEN, error_codes::UNAUTHORIZED, message),
                // `internal`, a staging folder that fails closed, and any code not named here.
                _ => ApiFailure::internal(message),
            })
        }
        _ => Err(bad_gateway("the service gave an unexpected answer")),
    }
}

fn bad_gateway(message: impl Into<String>) -> ApiFailure {
    ApiFailure::new(StatusCode::BAD_GATEWAY, error_codes::INTERNAL, message)
}

/// 503 only when nothing was sent (A-177): the pipe could not be opened, or the service
/// refused the greeting with its reason (`Refused`). A break after the request was sent
/// is 502, because the update may have started.
fn pipe_failure(e: crate::pipe_client::PipeError) -> ApiFailure {
    match &e {
        crate::pipe_client::PipeError::Refused { message, .. } => ApiFailure::service_unavailable(
            format!(
                "Couldn't install the update: the canvas-rgb service refused the connection and \
                 nothing was sent ({message}). Check that it is running, then install the update again."
            ),
        )
        .logged(e),
        crate::pipe_client::PipeError::Connect(_) => ApiFailure::service_unavailable(
            "Couldn't install the update: the canvas-rgb service is not reachable and nothing was \
             sent. Check that it is running, then install the update again.",
        )
        .logged(e),
        crate::pipe_client::PipeError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            ApiFailure::service_unavailable(
                "Couldn't install the update: the canvas-rgb service is not reachable. Check that \
                 it is running, then install the update again.",
            )
            .logged(e)
        }
        _ => bad_gateway(
            "Couldn't tell whether the update started: the canvas-rgb service stopped answering \
             part way. Wait a minute and check the version before you install it again.",
        )
        .logged(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(installer: &str, signature: &str) -> InstallUpdateRequest {
        InstallUpdateRequest { installer: installer.into(), signature: signature.into() }
    }

    #[test]
    fn an_absolute_path_and_a_signature_pass() {
        assert!(validate(&req(r"C:\Users\x\setup.exe", "c2ln")).is_ok());
    }

    #[test]
    fn a_relative_path_is_refused() {
        assert!(validate(&req(r"setup.exe", "c2ln")).is_err());
        assert!(validate(&req("", "c2ln")).is_err());
    }

    /// Nothing sent is 503, so the tray falls back; a refusal carries the service's
    /// reason (A-177). A break after sending stays 502: it may have started.
    #[test]
    fn pipe_failure_maps_nothing_sent_to_503_and_a_break_to_502() {
        use crate::pipe_client::PipeError;

        let refused = pipe_failure(PipeError::Refused {
            code: "unauthorized".into(),
            message: "not the launched daemon".into(),
        });
        assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(refused.code, error_codes::SERVICE_UNAVAILABLE);
        assert!(refused.message.contains("not the launched daemon"), "{}", refused.message);
        assert!(refused.message.contains("nothing was sent"), "{}", refused.message);

        let unopened = pipe_failure(PipeError::Connect(std::io::Error::from(
            std::io::ErrorKind::NotFound,
        )));
        assert_eq!(unopened.status, StatusCode::SERVICE_UNAVAILABLE);

        let busy = pipe_failure(PipeError::Connect(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "access denied",
        )));
        assert_eq!(busy.status, StatusCode::SERVICE_UNAVAILABLE);

        let broke = pipe_failure(PipeError::Io(std::io::Error::from(
            std::io::ErrorKind::BrokenPipe,
        )));
        assert_eq!(broke.status, StatusCode::BAD_GATEWAY);
        assert!(broke.message.contains("whether the update started"), "{}", broke.message);
    }

    #[test]
    fn an_empty_or_huge_signature_is_refused() {
        assert!(validate(&req(r"C:\setup.exe", "  \n")).is_err());
        assert!(validate(&req(r"C:\setup.exe", &"a".repeat(MAX_SIGNATURE_BYTES + 1))).is_err());
        assert!(validate(&req(r"C:\setup.exe", &"a".repeat(MAX_SIGNATURE_BYTES))).is_ok());
    }
}
