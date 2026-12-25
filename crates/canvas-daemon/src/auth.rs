//! G9: the API guards.
//!
//! - Every request needs `Authorization: Bearer <token>`, except `GET /api/v1/status` and
//!   `GET /api/v1/preview`. The preview is a WebSocket: a browser cannot put a header on the
//!   handshake, so the token rides in the query string and the route's own handler checks it
//!   (`api/preview.rs`). Every other route still needs the bearer header.
//! - A request with an `Origin` header that is not one of the Tauri origins gets 403
//!   `forbidden_origin`. The allowed origins also get CORS headers, and `OPTIONS`
//!   preflights are answered for them only.
//! - A `Host` header that is not in `consts::API_ALLOWED_HOSTS` gets 403 `bad_host`.
//!   This is the DNS-rebinding guard.
//!
//! The token is compared in constant time.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use canvas_proto::api::{error_codes, routes, ApiError};
use canvas_proto::consts;
use std::sync::Arc;

use crate::state::App;

/// The error body for a rejected request.
///
/// The CORS headers are here too, not only on the answers that come back from the route: a
/// browser cannot read a 401 or 403 that arrives without them, and the editor would then say
/// "the daemon did not answer" instead of what the daemon actually said.
fn error_response(
    status: StatusCode,
    code: &str,
    message: &str,
    origin: Option<&str>,
) -> Response {
    // `hint` is the next step (#576). Both fields are scrubbed by the response layer, so this
    // function stays the only place the guard makes an error body.
    let body = ApiError {
        error: code.to_string(),
        message: message.to_string(),
        hint: crate::api::scrub_errors::hint_for(code).map(str::to_string),
        ..Default::default()
    };
    let mut response = (status, axum::Json(body)).into_response();
    // A 403 must never be cached by anything.
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(origin) = origin {
        add_cors(&mut response, origin);
    }
    response
}

/// The CORS headers every answer to an allowed origin carries.
fn add_cors(response: &mut Response, origin: &str) {
    if let Ok(value) = HeaderValue::from_str(origin) {
        response.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
    }
    response.headers_mut().insert(header::VARY, HeaderValue::from_static("Origin"));
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type"),
    );
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, OPTIONS"),
    );
}

/// True when the request's `Origin` is one the editor may use.
/// In fakes mode (#200) on the debug test port the capture server's origin
/// is also allowed (see [`crate::fakes::capture_origin_allowed`]); release
/// builds and non-fakes debug runs are unchanged and only the spine list
/// applies.
fn origin_allowed(origin: &str) -> bool {
    consts::API_ALLOWED_ORIGINS.iter().any(|allowed| allowed.eq_ignore_ascii_case(origin))
}

/// [`origin_allowed`] plus the capture origin in fakes mode. The guard uses
/// this so the spine check stays pure while the daemon-only allowance is
/// gated on the run's fakes flag.
fn origin_allowed_with_fakes(fakes: bool, origin: &str) -> bool {
    origin_allowed(origin) || crate::fakes::capture_origin_allowed(fakes, origin)
}

/// True when the request's `Host` is one of ours. The spine's guard: the real
/// 9430 loopback hosts always, plus the debug test port's loopback hosts when
/// one is set (see `consts::api_host_allowed`). A release build is 9430-only.
fn host_allowed(host: &str) -> bool {
    consts::api_host_allowed(host)
}

