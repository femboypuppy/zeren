//! Phone link — this computer's side (Settings → Phone).
//!
//! A phone pairs once by scanning a QR code, then reaches this computer's
//! engine over one end-to-end encrypted peer-to-peer connection (iroh: QUIC,
//! hole punching, relay fallback — see `zeren-link`). No account and no
//! cloud: the computer answers the phone the way the edge would, from its
//! own state ([`server`]):
//!
//! - its registry replica is the phone's registry room (chat list, session
//!   status; the phone's writes land as this device's own);
//! - each chat's live doc is the phone's chat2 room (transcript, sending
//!   messages, answering questions);
//! - its RPC service is the phone's device room (models, folders,
//!   terminals…), with the same peer rules as over the edge.
//!
//! Safety, in short: the QR code holds this computer's key (the phone only
//! ever connects to that key) and a one-time secret valid five minutes; the
//! person at the computer approves each phone after comparing a six-digit
//! code; a linked phone presents its own key plus a token on every request;
//! nothing listens while phone access is off or no phone is linked; removing
//! a phone drops its connections at once. A linked phone can do what this
//! computer's window can do with chats — that is the point, and the reason
//! linking takes the approval click.

mod chat_room;
mod registry_room;
mod server;
mod store;

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;
use zeren_link::iroh::Endpoint;
use zeren_link::iroh::endpoint::Connection;
use zeren_link::{ComputerInfo, LINK_ALPN, PAIR_ALPN, PairMessage, PhoneHello, Ticket};
use zeren_rpc::RpcService;

pub use store::LinkedPhone;

use crate::doc_host::DocHost;
use crate::workspace_host::WorkspaceHost;

/// What Settings → Phone shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneLinkStatus {
    /// Phone access is on.
    pub enabled: bool,
    /// Networking runs (only while on and a phone is linked or linking).
    pub running: bool,
    /// Reachable from anywhere (a relay connection is up), not just the LAN.
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing: Option<PairingStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<PairRequest>,
    #[serde(default)]
    pub phones: Vec<PhoneStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingStatus {
    /// The QR code's text.
    pub url: String,
    /// Epoch ms.
    pub expires_at: i64,
    /// No relay was reachable: only a phone on this network can connect.
    #[serde(default)]
    pub lan_only: bool,
}

/// A phone asking to link right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRequest {
    pub id: String,
    pub name: String,
    pub platform: String,
    /// Six digits, also on the phone's screen.
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneStatus {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub device_id: String,
    pub linked_at: i64,
    #[serde(default)]
    pub last_seen_at: Option<i64>,
    pub connected: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Clone)]
pub struct PhoneLink {
    inner: Arc<Inner>,
}

struct Inner {
    store: store::Store,
    computer: ComputerInfo,
    deps: OnceLock<Arc<server::Rooms>>,
    state: Mutex<State>,
    status_tx: watch::Sender<PhoneLinkStatus>,
    /// Serializes starting and stopping the endpoint.
    lifecycle: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
    running: Option<Running>,
    online: bool,
    error: Option<String>,
    pairing: Option<Pairing>,
    request: Option<Request>,
    /// Live connections, by phone id.
    connections: Vec<(String, Connection)>,
}

struct Running {
    endpoint: Endpoint,
    cancel: CancellationToken,
}

struct Pairing {
    secret: [u8; 32],
    expires: Instant,
    expires_at: i64,
    url: String,
    lan_only: bool,
    used: bool,
}

struct Request {
    id: String,
    phone: PhoneHello,
    code: String,
    decide: Option<oneshot::Sender<bool>>,
}

const PAIRING_WINDOW: Duration = Duration::from_secs(zeren_link::PAIRING_WINDOW_SECS);
const ONLINE_WAIT: Duration = Duration::from_secs(8);

impl PhoneLink {
    /// Loads the link settings; nothing listens until [`Self::start`].
    pub fn open(device_root: &Path, computer: ComputerInfo) -> Self {
        let link = Self {
            inner: Arc::new(Inner {
                store: store::Store::open(device_root),
                computer,
                deps: OnceLock::new(),
                state: Mutex::new(State::default()),
                status_tx: watch::channel(PhoneLinkStatus::default()).0,
                lifecycle: tokio::sync::Mutex::new(()),
            }),
        };
        link.publish();
        link
    }

