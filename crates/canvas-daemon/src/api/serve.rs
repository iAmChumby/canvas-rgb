//! The daemon's HTTP listener (#636).
//!
//! `main` ran `axum::serve(listener, router)`. That builds hyper-util's connection with the
//! builder's defaults and offers no knob (axum-0.8.9/src/serve/mod.rs:389-415), and hyper's
//! header-read timer runs only when a timer is set on that builder: its 30 s default with no
//! timer is logged and dropped (hyper-1.12.0/src/common/time.rs:73-89). A client that opened a
//! connection to 127.0.0.1:9430 and never finished a request head therefore held its socket and
//! its task for ever. This module runs axum's accept loop with one difference: every
//! connection's builder carries [`HEADER_READ_TIMEOUT`] and the [`TokioTimer`] it needs, so a
//! head that is not complete in that time ends the connection.
//!
//! Everything else is axum's loop. Accept errors never end it: a connection error is retried at
//! once, any other is logged and retried after a second (axum-0.8.9/src/serve/listener.rs:30-37,
//! :140-158). One task serves each connection; the connection is the auto builder with
//! `serve_connection_with_upgrades`, which is what makes the preview WebSockets work
//! (axum-0.8.9/src/serve/mod.rs:389-396). This build has axum's `http1` feature and not `http2`,
//! so `main` offered HTTP/1 only and an HTTP/2 preface ended the connection
//! (hyper-util-0.1.21/src/server/conn/auto/mod.rs:583-709); this loop keeps that, and does not
//! enable hyper-util's `http2`. No socket option is set, as on `main` (`TCP_NODELAY` is opt-in
//! through `ListenerExt::tap_io`, src/serve/listener.rs:66-98), and the wrapper below forwards
//! vectored writes. `main` never called `with_graceful_shutdown`: aborting the loop stops
//! accepting and the connection tasks run to process exit, as before.
//!
//! `axum::serve` adds a `ConnectInfo` extension only for
//! `into_make_service_with_connect_info`; `main` passed the `Router`, and neither `ConnectInfo`
//! nor `peer_addr` appears anywhere under `crates/` or `app/`. The auth guard checks `Host`,
//! `Origin` and the bearer token (crates/canvas-daemon/src/auth.rs:94-193). This loop passes
//! the `Router` the same way.

use axum::Router;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::service::TowerToHyperService;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};

/// How long a client has to get its request head to the daemon.
///
/// 10 s is far above what a loopback client needs: the editor, the tray and the command line
/// all write a whole head in one write, and even a loaded machine delivers it in well under a
/// second. It is short enough that a pile of stuck connections drains in seconds rather than
/// holding the listener until the socket gives up. It sits with [`crate::api::bounds`]'s 60 s
/// request bound: this one covers the head, that one the handler and the body.
///
/// The same bound also covers the read hyper-util does before it knows which protocol a
/// connection speaks (see [`FirstHeadDeadline`]), so a client that connects and sends nothing
/// is cut too.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the loop waits after an accept error that is not a connection error, before it
/// accepts again. The same second axum's serve waits (axum-0.8.9/src/serve/listener.rs:157).
const ACCEPT_BACKOFF: Duration = Duration::from_secs(1);

/// The bytes hyper-util reads to tell HTTP/2's connection preface from an HTTP/1 request line
/// (hyper-util-0.1.21/src/server/conn/auto/mod.rs:305-379). [`FirstHeadDeadline`] stops
/// counting at it.
const VERSION_PROBE_BYTES: usize = 24;

/// Serves `router` on `listener` until the future is dropped, with [`HEADER_READ_TIMEOUT`] on
/// every connection's head.
///
/// The loop shape is axum's (`axum-0.8.9/src/serve/mod.rs:179-193`); it never returns, and an
/// accept error never ends it.
pub async fn serve(listener: TcpListener, router: Router) {
    loop {
        let (stream, remote_addr) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                if !is_connection_error(&e) {
                    tracing::error!(error = %e, "the API could not accept a connection");
                    tokio::time::sleep(ACCEPT_BACKOFF).await;
                }
                continue;
            }
        };
        tracing::trace!(%remote_addr, "the API accepted a connection");

        let router = router.clone();
        tokio::spawn(async move {
            let io = TokioIo::new(FirstHeadDeadline::new(stream));
            let service = TowerToHyperService::new(router);
            let mut builder = Builder::new(TokioExecutor::new());
            // Without the timer, hyper panics when a header timeout is configured
            // (hyper-1.12.0/src/common/time.rs:82-85).
            builder
                .http1()
                .header_read_timeout(HEADER_READ_TIMEOUT)
                .timer(TokioTimer::new());
            let connection = builder.serve_connection_with_upgrades(io, service);
            if let Err(e) = connection.await {
                tracing::trace!(error = %e, "the API connection ended");
            }
        });
    }
}

