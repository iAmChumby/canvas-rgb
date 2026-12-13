//! The router's time and concurrency bounds (#636).
//!
//! The router had only the guard and scrub layers: a handler waiting on something that
//! never answers, or a request whose body never finishes, held a connection and a task
//! without end. Two bounds close that:
//!
//! - **A time bound per request** ([`REQUEST_TIMEOUT`]). A handler that has not answered
//!   within it is dropped — its future, so every lock and permit it holds — and the client
//!   gets a clear error in the API's own JSON shape. The body side of a slow sender is
//!   covered here too: axum runs every extractor inside the handler's future, so a body the
//!   client never finishes parks inside the bound. The head side is covered one layer below,
//!   at the listener: every connection's HTTP/1 header read and the protocol-probe read before
//!   it carry [`crate::api::serve::HEADER_READ_TIMEOUT`] (10 s), so a client that connects and
//!   never finishes a head is cut by [`crate::api::serve::serve`] rather than held for ever.
//! - **A concurrency cap** ([`MAX_CONCURRENT_REQUESTS`]). When the cap is full the next
//!   request is answered at once with `daemon_busy` (`Retry-After: 1`), the way the preview
//!   routes answer when both render slots are busy. There is no queue: a queued pile is the
//!   bug. The cap is taken inside the auth guard, so a request the guard refuses never
//!   holds a permit, and `GET /status` is outside it: the tray's health check is that route
//!   (any failure makes the tray say the daemon is offline) and the editor reads its only
//!   503 as the render engine not answering (`app/web/src/lib/errors.ts`), so a busy daemon
//!   must not look like a broken engine. The status route keeps the time bound.
//!
//! A WebSocket connection is one request only for its handshake: the socket's session runs
//! in a task of its own (axum's `WebSocketUpgrade::on_upgrade` spawns it), so the
//! handshake's bound never cuts the socket, and the cap's permit is handed back when the
//! handshake response is produced, not for the socket's life. The socket's own sends are
//! already bounded (#630).

use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use canvas_proto::api::routes;
use std::sync::Arc;
use std::time::Duration;

use crate::state::App;

/// The default bound on one request: a handler that has not answered within it is dropped
/// and the client gets a `request_timeout` error.
///
/// 60 s is above every bound the handler itself can wait out, so the client gets the
/// specific error instead of this generic one: the service pipe's own exchange limit is 10 s
/// and a fan write under the fans lock is bounded at 5 s (#628), a stalled OpenRGB reply is
/// 5 s and a worst-case zone resize waits out four of them (20 s, the editor's own 30 s
/// deadline for that route), a device rescan answers within 25 s, a peripheral read within
/// about 15 s, and a chain commit within about 20 s on a stalled link. It is also above the
/// editor's own 10 s default deadline, so a request the editor gives up on still frees its
/// handler here. The routes whose legitimate work can take longer than this are exempt:
/// see [`exempt_from_timeout`].
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// How many requests may run at once. When the cap is full the next request is answered
/// `daemon_busy` at once, never queued.
///
/// 48 is well above the editor's normal use: one load sends 10 requests at once
/// (`app/web/src/lib/store.ts` `refreshAll`), the 1 s fast tick sends 2 and the 4 s slow
/// tick sends 8, the shell asks for the peripheral count every 10 s, the effects library
/// keeps 2 thumbnails in flight, and a peripherals read keeps its stage poll going; a second
/// window or a reload while the first's requests are still out roughly doubles the burst, to
/// about 20-27 at once. 48 leaves room for that and for the tray and the command line, and
/// is still small enough that a pile of stalled requests hits it: with the time bound
/// above, a stalled permit drains within about 60 s, so the daemon frees up on its own.
/// `GET /status` (one of the load's ten) is outside the cap — see [`exempt_from_cap`] — so
/// the health read always answers whatever the cap is doing.
pub const MAX_CONCURRENT_REQUESTS: usize = 48;