    /// Attaches what phones are served from and, if phones are linked and
    /// access is on, starts listening.
    pub fn start(&self, service: Arc<dyn RpcService>, doc_host: DocHost, workspace: WorkspaceHost) {
        let computer_device = self.inner.computer.device_id.clone();
        let rooms = Arc::new(server::Rooms {
            registry: registry_room::RegistryRoom::new(workspace, computer_device.clone()),
            chats: chat_room::ChatRooms::new(doc_host, computer_device.clone()),
            service,
            computer_device,
        });
        if self.inner.deps.set(rooms).is_err() {
            return;
        }
        let link = self.clone();
        tokio::spawn(async move { link.reconcile().await });
    }

    pub fn status(&self) -> PhoneLinkStatus {
        self.inner.status_tx.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<PhoneLinkStatus> {
        self.inner.status_tx.subscribe()
    }

    fn publish(&self) {
        let st = lock(&self.inner.state);
        let connected: Vec<&str> = st.connections.iter().map(|(id, _)| id.as_str()).collect();
        let status = PhoneLinkStatus {
            enabled: self.inner.store.enabled(),
            running: st.running.is_some(),
            online: st.running.is_some() && st.online,
            error: st.error.clone(),
            pairing: st
                .pairing
                .as_ref()
                .filter(|p| !p.used && p.expires > Instant::now() && !p.url.is_empty())
                .map(|p| PairingStatus {
                    url: p.url.clone(),
                    expires_at: p.expires_at,
                    lan_only: p.lan_only,
                }),
            request: st.request.as_ref().map(|r| PairRequest {
                id: r.id.clone(),
                name: r.phone.name.clone(),
                platform: r.phone.platform.clone(),
                code: r.code.clone(),
            }),
            phones: self
                .inner
                .store
                .phones()
                .into_iter()
                .map(|p| PhoneStatus {
                    connected: connected.contains(&p.id.as_str()),
                    id: p.id,
                    name: p.name,
                    platform: p.platform,
                    device_id: p.device_id,
                    linked_at: p.linked_at,
                    last_seen_at: p.last_seen_at,
                })
                .collect(),
        };
        drop(st);
        self.inner.status_tx.send_if_modified(|current| {
            if *current == status {
                false
            } else {
                *current = status;
                true
            }
        });
    }

    /// Opens a fresh five-minute pairing window (turning phone access on)
    /// and returns the status carrying its QR text.
    pub async fn start_pairing(&self) -> Result<PhoneLinkStatus, String> {
        if self.inner.deps.get().is_none() {
            return Err("phone link isn't ready yet".into());
        }
        self.inner.store.set_enabled(true);
        let secret = zeren_link::random_bytes::<32>();
        {
            let mut st = lock(&self.inner.state);
            if let Some(mut request) = st.request.take()
                && let Some(decide) = request.decide.take()
            {
                let _ = decide.send(false);
            }
            st.pairing = Some(Pairing {
                secret,
                expires: Instant::now() + PAIRING_WINDOW,
                expires_at: now_ms() + PAIRING_WINDOW.as_millis() as i64,
                url: String::new(),
                lan_only: false,
                used: false,
            });
        }
        self.reconcile().await;
        let endpoint = lock(&self.inner.state)
            .running
            .as_ref()
            .map(|r| r.endpoint.clone());
        let Some(endpoint) = endpoint else {
            let error = lock(&self.inner.state)
                .error
                .clone()
                .unwrap_or_else(|| "networking didn't start".into());
            return Err(error);
        };
        // A relay makes the code work from anywhere; without one it still
        // works for a phone on this network.
        let online = tokio::time::timeout(ONLINE_WAIT, endpoint.online())
            .await
            .is_ok();
        let ticket = Ticket::new(&endpoint.addr(), secret, &self.inner.computer.name);
        {
            let mut st = lock(&self.inner.state);
            st.online = online;
            if let Some(pairing) = st.pairing.as_mut().filter(|p| p.secret == secret) {
                pairing.url = ticket.to_url();
                pairing.lan_only = ticket.relay.is_none();
            }
        }
        self.publish();
        // Close the window when it runs out (unless a phone is mid-pairing;
        // that exchange cleans up after itself).
        let link = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(PAIRING_WINDOW).await;
            let expired = {
                let mut st = lock(&link.inner.state);
                let ours = st
                    .pairing
                    .as_ref()
                    .is_some_and(|p| p.secret == secret && !p.used);
                if ours {
                    st.pairing = None;
                }
                ours
            };
            if expired {
                link.publish();
                link.reconcile().await;
            }
        });
        Ok(self.status())
    }

    pub async fn cancel_pairing(&self) -> PhoneLinkStatus {
        {
            let mut st = lock(&self.inner.state);
            st.pairing = None;
            if let Some(mut request) = st.request.take()
                && let Some(decide) = request.decide.take()
            {
                let _ = decide.send(false);
            }
        }
        self.publish();
        self.reconcile().await;
        self.status()
    }

    /// Allow or deny the phone asking right now.
    pub fn decide(&self, request_id: &str, allow: bool) -> Result<PhoneLinkStatus, String> {
        let decide = {
            let mut st = lock(&self.inner.state);
            match st.request.as_mut() {
                Some(request) if request.id == request_id => request.decide.take(),
                _ => return Err("that request is no longer waiting".into()),
            }
        };
        if let Some(decide) = decide {
            let _ = decide.send(allow);
        }
        Ok(self.status())
    }

    /// Unlinks a phone and drops its connections now.
    pub async fn remove_phone(&self, phone_id: &str) -> Result<PhoneLinkStatus, String> {
        if !self.inner.store.remove_phone(phone_id) {
            return Err("no such phone".into());
        }
        let dropped: Vec<Connection> = {
            let mut st = lock(&self.inner.state);
            let (gone, kept) = std::mem::take(&mut st.connections)
                .into_iter()
                .partition(|(id, _)| id == phone_id);
            st.connections = kept;
            gone.into_iter().map(|(_, conn)| conn).collect()
        };
        for conn in dropped {
            conn.close(zeren_link::CLOSE_UNLINKED.into(), b"unlinked");
        }
        tracing::info!(phone = %phone_id, "phone link: phone removed");
        self.publish();
        self.reconcile().await;
        Ok(self.status())
    }

    /// Off stops all phone networking (linked phones stay linked).
    pub async fn set_enabled(&self, enabled: bool) -> PhoneLinkStatus {
        self.inner.store.set_enabled(enabled);
        if !enabled {
            let mut st = lock(&self.inner.state);
            st.pairing = None;
            if let Some(mut request) = st.request.take()
                && let Some(decide) = request.decide.take()
            {
                let _ = decide.send(false);
            }
        }
        self.publish();
        self.reconcile().await;
        self.status()
    }

    pub async fn shutdown(&self) {
        let _guard = self.inner.lifecycle.lock().await;
        let running = lock(&self.inner.state).running.take();
        if let Some(running) = running {
            self.stop(running).await;
        }
        if let Some(rooms) = self.inner.deps.get() {
            rooms.chats.close_all();
        }
    }

    /// Starts or stops listening to match the settings: on, and a phone
    /// linked or linking. (Boxed: the accept loop it starts ends up calling
    /// it again.)
    fn reconcile(&self) -> futures::future::BoxFuture<'_, ()> {
        Box::pin(async move {
            let guard = self.inner.lifecycle.lock().await;
            let linking = {
                let st = lock(&self.inner.state);
                st.pairing.is_some() || st.request.is_some()
            };
            let want = self.inner.deps.get().is_some()
                && self.inner.store.enabled()
                && (linking || !self.inner.store.phones().is_empty());
            let running = lock(&self.inner.state).running.is_some();
            if want && !running {
                let key = self.inner.store.secret_key();
                let alpns = vec![LINK_ALPN.to_vec(), PAIR_ALPN.to_vec()];
                match zeren_link::bind_endpoint(key, alpns).await {
                    Ok(endpoint) => {
                        tracing::info!(id = %endpoint.id().fmt_short(), "phone link: listening");
                        let cancel = CancellationToken::new();
                        {
                            let mut st = lock(&self.inner.state);
                            st.running = Some(Running {
                                endpoint: endpoint.clone(),
                                cancel: cancel.clone(),
                            });
                            st.error = None;
                            st.online = false;
                        }
                        tokio::spawn(accept_loop(self.clone(), endpoint.clone(), cancel.clone()));
                        // Reachable from anywhere once a relay connection is up.
                        let watcher = self.clone();
                        tokio::spawn(async move {
                            tokio::select! {
                                _ = cancel.cancelled() => {}
                                _ = endpoint.online() => {
                                    lock(&watcher.inner.state).online = true;
                                    watcher.publish();
                                }
                            }
                        });
                    }
                    Err(err) => {
                        tracing::warn!(%err, "phone link: couldn't start networking");
                        lock(&self.inner.state).error = Some(err.to_string());
                    }
                }
            } else if !want && running {
                let running = lock(&self.inner.state).running.take();
                if let Some(running) = running {
                    self.stop(running).await;
                }
            }
            drop(guard);
            self.publish();
        })
    }

    async fn stop(&self, running: Running) {
        running.cancel.cancel();
        let connections = std::mem::take(&mut lock(&self.inner.state).connections);
        for (_, conn) in connections {
            conn.close(0u32.into(), b"phone access off");
        }
        running.endpoint.close().await;
        lock(&self.inner.state).online = false;
        if let Some(rooms) = self.inner.deps.get() {
            rooms.chats.close_all();
        }
        tracing::info!("phone link: stopped listening");
    }

    fn pairing_open(&self) -> bool {
        lock(&self.inner.state)
            .pairing
            .as_ref()
            .is_some_and(|p| !p.used && p.expires > Instant::now())
    }

    async fn handle_incoming(&self, incoming: zeren_link::iroh::endpoint::Incoming) {
        let mut accepting = match incoming.accept() {
            Ok(accepting) => accepting,
            Err(err) => {
                tracing::debug!(%err, "phone link: incoming connection failed");
                return;
            }
        };
        let Ok(alpn) = accepting.alpn().await else {
            return;
        };
        // Nobody may even finish a pairing handshake while no code is shown.
        if alpn == PAIR_ALPN && !self.pairing_open() {
            return;
        }
        let conn = match accepting.await {
            Ok(conn) => conn,
            Err(err) => {
                tracing::debug!(%err, "phone link: handshake failed");
                return;
            }
        };
        if alpn == LINK_ALPN {
            self.serve_link(conn).await;
        } else if alpn == PAIR_ALPN {
            self.serve_pair(conn).await;
        }
    }

    async fn serve_link(&self, conn: Connection) {
        let phone_id = conn.remote_id().to_string();
        let Some(phone) = self.inner.store.phone(&phone_id) else {
            tracing::warn!(remote = %conn.remote_id().fmt_short(), "phone link: refused an unlinked device");
            conn.close(zeren_link::CLOSE_UNLINKED.into(), b"not linked");
            return;
        };
        let Some(rooms) = self.inner.deps.get().cloned() else {
            conn.close(503u32.into(), b"not ready");
            return;
        };
        tracing::info!(phone = %phone.name, "phone link: phone connected");
        self.inner.store.touch(&phone_id, now_ms());
        lock(&self.inner.state)
            .connections
            .push((phone_id.clone(), conn.clone()));
        self.publish();
        let ctx = Arc::new(server::StreamCtx {
            link: self.clone(),
            phone,
            rooms,
        });
        while let Ok((send, recv)) = conn.accept_bi().await {
            tokio::spawn(server::serve_stream(ctx.clone(), send, recv));
        }
        let stable = conn.stable_id();
        lock(&self.inner.state)
            .connections
            .retain(|(_, c)| c.stable_id() != stable);
        self.inner.store.touch(&phone_id, now_ms());
        tracing::info!(phone = %ctx.phone.name, "phone link: phone disconnected");
        self.publish();
    }

    async fn serve_pair(&self, conn: Connection) {
        let phone_key = conn.remote_id();
        let outcome = self.pair(&conn, phone_key).await;
        if let Err(err) = &outcome {
            tracing::info!(%err, "phone link: pairing ended");
        }
        // Give the phone a moment to read the last message.
        let _ = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
        conn.close(0u32.into(), b"done");
        self.publish();
        self.reconcile().await;
    }

    async fn pair(
        &self,
        conn: &Connection,
        phone_key: zeren_link::EndpointId,
    ) -> Result<(), String> {
        use zeren_link::{read_message, write_message};
        let io = Duration::from_secs(15);
        let (mut send, mut recv) = tokio::time::timeout(io, conn.accept_bi())
            .await
            .map_err(|_| "no pairing stream".to_string())?
            .map_err(|e| e.to_string())?;
        let hello: PairMessage = tokio::time::timeout(io, read_message(&mut recv))
            .await
            .map_err(|_| "no hello".to_string())?
            .map_err(|e| e.to_string())?;
        let PairMessage::Hello { secret, phone, .. } = hello else {
            return Err("unexpected message".into());
        };
        // The phone names itself; that text lands in this computer's approval
        // prompt and phone list, so keep it short and printable.
        let phone = PhoneHello {
            device_id: printable(&phone.device_id, 64, "phone"),
            name: printable(&phone.name, 48, "Phone"),
            platform: printable(&phone.platform, 16, "phone"),
        };
        let presented = zeren_link::unb64(&secret).unwrap_or_default();
        let our_key = lock(&self.inner.state)
            .running
            .as_ref()
            .map(|r| r.endpoint.id());
        let Some(our_key) = our_key else {
            return Err("not running".into());
        };
        // Check the secret and claim the window, all under one lock: a code
        // works once.
        let checked = {
            let mut st = lock(&self.inner.state);
            let busy = st.request.is_some();
            match st.pairing.as_mut() {
                None => Err("This code isn't valid anymore. Show a new one on the computer."),
                Some(p) if p.expires <= Instant::now() => {
                    Err("This code expired. Show a new one on the computer.")
                }
                Some(p) if p.used => {
                    Err("This code was already used. Show a new one on the computer.")
                }
                Some(p) if !zeren_link::constant_time_eq(&presented, &p.secret) => {
                    Err("This code doesn't match. Scan it again.")
                }
                Some(_) if busy => Err("Another phone is linking right now."),
                Some(p) => {
                    p.used = true;
                    let code = zeren_link::sas_code(&our_key, &phone_key, &p.secret);
                    let (decide, decision) = oneshot::channel();
                    let id = zeren_link::b64(&zeren_link::random_bytes::<9>());
                    let deadline = p.expires;
                    st.request = Some(Request {
                        id,
                        phone: phone.clone(),
                        code: code.clone(),
                        decide: Some(decide),
                    });
                    Ok((code, decision, deadline))
                }
            }
        };
        let (code, decision, deadline) = match checked {
            Ok(checked) => checked,
            Err(reason) => {
                let _ = write_message(
                    &mut send,
                    &PairMessage::Refused {
                        reason: reason.into(),
                    },
                )
                .await;
                return Err(reason.into());
            }
        };
        tracing::info!(phone = %phone.name, "phone link: a phone asks to link");
        self.publish();
        let waited = async {
            write_message(&mut send, &PairMessage::Waiting { code })
                .await
                .map_err(|e| e.to_string())?;
            tokio::select! {
                decided = decision => Ok(decided.unwrap_or(false)),
                _ = tokio::time::sleep_until(deadline.into()) => Ok(false),
                _ = conn.closed() => Err("the phone gave up".to_string()),
            }
        }
        .await;
        // The window is spent either way.
        {
            let mut st = lock(&self.inner.state);
            st.request = None;
            st.pairing = None;
        }
        let allowed = waited?;
        if !allowed {
            let _ = write_message(
                &mut send,
                &PairMessage::Refused {
                    reason: "The computer didn't allow this phone.".into(),
                },
            )
            .await;
            return Err("denied".into());
        }
        let token = zeren_link::b64(&zeren_link::random_bytes::<32>());
        self.inner.store.add_phone(LinkedPhone {
            id: phone_key.to_string(),
            device_id: phone.device_id.clone(),
            name: phone.name.clone(),
            platform: phone.platform.clone(),
            token_hash: zeren_link::token_hash(&token),
            linked_at: now_ms(),
            last_seen_at: None,
        });
        tracing::info!(phone = %phone.name, "phone link: phone linked");
        self.publish();
        write_message(
            &mut send,
            &PairMessage::Accepted {
                token,
                computer: self.inner.computer.clone(),
            },
        )
        .await
        .map_err(|e| e.to_string())?;
        let _ = send.finish();
        Ok(())
    }
}

