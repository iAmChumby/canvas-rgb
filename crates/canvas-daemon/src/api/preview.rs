//! `GET /api/v1/preview`: the editor's WebSocket.
//!
//! Binary messages: `u16 LE width, u16 LE height, width*height*3 RGB bytes`, at most
//! `PREVIEW_MAX_FPS`. The WebSocket takes the token as `?token=` because a browser
//! cannot set headers on a WebSocket handshake.
//!
//! Without a query the socket streams the running effect from the main engine. With
//! `?stack=1` it streams the stack preview engine instead (D95.4.4): a second engine with no
//! device sink, so what the builder shows never reaches a light.
//!
//! `GET /api/v1/preview/group` streams one group's own picture (#378); see [`preview_group`].
//!
//! Each preview sink is registered only while at least one subscriber is connected, so the
//! engine parks when the editor window is closed. Every plain socket gets each picture (#831). The
//! stack preview serves the one page that builds the stack, so only one `?stack=1` socket streams
//! at a time: a second one is closed with code 1013 and a reason the page can show, rather than
//! taking the frames of the socket already open.

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

use crate::state::{App, WebsocketPreview};

/// The query a preview socket carries: the token (a browser cannot set a header on the
/// handshake) and `stack=1` for the preview engine.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct PreviewQuery {
    #[serde(default)]
    pub token: Option<String>,
    /// Any of `1` or `true` streams the stack preview engine.
    #[serde(default)]
    pub stack: Option<String>,
}

/// `GET /api/v1/preview`.
pub async fn preview(
    State(app): State<Arc<App>>,
    Query(query): Query<PreviewQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(presented) = query.token.as_deref() else {
        return crate::api::ApiFailure::new(
            axum::http::StatusCode::UNAUTHORIZED,
            canvas_proto::api::error_codes::UNAUTHORIZED,
            "the preview needs a token",
        )
        .into_response();
    };
    if !crate::token::constant_time_eq(presented, &app.token) {
        return crate::api::ApiFailure::new(
            axum::http::StatusCode::UNAUTHORIZED,
            canvas_proto::api::error_codes::UNAUTHORIZED,
            "the API token is not valid",
        )
        .into_response();
    }
    let stack = query
        .stack
        .as_deref()
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    // The stack preview's engine is made now when the builder opens its socket first.
    let engine = if stack {
        Some(app.stack_preview_engine().await)
    } else {
        None
    };
    upgrade.on_upgrade(move |socket| run(socket, app, engine))
}

/// The socket's place in the preview registry and the engine's sink, for as long as the session
/// lasts. Both are state tokens taken when the socket opens and given back at the end of
/// [`run`]; a session whose task is dropped early would otherwise leave the engine rendering for
/// nobody, so the drop is what releases them.
struct Session<'a> {
    engine: &'a Arc<dyn canvas_proto::traits::Engine>,
    subscribers: &'a crate::state::PreviewRegistry,
    /// A plain socket's place among the others, once it has one. A stack socket has none.
    joined: Option<(&'a crate::state::PreviewFan, u64)>,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.subscribers.unsubscribe();
        if let Some((fan, id)) = self.joined {
            fan.leave(self.engine.as_ref(), id);
        } else if self.subscribers.subscribers() == 0 {
            // The last subscriber left: the engine parks again.
            self.engine.set_preview(None);
        }
    }
}

