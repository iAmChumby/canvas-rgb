//! One request's save-and-apply unit, run on a task of its own.

use std::future::Future;

use crate::api::ApiFailure;

/// Runs a unit that must finish once it has started (a save and the apply that follows it) on a
/// task of its own, and lets the request wait for its answer.
///
/// A client that goes away drops only the wait: the unit keeps the locks it took and finishes its
/// save and its apply. A panic or a cancelled runtime still answers the waiting request with an
/// error. Nothing here takes a lock.
///
/// Lock order stays what each route takes today: the scene lock, then the draft gate, then the
/// store writer, then the store. No lock is held by the caller while it waits here, so a unit
/// that waits on a lock cannot deadlock with the request that started it.
///
/// Quit and safe start: a unit already running at quit finishes its store work, and the apply
/// steps skip the lights once `App::quitting` is true; safe start keeps deciding through
/// `scenes::safe_mode` and `App::effective_output` as every apply does.
pub(crate) async fn on_its_own<T, E, Fut>(what: &'static str, unit: Fut) -> Result<T, E>
where
    T: Send + 'static,
    E: From<ApiFailure> + Send + 'static,
    Fut: Future<Output = Result<T, E>> + Send + 'static,
{
    let task = tokio::spawn(unit);
    match task.await {
        Ok(result) => result,
        Err(e) if e.is_panic() => {
            let payload = e.into_panic();
            Err(ApiFailure::internal(format!(
                "{what} stopped: {}",
                crate::panic_payload_text(&payload)
            ))
            .into())
        }
        Err(e) => Err(ApiFailure::internal(format!("{what} did not finish: {e}")).into()),
    }
}
