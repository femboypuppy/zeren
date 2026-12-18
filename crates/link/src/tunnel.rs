//! The phone's side of a linked session.
//!
//! A loopback listener (`127.0.0.1:<port>`) whose every TCP connection is
//! carried as one QUIC stream to the computer. The phone's workspace client
//! uses `http://127.0.0.1:<port>` as its server and needs no other change:
//! each HTTP request and WebSocket it opens reaches the computer's engine,
//! end-to-end encrypted to the computer's key.
//!
//! Other apps on the phone can reach a loopback port too. They get nowhere:
//! the computer checks this phone's token on every request, and only this
//! app holds it.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iroh::endpoint::{Connection, ConnectionError};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OnceCell, watch};
use tokio_util::sync::CancellationToken;

use crate::{LINK_ALPN, LinkError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelState {
    /// Nothing asked for the computer yet.
    Idle,
    Connecting,
    Connected,
    /// The last attempt failed; the next request tries again.
    Unreachable(String),
    /// The computer removed this phone. Final: nothing dials again.
    Unlinked,
}

pub struct Tunnel {
    port: u16,
    state: watch::Receiver<TunnelState>,
    cancel: CancellationToken,
}

impl Tunnel {
    /// Binds the loopback port now (so the URL is known synchronously) and
    /// dials the computer on the first request. Must be given a handle to a
    /// running multi-threaded tokio runtime.
    pub fn spawn(
        runtime: &tokio::runtime::Handle,
        phone_key: SecretKey,
        computer: EndpointAddr,
    ) -> std::io::Result<Self> {
        let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let cancel = CancellationToken::new();
        let (state_tx, state) = watch::channel(TunnelState::Idle);
        let dialer = Arc::new(Dialer {
            key: phone_key,
            computer,
            endpoint: OnceCell::new(),
            conn: tokio::sync::Mutex::new(None),
            last_failure: std::sync::Mutex::new(None),
            state: state_tx,
        });
        runtime.spawn(run(listener, dialer, cancel.clone()));
        Ok(Self {
            port,
            state,
            cancel,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The base URL the phone's client should use as its server.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn state(&self) -> TunnelState {
        self.state.borrow().clone()
    }

    pub fn watch_state(&self) -> watch::Receiver<TunnelState> {
        self.state.clone()
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct Dialer {
    key: SecretKey,
    computer: EndpointAddr,
    endpoint: OnceCell<Endpoint>,
    /// The live connection; the async lock makes dials single-flight.
    conn: tokio::sync::Mutex<Option<Connection>>,
    last_failure: std::sync::Mutex<Option<(Instant, String)>>,
    state: watch::Sender<TunnelState>,
}

/// After a failed dial, requests fail fast for this long instead of each
/// waiting out its own attempt.
const FAILURE_HOLD: Duration = Duration::from_secs(3);
const DIAL_TIMEOUT: Duration = Duration::from_secs(20);

impl Dialer {
    async fn endpoint(&self) -> Result<&Endpoint, LinkError> {
        self.endpoint
            .get_or_try_init(|| crate::bind_endpoint(self.key.clone(), Vec::new()))
            .await
    }

    async fn connection(self: &Arc<Self>) -> Result<Connection, LinkError> {
        let mut guard = self.conn.lock().await;
        if let Some(conn) = guard.as_ref() {
            match conn.close_reason() {
                None => return Ok(conn.clone()),
                // Seen here before the close watcher ran: never redial past it.
                Some(reason) if is_unlinked(&reason) => {
                    self.state.send_replace(TunnelState::Unlinked);
                }
                Some(_) => {}
            }
            *guard = None;
        }
        if *self.state.borrow() == TunnelState::Unlinked {
            return Err(LinkError::Refused(
                "This phone was removed on the computer.".into(),
            ));
        }
        if let Some((at, error)) = self.last_failure.lock().unwrap().clone()
            && at.elapsed() < FAILURE_HOLD
        {
            return Err(LinkError::Unreachable(error));
        }
        self.set_state(TunnelState::Connecting);
        let endpoint = self.endpoint().await?;
        let dialed = tokio::time::timeout(
            DIAL_TIMEOUT,
            endpoint.connect(self.computer.clone(), LINK_ALPN),
        )
        .await;
        let conn = match dialed {
            Ok(Ok(conn)) => conn,
            Ok(Err(err)) => return Err(self.failed(err.to_string())),
            Err(_) => return Err(self.failed("the computer didn't answer".into())),
        };
        *self.last_failure.lock().unwrap() = None;
        self.set_state(TunnelState::Connected);
        tracing::info!(computer = %self.computer.id.fmt_short(), "link: connected");
        // Flip the state back when this connection dies.
        let watcher = Arc::downgrade(self);
        let closed = conn.clone();
        tokio::spawn(async move {
            let reason = closed.closed().await;
            tracing::info!(%reason, "link: connection closed");
            if let Some(dialer) = watcher.upgrade() {
                if is_unlinked(&reason) {
                    dialer.state.send_replace(TunnelState::Unlinked);
                    return;
                }
                dialer.state.send_if_modified(|state| match state {
                    TunnelState::Connected => {
                        *state = TunnelState::Idle;
                        true
                    }
                    _ => false,
                });
            }
        });
        *guard = Some(conn.clone());
        Ok(conn)
    }

    fn failed(&self, error: String) -> LinkError {
        tracing::warn!(%error, "link: couldn't reach the computer");
        *self.last_failure.lock().unwrap() = Some((Instant::now(), error.clone()));
        self.set_state(TunnelState::Unreachable(error.clone()));
        LinkError::Unreachable(error)
    }

    /// Any state but `Unlinked`, which is final.
    fn set_state(&self, next: TunnelState) {
        self.state.send_if_modified(|state| {
            if *state == TunnelState::Unlinked || *state == next {
                return false;
            }
            *state = next;
            true
        });
    }

    async fn forget(&self, dead: &Connection) {
        let mut guard = self.conn.lock().await;
        if guard
            .as_ref()
            .is_some_and(|c| c.stable_id() == dead.stable_id())
        {
            *guard = None;
        }
    }
}

/// The computer closed with [`crate::CLOSE_UNLINKED`]: it removed this phone
/// (or never had it).
fn is_unlinked(reason: &ConnectionError) -> bool {
    matches!(
        reason,
        ConnectionError::ApplicationClosed(close)
            if close.error_code.into_inner() == u64::from(crate::CLOSE_UNLINKED)
    )
}

async fn run(listener: std::net::TcpListener, dialer: Arc<Dialer>, cancel: CancellationToken) {
    let listener = match TcpListener::from_std(listener) {
        Ok(listener) => listener,
        Err(err) => {
            tracing::error!(%err, "link: loopback listener unusable");
            return;
        }
    };
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            accepted = listener.accept() => {
                let Ok((tcp, _)) = accepted else { continue };
                let dialer = dialer.clone();
                let cancel = cancel.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = cancel.cancelled() => {}
                        _ = forward(tcp, dialer) => {}
                    }
                });
            }
        }
    }
    if let Some(conn) = dialer.conn.lock().await.take() {
        conn.close(0u32.into(), b"bye");
    }
    if let Some(endpoint) = dialer.endpoint.get() {
        endpoint.close().await;
    }
}

async fn forward(mut tcp: TcpStream, dialer: Arc<Dialer>) {
    let _ = tcp.set_nodelay(true);
    let mut streams = None;
    // A connection can die between uses (sleep, network switch): one
    // redial covers it.
    for _ in 0..2 {
        let Ok(conn) = dialer.connection().await else {
            return;
        };
        match conn.open_bi().await {
            Ok(pair) => {
                streams = Some(pair);
                break;
            }
            Err(err) => {
                tracing::debug!(%err, "link: stream open failed; redialing");
                dialer.forget(&conn).await;
            }
        }
    }
    let Some((send, recv)) = streams else {
        return;
    };
    let mut quic = tokio::io::join(recv, send);
    if let Err(err) = tokio::io::copy_bidirectional(&mut tcp, &mut quic).await {
        tracing::debug!(%err, "link: stream ended");
    }
}