/// The preview session.
async fn run(mut socket: WebSocket, app: Arc<App>, stack_engine: Option<Arc<dyn canvas_proto::traits::Engine>>) {
    let (engine, subscribers): (Arc<dyn canvas_proto::traits::Engine>, &crate::state::PreviewRegistry) =
        match &stack_engine {
            Some(engine) => (Arc::clone(engine), &app.stack_subs),
            None => (Arc::clone(&app.engine), &app.preview_subs),
        };
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(u32, u32, Vec<u8>)>(4);
    let sink = Arc::new(WebsocketPreview::new(tx));
    let count = subscribers.subscribe();
    let mut session = Session { engine: &engine, subscribers, joined: None };
    // The stack preview engine has one sink. A second `?stack=1` socket would take the frames of
    // the socket already streaming, so it is refused with a close the page can show, and the
    // first one keeps its sink. Plain sockets share theirs.
    if stack_engine.is_some() && count > 1 {
        // Release this refused socket's subscriber slot before sending the close frame, and bound
        // the send so a peer that never reads cannot hold the session or the task.
        drop(session);
        let close = Message::Close(Some(CloseFrame {
            code: 1013,
            reason: "another stack preview is open; close it first".into(),
        }));
        let _ = send_in_time(&mut socket, &app, close).await;
        tracing::info!("a second stack preview socket was refused");
        return;
    }
    if stack_engine.is_some() {
        engine.set_preview(Some(sink));
    } else {
        session.joined = Some((app.preview_fan.as_ref(), app.preview_fan.join(engine.as_ref(), sink)));
    }
    tracing::info!(stack = stack_engine.is_some(), "the editor preview connected");

    // The engine's own rate is the cap: it submits at `PREVIEW_MAX_FPS` at most, which is the
    // same figure the socket promises, so the socket forwards every frame it is handed.
    loop {
        tokio::select! {
            // Forward the frames to the editor.
            frame = rx.recv() => {
                let Some((width, height, rgb)) = frame else {
                    break;
                };
                let mut payload = bytes::BytesMut::with_capacity(4 + rgb.len());
                payload.extend_from_slice(&(width as u16).to_le_bytes());
                payload.extend_from_slice(&(height as u16).to_le_bytes());
                payload.extend_from_slice(&rgb);
                if !send_in_time(&mut socket, &app, Message::Binary(payload.freeze())).await {
                    break;
                }
            }
            // The client may close or ping.
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(_))) => {}
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }

    // `session` gives the registry place and the engine's sink back here: the loop's breaks,
    // an error, and a dropped task all release them the same way.
    tracing::info!(stack = stack_engine.is_some(), "the editor preview disconnected");
}

// ---------------------------------------------------------------- the per-light feed

/// The query the lights socket carries: the token, as for [`preview`].
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LightsQuery {
    #[serde(default)]
    pub token: Option<String>,
}

/// `GET /api/v1/preview/lights`.
///
/// The first message is JSON mapping a `u16` index to a light id; it is sent again whenever the
/// scene or the lights change. Then binary messages: per light a `u16 LE` index, a `u16 LE` LED
/// count and that many RGB triples, at most 15 a second (the engine's rate).
pub async fn preview_lights(
    State(app): State<Arc<App>>,
    Query(query): Query<LightsQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(presented) = query.token.as_deref() else {
        return crate::api::ApiFailure::new(
            axum::http::StatusCode::UNAUTHORIZED,
            canvas_proto::api::error_codes::UNAUTHORIZED,
            "the light preview needs a token",
        )
        .into_response();
    };
    if !crate::token::constant_time_eq(presented, &app.token) {
        return crate::api::ApiFailure::new(
            axum::http::StatusCode::UNAUTHORIZED,
            canvas_proto::api::error_codes::UNAUTHORIZED,
            "the API token is not valid",
        )
        .into_response();
    }
    // The place is taken before the upgrade, so a full feed is answered as a plain 503 the page can
    // read. The guard is dropped when the session ends however it ends, or when the upgrade fails.
    let Some(watch) = crate::scenes::LightWatch::join(&app) else {
        return crate::api::ApiFailure::service_unavailable(format!(
            "{} editor windows already watch the lights; close one first",
            crate::scenes::LIGHT_FEED_MAX_WATCHERS
        ))
        .into_response();
    };
    upgrade.on_upgrade(move |socket| run_lights(socket, app, watch))
}

/// The light ids by index, in the order of `lights.json`.
async fn light_index(app: &App) -> Vec<String> {
    app.store.read().await.lights.lights.iter().map(|l| l.id.clone()).collect()
}

/// The index message: `{"0":"<light id>","1":...}`.
pub fn index_message(ids: &[String]) -> String {
    let map: std::collections::BTreeMap<String, &String> =
        ids.iter().enumerate().map(|(i, id)| (i.to_string(), id)).collect();
    serde_json::to_string(&map).unwrap_or_else(|_| "{}".into())
}

