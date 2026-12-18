//! The registry room a linked phone joins: this computer's own registry
//! replica (devices, projects, chats, session status, preferences), served
//! with the edge's protocol (docs/registry-sync.md). The phone's writes
//! land in the replica as this device's own.
//!
//! Sequence numbers start at the process start in microseconds, so a phone's
//! cursor from an earlier run always reads as older (a full state) and never
//! as ahead of the room.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;
use zeren_doc::{RegistryRow, RowOp};

use super::server::Ws;
use crate::workspace_host::WorkspaceHost;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(super) struct RegistryRoom {
    workspace: WorkspaceHost,
    computer_device: String,
    state: Mutex<RoomState>,
    tx: broadcast::Sender<Arc<String>>,
}

struct RoomState {
    seq: u64,
    /// The first seq of this process: older cursors get a full state.
    floor: u64,
    /// Rows as last sent, stamped with the seq that last changed them.
    sent: HashMap<(String, String), RegistryRow>,
    /// Phones' presence beats (epoch ms).
    presence: HashMap<String, i64>,
    /// The replica changed while no phone listened.
    dirty: bool,
}

impl RegistryRoom {
    pub(super) fn new(workspace: WorkspaceHost, computer_device: String) -> Arc<Self> {
        let base = (now_ms().max(0) as u64) * 1000;
        let (tx, _) = broadcast::channel(256);
        let room = Arc::new(Self {
            workspace: workspace.clone(),
            computer_device,
            state: Mutex::new(RoomState {
                seq: base,
                floor: base,
                sent: HashMap::new(),
                presence: HashMap::new(),
                dirty: true,
            }),
            tx,
        });
        let weak = Arc::downgrade(&room);
        let mut changes = workspace.watch_changes();
        tokio::spawn(async move {
            let mut beat = tokio::time::interval(Duration::from_secs(15));
            loop {
                tokio::select! {
                    changed = changes.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        // Coalesce a burst of writes into one rows frame.
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        changes.borrow_and_update();
                        let Some(room) = weak.upgrade() else { break };
                        room.sync();
                    }
                    _ = beat.tick() => {
                        let Some(room) = weak.upgrade() else { break };
                        room.beat();
                    }
                }
            }
        });
        room
    }

    /// Diffs the replica against what was sent and broadcasts the changes.
    /// Skipped (left dirty) while no phone listens.
    fn sync(&self) {
        if self.tx.receiver_count() == 0 {
            lock(&self.state).dirty = true;
            return;
        }
        self.sync_now();
    }

    fn sync_now(&self) {
        let rows = self.workspace.link_rows();
        let mut st = lock(&self.state);
        st.dirty = false;
        let mut changed: Vec<RegistryRow> = rows
            .into_iter()
            .filter(|row| {
                st.sent
                    .get(&(row.kind.clone(), row.id.clone()))
                    .is_none_or(|old| !same_row(old, row))
            })
            .collect();
        if changed.is_empty() {
            return;
        }
        st.seq += 1;
        let seq = st.seq;
        for row in &mut changed {
            row.seq = seq;
            st.sent
                .insert((row.kind.clone(), row.id.clone()), row.clone());
        }
        // Sent under the lock, so sockets see seqs in order.
        let frame = json!({ "t": "rows", "seq": seq, "rows": changed }).to_string();
        let _ = self.tx.send(Arc::new(frame));
    }

    fn fresh(&self) {
        if lock(&self.state).dirty {
            self.sync_now();
        }
    }

    /// This computer's presence beat: it's online as long as it serves.
    fn beat(&self) {
        if self.tx.receiver_count() == 0 {
            return;
        }
        let frame = json!({ "t": "presence", "device": self.computer_device, "at": now_ms() });
        let _ = self.tx.send(Arc::new(frame.to_string()));
    }

    /// The hello answer (and the HTTP pull body).
    fn state_value(&self, cursor: Option<u64>) -> Value {
        self.fresh();
        let st = lock(&self.state);
        let full = match cursor {
            None => true,
            Some(c) => c < st.floor || c > st.seq,
        };
        let rows: Vec<&RegistryRow> = st
            .sent
            .values()
            .filter(|row| full || row.seq > cursor.unwrap_or(0))
            .collect();
        let mut presence = st.presence.clone();
        presence.insert(self.computer_device.clone(), now_ms());
        json!({
            "t": "state",
            "seq": st.seq,
            "full": full,
            "gcFloor": 0,
            "rows": rows,
            "presence": presence,
        })
    }

    /// A phone's writes; returns `(seq, applied)` for its ack, after the
    /// rows they changed went out.
    fn push(&self, ops: Vec<RowOp>) -> (u64, usize) {
        let applied = if ops.is_empty() {
            0
        } else {
            self.workspace.apply_link_ops(ops)
        };
        self.sync_now();
        (lock(&self.state).seq, applied)
    }

    fn presence(&self, device: &str, at: i64) {
        lock(&self.state).presence.insert(device.to_string(), at);
        let frame = json!({ "t": "presence", "device": device, "at": at });
        let _ = self.tx.send(Arc::new(frame.to_string()));
    }

    /// `GET /registry/{org}/rows?since=&beat=1`.
    pub(super) fn pull(&self, since: Option<u64>, device: &str, beat: bool) -> Value {
        if beat {
            lock(&self.state)
                .presence
                .insert(device.to_string(), now_ms());
        }
        self.state_value(since)
    }

    /// `POST /registry/{org}/push`: `{batch, ops}` → `{batch, seq}`.
    pub(super) fn push_http(&self, body: &[u8]) -> Result<Value, String> {
        let body: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
        let batch = body["batch"].as_str().unwrap_or_default().to_string();
        let ops: Vec<RowOp> =
            serde_json::from_value(body["ops"].clone()).map_err(|e| e.to_string())?;
        let (seq, applied) = self.push(ops);
        Ok(json!({ "batch": batch, "seq": seq, "applied": applied }))
    }
}