/// The error code of the time bound.
///
/// The spine (`canvas_proto::api::error_codes`) holds every code that crosses an area
/// boundary and may not be edited by a builder, so this code lives here until the owner
/// moves it. It names a status of its own: 503, because the daemon is the direct server and
/// never a gateway — 504 is for an upstream that did not answer, and the handler that
/// stalled is the daemon's own work.
pub const REQUEST_TIMEOUT_CODE: &str = "request_timeout";

/// The error code of the concurrency cap. Same spine rule as [`REQUEST_TIMEOUT_CODE`].
///
/// 503 with `Retry-After`, not 429: the cap is a limit on requests running at the same
/// moment, not on how many a client may send per interval, and 503 with `Retry-After` is
/// what the preview routes already answer when both render slots are busy, which the editor
/// already reads (`app/web/src/lib/api.ts`).
pub const BUSY_CODE: &str = "daemon_busy";

/// How soon a client that got `daemon_busy` should try again, in seconds. The editor reads
/// it from the header (`Retry-After`).
const BUSY_RETRY_AFTER: u64 = 1;

/// The router's time bound and concurrency cap, applied to every request the guard let
/// through.
///
/// The cap is taken before anything runs: a request that finds the cap full is answered at
/// once and never reaches a handler. The permit is held for as long as the handler future
/// runs — for a WebSocket it ends with the handshake, because the socket's session is
/// spawned by the upgrade, not run by the handler future.
pub async fn bounds(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let cap_exempt = exempt_from_cap(&method, &path);
    let timeout_exempt = exempt_from_timeout(&method, &path);
    let _permit = if cap_exempt {
        None
    } else {
        match app.request_slots.try_acquire() {
            Ok(permit) => Some(permit),
            Err(_) => return busy_response(),
        }
    };
    if timeout_exempt {
        return next.run(request).await;
    }
    match tokio::time::timeout(REQUEST_TIMEOUT, next.run(request)).await {
        Ok(response) => response,
        Err(_) => timeout_response(),
    }
}

/// The answer to a request whose handler did not finish within [`REQUEST_TIMEOUT`]. The
/// handler future is dropped with the bound, so its locks and permits are given back; work
/// it had already put on a task of its own (a chain commit, a readback) keeps running and
/// answers nobody.
fn timeout_response() -> Response {
    crate::api::scrub_errors::error_body(
        StatusCode::SERVICE_UNAVAILABLE,
        REQUEST_TIMEOUT_CODE,
        &format!(
            "this request did not finish within {} seconds and was given up on",
            REQUEST_TIMEOUT.as_secs()
        ),
    )
}