/// One binary message for `frame`. A light the index does not hold is left out; the second value
/// says one was, so the index is sent again first.
pub fn encode_light_frame(
    frame: &canvas_proto::traits::LightFrame,
    ids: &[String],
) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut missing = false;
    for (id, colors) in &frame.lights {
        let Some(index) = ids.iter().position(|known| known == id) else {
            missing = true;
            continue;
        };
        let count = colors.len().min(usize::from(u16::MAX));
        out.extend_from_slice(&(index as u16).to_le_bytes());
        out.extend_from_slice(&(count as u16).to_le_bytes());
        for color in &colors[..count] {
            out.extend_from_slice(&[color.r, color.g, color.b]);
        }
    }
    (out, missing)
}

/// Sends `message`, giving up on a window that does not take it within the feed's send timeout.
/// `false` when the window is gone or too slow to keep.
async fn send_in_time(socket: &mut WebSocket, app: &App, message: Message) -> bool {
    match tokio::time::timeout(app.scene.feed.send_timeout(), socket.send(message)).await {
        Ok(sent) => sent.is_ok(),
        Err(_) => {
            tracing::info!("a preview window did not read; it was dropped");
            false
        }
    }
}

async fn run_lights(mut socket: WebSocket, app: Arc<App>, mut watch: crate::scenes::LightWatch) {
    let mut changed = app.scene.subscribe();
    let mut ids = light_index(&app).await;
    tracing::info!("the light preview connected");
    let mut resend = true;
    loop {
        if resend {
            resend = false;
            if !send_in_time(&mut socket, &app, Message::Text(index_message(&ids).into())).await {
                break;
            }
        }
        tokio::select! {
            frame = watch.recv() => match frame {
                Ok(frame) => {
                    let (mut payload, missing) = encode_light_frame(&frame, &ids);
                    if missing {
                        // A light the index lacks: a new one. Say so before the frame that names it.
                        ids = light_index(&app).await;
                        if !send_in_time(&mut socket, &app, Message::Text(index_message(&ids).into())).await {
                            break;
                        }
                        payload = encode_light_frame(&frame, &ids).0;
                    }
                    if !payload.is_empty()
                        && !send_in_time(&mut socket, &app, Message::Binary(payload.into())).await
                    {
                        break;
                    }
                }
                // A slow socket skips ahead; the engine's next frame is the newest one.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
            woke = changed.changed() => {
                if woke.is_err() {
                    break;
                }
                ids = light_index(&app).await;
                resend = true;
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
        }
    }
    // `watch` gives the place back when it drops, here or if this task is cancelled or panics.
    tracing::info!("the light preview disconnected");
}

// ---------------------------------------------------------------- the group's picture (#378)

/// The query the group socket carries: the token, as for [`preview`], and the group's id.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct GroupQuery {
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
}

/// The close code and text a socket gets when a newer group socket takes the place.
pub const GROUP_TAKEN_CODE: u16 = 1013;
pub const GROUP_TAKEN_REASON: &str = "another group preview took over";

/// `GET /api/v1/preview/group?group=<id>&token=<token>`.
///
/// Binary messages in the format of [`preview`]: `u16 LE width, u16 LE height, width*height*3 RGB
/// bytes`, the group's own canvas times its brightness, at most `PREVIEW_MAX_FPS` a second. The
/// token is checked as the other preview sockets check it, and before anything about the group is
/// said, so a caller without the token learns nothing of the scene.
///
/// An id the active scene does not hold is refused as a plain 404 before the upgrade. There is one
/// place for a group socket and the newest socket takes it: the one before it is closed with
/// [`GROUP_TAKEN_CODE`], so a page that opens group B before its socket for group A has closed is
/// not refused. Closing the last socket stops the engine's tap.
pub async fn preview_group(
    State(app): State<Arc<App>>,
    Query(query): Query<GroupQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(presented) = query.token.as_deref() else {
        return crate::api::ApiFailure::new(
            axum::http::StatusCode::UNAUTHORIZED,
            canvas_proto::api::error_codes::UNAUTHORIZED,
            "the group preview needs a token",
        )
        .into_response();
    };
    if !crate::token::constant_time_eq(presented, &app.token) {
        return crate::api::ApiFailure::new(
            axum::http::StatusCode::UNAUTHORIZED,
            canvas_proto::api::error_codes::UNAUTHORIZED,
            "the API token is not valid",
        )
        .into_response();
    }
    let Some(group) = query.group.filter(|g| !g.is_empty()) else {
        return crate::api::ApiFailure::validation(format!(
            "the group preview needs a ?{}= group id",
            canvas_proto::consts::GROUP_PREVIEW_QUERY
        ))
        .into_response();
    };
    let known = {
        let store = app.store.read().await;
        crate::scenes::active_scene(&store.scenes).groups.iter().any(|g| g.id == group)
    };
    if !known {
        return crate::api::ApiFailure::not_found(format!("the active scene has no group {group:?}"))
            .into_response();
    }
    upgrade.on_upgrade(move |socket| run_group(socket, app, group))
}

/// The place a group socket holds, given back when this drops however the socket's task ends.
struct GroupSession {
    app: Arc<App>,
    id: u64,
}

impl Drop for GroupSession {
    fn drop(&mut self) {
        self.app.group_preview.release(self.app.engine.as_ref(), self.id);
    }
}

async fn run_group(mut socket: WebSocket, app: Arc<App>, group: String) {
    // A bounded queue of 4 pictures between the engine and this task. The engine's side never
    // waits: a full queue drops the newest picture (`WebsocketPreview::submit`), the same policy
    // as the effects preview.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(u32, u32, Vec<u8>)>(4);
    let sink = Arc::new(WebsocketPreview::new(tx));
    let (id, mut taken) = app.group_preview.take(app.engine.as_ref(), group.clone(), sink);
    let _session = GroupSession { app: Arc::clone(&app), id };
    tracing::info!(group = %group, "the group preview connected");

    loop {
        tokio::select! {
            frame = rx.recv() => {
                let Some((width, height, rgb)) = frame else { break };
                let mut payload = bytes::BytesMut::with_capacity(4 + rgb.len());
                payload.extend_from_slice(&(width as u16).to_le_bytes());
                payload.extend_from_slice(&(height as u16).to_le_bytes());
                payload.extend_from_slice(&rgb);
                // A window that does not read is dropped, like the light feed's: it would
                // otherwise hold the place with a queue that only ever drops.
                if !send_in_time(&mut socket, &app, Message::Binary(payload.freeze())).await {
                    break;
                }
            }
            _ = &mut taken => {
                let close = Message::Close(Some(CloseFrame {
                    code: GROUP_TAKEN_CODE,
                    reason: GROUP_TAKEN_REASON.into(),
                }));
                let _ = send_in_time(&mut socket, &app, close).await;
                tracing::info!(group = %group, "a newer group preview took the place");
                break;
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
        }
    }
    // `_session` gives the place back here, and stops the engine's tap if this socket still held it.
    tracing::info!(group = %group, "the group preview disconnected");
}

#[cfg(test)]
mod light_feed_tests {
    use super::*;
    use canvas_proto::traits::LightFrame;
    use canvas_proto::Rgb8;

    #[test]
    fn the_index_maps_numbers_to_light_ids() {
        let ids = vec!["a#z0".to_string(), "b#z0".to_string()];
        let json: serde_json::Value = serde_json::from_str(&index_message(&ids)).unwrap();
        assert_eq!(json, serde_json::json!({ "0": "a#z0", "1": "b#z0" }));
    }

    #[test]
    fn a_frame_is_index_count_then_rgb_per_light() {
        let ids = vec!["a#z0".to_string(), "b#z0".to_string()];
        let frame = LightFrame {
            lights: vec![
                ("b#z0".into(), vec![Rgb8::new(1, 2, 3), Rgb8::new(4, 5, 6)]),
                ("a#z0".into(), vec![Rgb8::new(9, 8, 7)]),
            ],
        };
        let (bytes, missing) = encode_light_frame(&frame, &ids);
        assert!(!missing);
        assert_eq!(bytes, vec![1, 0, 2, 0, 1, 2, 3, 4, 5, 6, 0, 0, 1, 0, 9, 8, 7]);
    }

    #[test]
    fn a_light_the_index_lacks_is_left_out_and_reported() {
        let frame = LightFrame { lights: vec![("new#z0".into(), vec![Rgb8::WHITE])] };
        let (bytes, missing) = encode_light_frame(&frame, &["a#z0".to_string()]);
        assert!(bytes.is_empty() && missing);
    }
}