fn same_row(a: &RegistryRow, b: &RegistryRow) -> bool {
    a.deleted == b.deleted && a.del_hlc == b.del_hlc && a.fields == b.fields && a.clocks == b.clocks
}

/// One phone socket on the registry room.
pub(super) async fn serve_socket(room: Arc<RegistryRoom>, ws: Ws, device: String) {
    let (mut sink, mut stream) = ws.split();
    let mut rx = room.tx.subscribe();
    let mut ready = false;
    loop {
        tokio::select! {
            message = stream.next() => {
                let text = match message {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => continue,
                };
                if text == "ping" {
                    if sink.send(Message::Text("pong".into())).await.is_err() {
                        break;
                    }
                    continue;
                }
                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    break;
                };
                let reply = match frame["t"].as_str() {
                    Some("hello") => {
                        ready = true;
                        Some(room.state_value(frame["cursor"].as_u64()).to_string())
                    }
                    Some("push") if ready => {
                        let batch = frame["batch"].as_str().unwrap_or_default().to_string();
                        match serde_json::from_value::<Vec<RowOp>>(frame["ops"].clone()) {
                            Ok(ops) => {
                                let (seq, applied) = room.push(ops);
                                // The rows this push changed go out before
                                // its ack (the edge's order).
                                while let Ok(text) = rx.try_recv() {
                                    if sink.send(Message::Text(text.to_string())).await.is_err() {
                                        return;
                                    }
                                }
                                Some(json!({ "t": "ack", "batch": batch, "seq": seq, "applied": applied }).to_string())
                            }
                            Err(err) => Some(json!({ "t": "error", "code": "invalid_op", "message": err.to_string() }).to_string()),
                        }
                    }
                    Some("presence") if ready => {
                        room.presence(&device, frame["at"].as_i64().unwrap_or_else(now_ms));
                        None
                    }
                    Some("probe") => Some(json!({ "t": "probe-ok", "seq": lock(&room.state).seq }).to_string()),
                    _ => None,
                };
                if let Some(reply) = reply
                    && sink.send(Message::Text(reply)).await.is_err()
                {
                    break;
                }
            }
            text = rx.recv() => match text {
                Ok(text) => {
                    if ready && sink.send(Message::Text(text.to_string())).await.is_err() {
                        break;
                    }
                }
                // Missed frames: drop the socket; the rejoin's cursor catches up.
                Err(broadcast::error::RecvError::Lagged(_)) => break,
                Err(broadcast::error::RecvError::Closed) => break,
            },
        }
    }
    let _ = sink.send(Message::Close(None)).await;
}