/// The answer to a request that arrived while the cap was full. It is answered at once: the
/// daemon never queues a request without bound.
fn busy_response() -> Response {
    let mut response = crate::api::scrub_errors::error_body(
        StatusCode::SERVICE_UNAVAILABLE,
        BUSY_CODE,
        &format!(
            "the daemon is already serving {MAX_CONCURRENT_REQUESTS} requests; try again shortly"
        ),
    );
    if let Ok(value) = HeaderValue::from_str(&BUSY_RETRY_AFTER.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

/// The routes the concurrency cap does not count, decided route by route through
/// `router()`.
///
/// `GET /api/v1/status` is the one: it is the tray's health check
/// (`app/src-tauri/src/tray.rs` `poll` — any failure there makes the tray say the daemon is
/// offline) and the editor reads its only 503 as the render engine not answering
/// (`app/web/src/lib/errors.ts` `daemonFault`), so a busy daemon must answer 200 here and
/// look like what it is: up and busy. The route keeps its time bound. Everything else that
/// polls with a token (the editor's every-second status and fans, the tray's effects and
/// fans reads) is one or two requests a second and stays under the cap: a full cap means 48
/// requests are already in flight, which no normal polling reaches.
fn exempt_from_cap(method: &Method, path: &str) -> bool {
    method == Method::GET && path == routes::STATUS
}

/// The routes a request time bound would cut while their work is still going, decided
/// route by route through `router()`. Each exempt route's wait is already bounded by
/// something of its own, and a bound here would answer a generic timeout where the client
/// today gets the specific answer: the bundle write's read-and-zip runs on the blocking
/// pool bounded by the disk (#631, the command line gives it 120 s), the config import's
/// three whole-config writes, reload and apply run there too (#241), the effect import is
/// held to its own budgets (#667), an effect thumbnail waits at most two 30 s renders ahead
/// of its own (#58), and the update install's pipe exchange is bounded at 110 s by the pipe
/// client itself (#628, the tray gives the route 120 s).
///
/// Everything else runs under [`REQUEST_TIMEOUT`]. The WebSocket upgrades
/// (`routes::PREVIEW`, `routes::PREVIEW_LIGHTS`, `routes::PREVIEW_GROUP`) keep the default
/// bound on their handshake — the handler returns the 101 at once — and their sockets are
/// never covered by it: axum's `on_upgrade` runs the session in a task of its own, outside
/// this middleware. `routes::CONFIG_EXPORT` keeps the default bound too: its slowest wait
/// is the pipe's own 10 s exchange (#628) or the 5 s bound under the fans lock (#225).
fn exempt_from_timeout(method: &Method, path: &str) -> bool {
    if path == routes::DIAG_BUNDLE || path == routes::CONFIG_IMPORT || path == routes::EFFECTS_IMPORT
    {
        return true;
    }
    if path == routes::UPDATE_INSTALL {
        return true;
    }
    // The thumbnail route: `GET /api/v1/effects/{id}/thumbnail`. A bare id that happens to
    // read "thumbnail" is the effect route, not this one, so the shape is checked with the
    // separating slash.
    if method == Method::GET && path.strip_prefix(routes::EFFECTS).is_some_and(|rest| {
        rest.strip_prefix('/')
            .is_some_and(|rest| rest.contains('/') && rest.ends_with("/thumbnail"))
    }) {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(path: &str) -> bool {
        exempt_from_timeout(&Method::GET, path)
    }

    fn post(path: &str) -> bool {
        exempt_from_timeout(&Method::POST, path)
    }

    #[test]
    fn the_bundle_import_and_update_routes_are_exempt() {
        assert!(get(routes::DIAG_BUNDLE));
        assert!(post(routes::DIAG_BUNDLE));
        assert!(post(routes::CONFIG_IMPORT));
        assert!(post(routes::EFFECTS_IMPORT));
        assert!(post(routes::UPDATE_INSTALL));
    }

    #[test]
    fn the_thumbnail_route_is_exempt_and_an_effect_named_thumbnail_is_not() {
        assert!(get("/api/v1/effects/warm-glow/thumbnail"));
        // An effect whose id is "thumbnail" is the effect route: it keeps the default bound.
        assert!(!get("/api/v1/effects/thumbnail"));
        // The route is a GET; a write to the same shape is not the thumbnail route.
        assert!(!post("/api/v1/effects/warm-glow/thumbnail"));
    }

    #[test]
    fn the_status_route_is_outside_the_cap() {
        assert!(exempt_from_cap(&Method::GET, routes::STATUS));
        assert!(!exempt_from_cap(&Method::POST, routes::STATUS), "only the health GET");
        assert!(!exempt_from_cap(&Method::GET, routes::ABOUT), "the status route only");
    }

    #[test]
    fn every_other_route_keeps_the_default_bound() {
        assert!(!get(routes::STATUS));
        assert!(!get(routes::CONFIG_EXPORT));
        assert!(!get(routes::PREVIEW));
        assert!(!get(routes::PREVIEW_LIGHTS));
        assert!(!get(routes::PREVIEW_GROUP));
        assert!(!post("/api/v1/diag/fail-sensor"));
        assert!(!get(routes::DEVICES));
    }
}