/// `text` without control characters (newlines, bidi overrides), trimmed to
/// `max` characters; `fallback` when nothing is left.
fn printable(text: &str, max: usize, fallback: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect();
    let trimmed: String = kept.trim().chars().take(max).collect();
    let trimmed = trimmed.trim_end();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

// ── RPC (Settings → Phone; local IPC only, see `zeren_rpc::local_only`) ─────

pub fn handles(method: &str) -> bool {
    use zeren_rpc::methods;
    matches!(
        method,
        methods::PHONE_LINK_STATUS
            | methods::WATCH_PHONE_LINK
            | methods::START_PHONE_PAIRING
            | methods::CANCEL_PHONE_PAIRING
            | methods::DECIDE_PHONE_PAIRING
            | methods::REMOVE_PHONE
            | methods::SET_PHONE_LINK_ENABLED
    )
}

pub async fn dispatch(
    link: Option<&PhoneLink>,
    method: &str,
    params: serde_json::Value,
) -> Result<zeren_rpc::RpcReply, zeren_rpc::RpcError> {
    use futures::StreamExt;
    use zeren_rpc::{RpcError, RpcReply, methods};

    fn parse<T: serde::de::DeserializeOwned>(params: serde_json::Value) -> Result<T, RpcError> {
        serde_json::from_value(params).map_err(|e| RpcError::BadParams(e.to_string()))
    }

    let Some(link) = link else {
        return Err(RpcError::Failed(
            "Phone access isn't available in this engine".into(),
        ));
    };
    match method {
        methods::PHONE_LINK_STATUS => RpcReply::value(&link.status()),
        methods::WATCH_PHONE_LINK => {
            let stream =
                futures::stream::unfold((link.watch(), false), |(mut rx, emitted)| async move {
                    if emitted {
                        rx.changed().await.ok()?;
                    }
                    let value = serde_json::to_value(&*rx.borrow_and_update()).ok()?;
                    Some((value, (rx, true)))
                });
            Ok(RpcReply::Stream(stream.boxed()))
        }
        methods::START_PHONE_PAIRING => {
            let status = link.start_pairing().await.map_err(RpcError::Failed)?;
            RpcReply::value(&status)
        }
        methods::CANCEL_PHONE_PAIRING => RpcReply::value(&link.cancel_pairing().await),
        methods::DECIDE_PHONE_PAIRING => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct P {
                request_id: String,
                allow: bool,
            }
            let p: P = parse(params)?;
            let status = link
                .decide(&p.request_id, p.allow)
                .map_err(RpcError::Failed)?;
            RpcReply::value(&status)
        }
        methods::REMOVE_PHONE => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct P {
                phone_id: String,
            }
            let p: P = parse(params)?;
            let status = link
                .remove_phone(&p.phone_id)
                .await
                .map_err(RpcError::Failed)?;
            RpcReply::value(&status)
        }
        methods::SET_PHONE_LINK_ENABLED => {
            #[derive(Deserialize)]
            struct P {
                enabled: bool,
            }
            let p: P = parse(params)?;
            RpcReply::value(&link.set_enabled(p.enabled).await)
        }
        other => Err(RpcError::UnknownMethod(other.to_string())),
    }
}

async fn accept_loop(link: PhoneLink, endpoint: Endpoint, cancel: CancellationToken) {
    loop {
        let incoming = tokio::select! {
            _ = cancel.cancelled() => break,
            incoming = endpoint.accept() => match incoming {
                Some(incoming) => incoming,
                None => break,
            },
        };
        let link = link.clone();
        let cancel = cancel.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = link.handle_incoming(incoming) => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::printable;

    #[test]
    fn a_phone_name_stays_short_and_printable() {
        assert_eq!(printable("  Pixel 9  ", 48, "Phone"), "Pixel 9");
        assert_eq!(printable("Pixel\n9\u{202e}lla", 48, "Phone"), "Pixel9lla");
        assert_eq!(printable("\u{7}\u{200f} ", 48, "Phone"), "Phone");
        assert_eq!(printable(&"x".repeat(200), 48, "Phone").chars().count(), 48);
        assert_eq!(printable("Ünïcode phone ✓", 48, "Phone"), "Ünïcode phone ✓");
    }
}