/// The guard middleware. Runs on every request.
pub async fn guard(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let uri = request.uri().clone();

    // The Origin, read once: an allowed origin gets CORS headers on every answer, including
    // the refusals.
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let origin_allowed_here_val = origin.as_deref().is_some_and(|o| origin_allowed_with_fakes(app.fakes, o));
    let cors_origin = if origin_allowed_here_val { origin.as_deref() } else { None };

    // Host check first: a rebinding attack gets no further than this.
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !host_allowed(host) {
        return error_response(
            StatusCode::FORBIDDEN,
            error_codes::BAD_HOST,
            &format!("host {host:?} is not an allowed API host"),
            cors_origin,
        );
    }

    // Origin check: browsers send `Origin`; the CLI and the Tauri shell do not.
    if let Some(origin) = &origin {
        if !origin_allowed_here_val {
            return error_response(
                StatusCode::FORBIDDEN,
                error_codes::FORBIDDEN_ORIGIN,
                &format!("origin {origin:?} is not allowed"),
                None,
            );
        }
    }

    // Preflight for the allowed origins only.
    if method == Method::OPTIONS {
        if !origin_allowed_here_val {
            return error_response(
                StatusCode::FORBIDDEN,
                error_codes::FORBIDDEN_ORIGIN,
                "preflight from an unknown origin is not allowed",
                None,
            );
        }
        return preflight_response(origin.as_deref());
    }

    // The status endpoint is open: the tray shows it without a token.
    let is_status = method == Method::GET && uri.path() == routes::STATUS;
    // The previews are WebSockets, and a browser cannot set headers on a WebSocket handshake:
    // the token rides in the query string and the route's handler checks it. The bearer check
    // has to let the handshake through, or no editor can ever open a preview. The per-light feed
    // and the group preview are two of them; the host and origin checks above still apply to
    // all of them.
    let is_preview = method == Method::GET
        && (uri.path() == routes::PREVIEW
            || uri.path() == routes::PREVIEW_LIGHTS
            || uri.path() == routes::PREVIEW_GROUP);
    if !is_status && !is_preview {
        let presented = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(crate::token::bearer);
        match presented {
            None => {
                return error_response(
                    StatusCode::UNAUTHORIZED,
                    error_codes::UNAUTHORIZED,
                    "the API needs an Authorization: Bearer token",
                    cors_origin,
                );
            }
            Some(presented) => {
                if !crate::token::constant_time_eq(presented, &app.token) {
                    return error_response(
                        StatusCode::UNAUTHORIZED,
                        error_codes::UNAUTHORIZED,
                        "the API token is not valid",
                        cors_origin,
                    );
                }
            }
        }
    }

    let mut response = next.run(request).await;
    if origin_allowed_here_val {
        let origin = origin.unwrap_or_default();
        add_cors(&mut response, &origin);
    }
    response
}

/// The preflight answer for an allowed origin.
fn preflight_response(origin: Option<&str>) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    if let Some(origin) = origin {
        if let Ok(value) = HeaderValue::from_str(origin) {
            response.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
            response.headers_mut().insert(header::VARY, HeaderValue::from_static("Origin"));
            response.headers_mut().insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("authorization, content-type"),
            );
            response.headers_mut().insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, OPTIONS"),
            );
            response.headers_mut().insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        }
    }
    response
}

/// The token the preview WebSocket takes as `?token=`.
pub fn preview_token(query: Option<&str>) -> Option<&str> {
    let query = query?;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=')?;
        if key == consts::PREVIEW_TOKEN_QUERY {
            return Some(value);
        }
    }
    None
}

/// A body that is only ever used for an error.
pub type EmptyBody = Body;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_check_follows_the_spine_list() {
        assert!(origin_allowed("http://tauri.localhost"));
        assert!(origin_allowed("tauri://localhost"));
        assert!(!origin_allowed("https://evil.example"));
        assert!(!origin_allowed(""));
        // The capture origin is never in the spine list.
        assert!(!origin_allowed("http://127.0.0.1:4310"));
    }

    #[test]
    fn the_capture_origin_is_allowed_only_with_fakes() {
        // The spine origins stay allowed with or without fakes.
        assert!(origin_allowed_with_fakes(false, "http://tauri.localhost"));
        assert!(origin_allowed_with_fakes(true, "http://tauri.localhost"));
        assert!(!origin_allowed_with_fakes(true, "https://evil.example"));
        // The capture origin follows the fakes gate: the process-level
        // `capture_origin_allowed` also needs the debug test port and a debug
        // build, so with no test port set it stays refused even with fakes.
        assert!(!origin_allowed_with_fakes(false, "http://127.0.0.1:4310"));
        assert!(!origin_allowed_with_fakes(true, "http://127.0.0.1:4310"));
    }

    #[test]
    fn host_check_follows_the_spine_list() {
        assert!(host_allowed("127.0.0.1:9430"));
        assert!(host_allowed("localhost:9430"));
        assert!(!host_allowed("evil.example"));
        assert!(!host_allowed("127.0.0.1:9999"));
    }

    #[test]
    fn preview_token_is_read_from_the_query() {
        assert_eq!(preview_token(Some("token=abc")), Some("abc"));
        assert_eq!(preview_token(Some("x=1&token=abc&y=2")), Some("abc"));
        assert_eq!(preview_token(Some("x=1")), None);
        assert_eq!(preview_token(None), None);
    }
}
