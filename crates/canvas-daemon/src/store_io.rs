//! Persisting the store without blocking a runtime worker (#241).
//!
//! A handler used to take `app.store.write()`, change it, and call a `save_*` method while
//! still holding the guard. Those methods do synchronous file I/O (temp file, flush, `sync_all`,
//! rename). A slow or stalled disk therefore held a Tokio worker *and* the store lock: every
//! reader, including `GET /api/v1/settings`, waited for the write to finish while the port kept
//! listening. That is the "Daemon connecting" hang in #241.
//!
//! The helpers here split the old block in two, and the store lock is free while `spawn_blocking`
//! writes. [`store_save`] and [`store_publish`] change a copy, write the copy, and swap it in only
//! after the write succeeded (#473). [`store_save_rolled`] changes memory first and puts it back
//! when the write fails, for the routes that need the old value to do that. [`store_edit`] covers
//! the mutations that do not write at all.
//!
//! Three rules hold for every helper, and `docs/bug-classes/blocking-io.md` names them:
//!
//! 1. **Read-modify-write is atomic.** The per-App writer mutex is taken first and held to the
//!    commit, and the closure that decides what to change runs after it. A route finds its target
//!    (a light by id, a preset by name, the `expected` props) *inside* that closure, never before
//!    it, so two requests cannot both start from the same old value.
//! 2. **A save outlives its caller.** Once the mutation has run, the write, the commit and the
//!    rollback run in a spawned task that owns the writer guard. A client that drops mid-save
//!    (the editor aborts a fetch during exactly the stall this module is for) cannot leave memory
//!    changed and disk not, and a following save cannot start while that write is still on its
//!    blocking thread: no two writes to one target overlap.
//! 3. **A reader never waits for the disk.** The store lock is held only for the in-memory change
//!    and the commit. With [`store_save_rolled`] there is a read window: a `GET` can see state
//!    that a failed save then rolls back. [`store_save`] and [`store_publish`] have none.

use std::sync::Arc;

use crate::api::ApiFailure;
use crate::state::App;
use crate::storage::Store;

/// What a caller sees when the detached save task itself died (a panic, a cancelled runtime).
fn task_failed(e: &tokio::task::JoinError) -> String {
    format!("the store write did not finish: {e}")
}

/// Changes a copy of the store, writes it off the runtime worker, and publishes it only after the
/// write succeeded: a failed save leaves memory as the disk is.
///
/// `mutate` runs under the writer mutex, so it may read the store and decide what to change in one
/// step. `save` runs on a blocking thread against the changed copy and reports its own failure, so
/// each caller keeps its current error text. A `save` that acts on the outside world (the engine)
/// does so here, under the writer mutex, for both outcomes.
pub(crate) async fn store_save<T: Send + 'static>(
    app: &Arc<App>,
    mutate: impl FnOnce(&mut Store) -> Result<T, ApiFailure>,
    save: impl FnOnce(&mut Store) -> Result<(), ApiFailure> + Send + 'static,
) -> Result<T, ApiFailure> {
    let writer = Arc::clone(&app.store_writer).lock_owned().await;
    let mut next = app.store.read().await.clone();
    let value = mutate(&mut next)?;
    // No await between here and the spawn's own work: a caller that goes away cannot stop the
    // write and the publish that follows it.
    let app = Arc::clone(app);
    let task = tokio::spawn(async move {
        let _writer = writer;
        let written = tokio::task::spawn_blocking(move || {
            let result = save(&mut next);
            (result, next)
        })
        .await;
        match written {
            Ok((Ok(()), next)) => {
                *app.store.write().await = next;
                Ok(value)
            }
            Ok((Err(e), _)) => Err(e),
            Err(e) => Err(ApiFailure::internal(task_failed(&e))),
        }
    });
    task.await.unwrap_or_else(|e| Err(ApiFailure::internal(task_failed(&e))))
}

/// Like [`store_save`], with a rollback for a failed write.
///
/// `mutate` returns the answer and a context (the old values it put aside). If the write fails,
/// `failed` puts the context back under the store write lock and builds the route's error. The
/// rollback runs in the detached task, so a caller that went away still gets it.
pub(crate) async fn store_save_rolled<T: Send + 'static, C: Send + 'static>(
    app: &Arc<App>,
    mutate: impl FnOnce(&mut Store) -> Result<(T, C), ApiFailure>,
    save: impl FnOnce(&mut Store) -> std::io::Result<()> + Send + 'static,
    failed: impl FnOnce(C, &mut Store, std::io::Error, &T) -> ApiFailure + Send + 'static,
) -> Result<T, ApiFailure> {
    let writer = Arc::clone(&app.store_writer).lock_owned().await;
    let (value, context, mut snapshot) = {
        let mut store = app.store.write().await;
        let (value, context) = mutate(&mut store)?;
        (value, context, store.clone())
    };
    let app = Arc::clone(app);
    let task = tokio::spawn(async move {
        let _writer = writer;
        let written = tokio::task::spawn_blocking(move || {
            let result = save(&mut snapshot);
            (result, snapshot)
        })
        .await;
        let error = match written {
            Ok((Ok(()), snapshot)) => {
                *app.store.write().await = snapshot;
                None
            }
            Ok((Err(e), _)) => Some(e),
            Err(e) => Some(std::io::Error::other(task_failed(&e))),
        };
        if let Some(error) = error {
            let mut store = app.store.write().await;
            return Err(failed(context, &mut store, error, &value));
        }
        Ok(value)
    });
    task.await.unwrap_or_else(|e| Err(ApiFailure::internal(task_failed(&e))))
}

/// Changes a copy of the store, writes the copy, and publishes it only after the write succeeded.
///
/// `edit` runs on a clone, under the writer mutex, and reads whatever it needs from that clone.
/// `save` runs on a blocking thread against the changed clone and the answer `edit` gave. When
/// `save` fails the live store was never touched, so there is nothing to roll back and no reader
/// ever saw the change. Use it where memory ahead of the disk is wrong: state the daemon acts on
/// (peripheral access, display configs, a light's arrangement).
pub(crate) async fn store_publish<T: Send + 'static>(
    app: &Arc<App>,
    edit: impl FnOnce(&mut Store) -> Result<T, ApiFailure>,
    save: impl FnOnce(&Store, &T) -> Result<(), ApiFailure> + Send + 'static,
) -> Result<T, ApiFailure> {
    let writer = Arc::clone(&app.store_writer).lock_owned().await;
    let mut next = app.store.read().await.clone();
    let value = edit(&mut next)?;
    let app = Arc::clone(app);
    let task = tokio::spawn(async move {
        let _writer = writer;
        let written = tokio::task::spawn_blocking(move || {
            let result = save(&next, &value);
            (result, next, value)
        })
        .await;
        match written {
            Ok((Ok(()), next, value)) => {
                *app.store.write().await = next;
                Ok(value)
            }
            Ok((Err(e), _, _)) => Err(e),
            Err(e) => Err(ApiFailure::internal(task_failed(&e))),
        }
    });
    task.await.unwrap_or_else(|e| Err(ApiFailure::internal(task_failed(&e))))
}

/// A store mutation that does no file I/O, serialised with the save helpers.
///
/// It takes the writer mutex first, the same order as the saves, so a change made here cannot be
/// overwritten when a save that snapshotted an older store commits.
pub(crate) async fn store_edit<T>(app: &Arc<App>, edit: impl FnOnce(&mut Store) -> T) -> T {
    let _writer = app.store_writer.lock().await;
    edit(&mut *app.store.write().await)
}
