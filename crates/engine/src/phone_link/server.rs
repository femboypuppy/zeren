//! HTTP on a linked phone's streams: each QUIC stream the phone opens is one
//! HTTP/1.1 connection, routed like the edge's Worker (registry, chat2,
//! device room), answered from this computer's own state.
//!
//! Every request but `/health` must carry the phone's token (Bearer header
//! or `token=` on sockets): the stream already comes from the linked phone's
//! key, and the token additionally keeps other apps on that phone (which can
//! reach its loopback tunnel port) out.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;

use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;
use zeren_link::iroh::endpoint::{RecvStream, SendStream};
use zeren_rpc::RpcService;

use super::LinkedPhone;
use super::chat_room::{self, ChatRooms, PushOutcome};
use super::registry_room::{self, RegistryRoom};

pub(super) type Ws = WebSocketStream<TokioIo<hyper::upgrade::Upgraded>>;
type Body = Full<Bytes>;

const MAX_BODY: usize = 32 << 20;

/// What a phone's requests are answered from.
pub(super) struct Rooms {
    pub registry: Arc<RegistryRoom>,
    pub chats: Arc<ChatRooms>,
    pub service: Arc<dyn RpcService>,
    pub computer_device: String,
}

pub(super) struct StreamCtx {
    pub link: super::PhoneLink,
    pub phone: LinkedPhone,
    pub rooms: Arc<Rooms>,
}

pub(super) async fn serve_stream(ctx: Arc<StreamCtx>, send: SendStream, recv: RecvStream) {
    let io = TokioIo::new(tokio::io::join(recv, send));
    let service = hyper::service::service_fn(move |req| {
        let ctx = ctx.clone();
        async move { Ok::<_, Infallible>(route(ctx, req).await) }
    });
    if let Err(err) = hyper::server::conn::http1::Builder::new()
        .serve_connection(io, service)
        .with_upgrades()
        .await
    {
        tracing::debug!(%err, "phone link: stream ended");
    }
}

fn respond(status: StatusCode, content_type: &str, body: impl Into<Bytes>) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", content_type)
        .body(Full::new(body.into()))
        .expect("static response")
}

fn text(status: StatusCode, body: &'static str) -> Response<Body> {
    respond(status, "text/plain", body)
}

fn json(value: &serde_json::Value) -> Response<Body> {
    respond(StatusCode::OK, "application/json", value.to_string())
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_map(query: Option<&str>) -> HashMap<String, String> {
    query
        .unwrap_or_default()
        .split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| match kv.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(kv), String::new()),
        })
        .collect()
}

fn authorized(ctx: &StreamCtx, req: &Request<Incoming>, query: &HashMap<String, String>) -> bool {
    let header = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);
    let Some(token) = header.or(query.get("token").map(String::as_str)) else {
        return false;
    };
    let presented = zeren_link::token_hash(token);
    // Still linked? (Removing a phone also drops its connections.)
    let Some(current) = ctx.link.inner.store.phone(&ctx.phone.id) else {
        return false;
    };
    zeren_link::constant_time_eq(presented.as_bytes(), current.token_hash.as_bytes())
}

async fn read_body(req: Request<Incoming>) -> Result<Bytes, Response<Body>> {
    match Limited::new(req.into_body(), MAX_BODY).collect().await {
        Ok(collected) => Ok(collected.to_bytes()),
        Err(_) => Err(text(StatusCode::PAYLOAD_TOO_LARGE, "body too large")),
    }
}