/// An accept error that is about the connection rather than the listener: the next accept can
/// be tried at once (axum-0.8.9/src/serve/listener.rs:160-167).
fn is_connection_error(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
    )
}

/// A bound on the read hyper-util does before an HTTP/1 connection exists.
///
/// hyper-util's auto builder reads up to 24 bytes to tell HTTP/2's preface from an HTTP/1
/// request line, and no timer covers that read
/// (hyper-util-0.1.21/src/server/conn/auto/mod.rs:305-379). hyper's own header-read timer is
/// armed only once the HTTP/1 connection is built (hyper-1.12.0/src/proto/h1/conn.rs:216-240),
/// so without this wrapper a client that connected and sent nothing, or only a prefix of the
/// HTTP/2 preface, would still be held for ever. The wrapper gives that read the same
/// [`HEADER_READ_TIMEOUT`] and stops counting after [`VERSION_PROBE_BYTES`], so a connection
/// that gets past the probe is left to hyper's own header timer, which covers the rest of the
/// head.
struct FirstHeadDeadline {
    stream: TcpStream,
    deadline: Option<Pin<Box<tokio::time::Sleep>>>,
    seen: usize,
}

impl FirstHeadDeadline {
    fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            deadline: Some(Box::pin(tokio::time::sleep(HEADER_READ_TIMEOUT))),
            seen: 0,
        }
    }
}

impl AsyncRead for FirstHeadDeadline {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        // Read first: bytes that arrived before the deadline are read even if the sleep is
        // already due, so a loaded runtime can never cut a request that did start.
        match Pin::new(&mut this.stream).poll_read(cx, buf) {
            Poll::Pending => {}
            Poll::Ready(result) => {
                if result.is_err() || buf.filled().len() == before {
                    // An error or EOF: the connection is over; nothing is left to bound.
                    this.deadline = None;
                } else {
                    this.seen += buf.filled().len() - before;
                    if this.seen >= VERSION_PROBE_BYTES {
                        this.deadline = None;
                    }
                }
                return Poll::Ready(result);
            }
        }
        if let Some(deadline) = this.deadline.as_mut() {
            if deadline.as_mut().poll(cx).is_ready() {
                this.deadline = None;
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "the request head did not start within {} seconds",
                        HEADER_READ_TIMEOUT.as_secs()
                    ),
                )));
            }
        }
        Poll::Pending
    }
}

impl AsyncWrite for FirstHeadDeadline {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().stream).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().stream).poll_write_vectored(cx, bufs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use tokio::io::AsyncWriteExt;

    /// The bound every connection gets is the 10 s #636 asks for. The integration tests drive
    /// `serve` itself: a connection still open after a fifth of the bound and cut by one bound
    /// and a second later only passes for this value.
    #[test]
    fn the_head_bound_is_ten_seconds() {
        assert_eq!(HEADER_READ_TIMEOUT, Duration::from_secs(10));
    }

    /// hyper panics when a header-read timeout is configured and the connection's builder has
    /// no timer (hyper-1.12.0/src/common/time.rs:82-85), so the timer is not optional. This is
    /// the "or it panics" half of the question the issue asks; the "or it does nothing" half is
    /// the default 30 s with no timer, which is what `main` ran and what the red test against
    /// `axum::serve` shows.
    #[tokio::test]
    #[should_panic(expected = "timeout `header_read_timeout` set, but no timer set")]
    async fn a_header_read_timeout_without_a_timer_panics() {
        let (client, server) = tokio::io::duplex(1024);
        let router = Router::new().route("/", get(|| async { "ok" }));
        let mut builder = Builder::new(TokioExecutor::new());
        builder.http1().header_read_timeout(HEADER_READ_TIMEOUT);
        let connection = builder.serve_connection_with_upgrades(TokioIo::new(server), TowerToHyperService::new(router));
        tokio::spawn(async move {
            let mut client = client;
            let _ = client.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:9430\r\n\r\n").await;
        });
        let _ = connection.await;
    }
}