async fn route(ctx: Arc<StreamCtx>, req: Request<Incoming>) -> Response<Body> {
    let path = req.uri().path().to_string();
    if path == "/health" {
        return text(StatusCode::OK, "ok");
    }
    let query = query_map(req.uri().query());
    if !authorized(&ctx, &req, &query) {
        return text(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let segments: Vec<String> = path
        .trim_matches('/')
        .split('/')
        .map(percent_decode)
        .collect();
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    let device = ctx.phone.device_id.clone();
    let method = req.method().clone();
    match (method, segments.as_slice()) {
        (Method::GET, ["registry", _, "ws"]) => {
            let room = ctx.rooms.registry.clone();
            upgrade(req, None, move |ws| {
                registry_room::serve_socket(room, ws, device)
            })
        }
        (Method::GET, ["registry", _, "rows"]) => {
            let since = query
                .get("since")
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|s| *s > 0);
            let beat = query.get("beat").is_some_and(|b| b == "1");
            json(&ctx.rooms.registry.pull(since, &device, beat))
        }
        (Method::POST, ["registry", _, "push"]) => {
            let body = match read_body(req).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            match ctx.rooms.registry.push_http(&body) {
                Ok(ack) => json(&ack),
                Err(_) => text(StatusCode::BAD_REQUEST, "bad push"),
            }
        }
        // Push notifications go through the edge; a linked phone has none.
        (_, ["registry", _, "push-target"]) => json(&serde_json::json!({})),
        (Method::GET, ["chat2", chat, "ws"]) => {
            let rooms = ctx.rooms.chats.clone();
            let chat = chat.to_string();
            upgrade(req, None, move |ws| {
                chat_room::serve_socket(rooms, chat, ws, device)
            })
        }
        (Method::GET, ["chat2", chat, "checkpoint"]) => checkpoint(&ctx, chat, &req),
        (Method::GET, ["chat2", chat, "rows"]) => {
            let after = query.get("after").and_then(|a| a.parse().ok()).unwrap_or(0);
            match ctx.rooms.chats.room(chat) {
                Ok(room) => respond(
                    StatusCode::OK,
                    "application/octet-stream",
                    chat_room::pull_body(&room, after),
                ),
                Err(_) => text(StatusCode::NOT_FOUND, "no such chat"),
            }
        }
        (Method::POST, ["chat2", chat, "rows"]) => {
            let batch = query.get("batchId").cloned().unwrap_or_default();
            let room = match ctx.rooms.chats.room(chat) {
                Ok(room) => room,
                Err(_) => return text(StatusCode::NOT_FOUND, "no such chat"),
            };
            let body = match read_body(req).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            match room.push(&device, &batch, body.to_vec()) {
                PushOutcome::Ack { seq, dup } => {
                    json(&serde_json::json!({ "batchId": batch, "seq": seq, "dup": dup }))
                }
                // A push that can never apply: acknowledge it so the phone
                // retires it instead of replaying it forever.
                PushOutcome::Rejected { .. } => {
                    json(&serde_json::json!({ "batchId": batch, "seq": room.head(), "dup": true }))
                }
            }
        }
        (Method::GET, ["device", target, "ws"]) if *target == ctx.rooms.computer_device => {
            let service = ctx.rooms.service.clone();
            let caller = device.clone();
            upgrade(req, Some(&device), move |ws| {
                serve_relay(ws, service, caller)
            })
        }
        // This computer takes every command the moment its row lands (the
        // chat's room has the doc open), so a wake is already done.
        (Method::POST, ["device", target, "nudge"]) if *target == ctx.rooms.computer_device => {
            json(&serde_json::json!({}))
        }
        _ => text(StatusCode::NOT_FOUND, "not found"),
    }
}

fn checkpoint(ctx: &StreamCtx, chat: &str, req: &Request<Incoming>) -> Response<Body> {
    let room = match ctx.rooms.chats.room(chat) {
        Ok(room) => room,
        Err(_) => return text(StatusCode::NOT_FOUND, "no such chat"),
    };
    let (seq, bytes) = room.checkpoint();
    let len = bytes.len();
    let start = req
        .headers()
        .get("range")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes="))
        .and_then(|v| v.strip_suffix('-'))
        .and_then(|v| v.parse::<usize>().ok());
    let builder = Response::builder()
        .header("content-type", "application/octet-stream")
        .header("x-chat2-checkpoint-seq", seq.to_string());
    let response = match start {
        Some(start) if start >= len => builder
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .body(Full::new(Bytes::new())),
        Some(start) => builder
            .status(StatusCode::PARTIAL_CONTENT)
            .header("content-range", format!("bytes {start}-{}/{len}", len - 1))
            .body(Full::new(Bytes::copy_from_slice(&bytes[start..]))),
        None => builder
            .status(StatusCode::OK)
            .body(Full::new(Bytes::copy_from_slice(&bytes))),
    };
    response.expect("checkpoint response")
}

/// Answers a WebSocket upgrade and hands the socket to `serve` once hyper
/// releases the stream. `caller`, when set, is stamped on the 101 the way
/// the edge stamps a verified relay dial.
fn upgrade<F, Fut>(mut req: Request<Incoming>, caller: Option<&str>, serve: F) -> Response<Body>
where
    F: FnOnce(Ws) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let Some(key) = req
        .headers()
        .get("sec-websocket-key")
        .map(|k| k.as_bytes().to_vec())
    else {
        return text(StatusCode::BAD_REQUEST, "expected a websocket");
    };
    let upgrading = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        match upgrading.await {
            Ok(upgraded) => {
                let ws =
                    WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None)
                        .await;
                serve(ws).await;
            }
            Err(err) => tracing::debug!(%err, "phone link: upgrade failed"),
        }
    });
    let mut response = Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header("connection", "upgrade")
        .header("upgrade", "websocket")
        .header(
            "sec-websocket-accept",
            tokio_tungstenite::tungstenite::handshake::derive_accept_key(&key),
        );
    if let Some(caller) = caller {
        response = response.header("x-zeron-caller-device", caller);
    }
    response
        .body(Full::new(Bytes::new()))
        .expect("upgrade response")
}

/// The device room, served directly: the phone is a peer client of this
/// computer's RPC service (local-only methods refused, as over the edge).
async fn serve_relay(ws: Ws, service: Arc<dyn RpcService>, caller: String) {
    let (mut sink, mut stream) = ws.split();
    let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>(64);
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(256);
    let dispatch = tokio::spawn(zeren_rpc::serve_direct_client(
        service,
        Some(caller),
        in_rx,
        out_tx,
    ));
    loop {
        tokio::select! {
            message = stream.next() => match message {
                Some(Ok(Message::Binary(bytes))) => {
                    if in_tx.send(bytes).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
            frame = out_rx.recv() => match frame {
                Some(frame) => {
                    if sink.send(Message::Binary(frame)).await.is_err() {
                        break;
                    }
                }
                None => break,
            },
        }
    }
    // Closing the input ends the dispatcher and every request it runs.
    drop(in_tx);
    let _ = sink.send(Message::Close(None)).await;
    let _ = dispatch.await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_queries() {
        let q = query_map(Some("token=a%40b&device=android-1&beat=1&flag"));
        assert_eq!(q["token"], "a@b");
        assert_eq!(q["device"], "android-1");
        assert_eq!(q["flag"], "");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }
}
