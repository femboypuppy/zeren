//! The chat2 rooms a linked phone joins, served from this computer's live
//! session docs with the edge's wire protocol (docs/chat2-sync.md).
//!
//! A room is this computer's doc plus a numbered log: a checkpoint (a
//! snapshot taken when the room opened) and, after it, one row per batch of
//! changes — the engine's own (exported from the doc on every change) and
//! each phone push (imported into the doc, then logged as is). Readers
//! follow the edge's rules unchanged: a phone whose doc already holds the
//! checkpoint's frontier only reads rows after it; otherwise it downloads the
//! checkpoint first.
//!
//! Sequence numbers start at the room's open time in microseconds, so a room
//! reopened after a restart always numbers above any cursor a phone kept
//! from before (the phone then checks the new checkpoint's frontier, and
//! only downloads it when it's actually missing something).

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::json;
use tokio::sync::{Notify, broadcast};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;
use zeren_doc::SessionDoc;
use zeren_sync::chat_frames::{self, frame_type};

use super::server::Ws;
use crate::doc_host::{ChatDocHandle, DocHost};

/// Re-checkpoint once the log grows past either bound.
const MAX_ROWS: usize = 4_000;
const MAX_ROW_BYTES: usize = 16 << 20;
/// A room with no sockets closes after this long unused.
const IDLE_CLOSE_MS: i64 = 120_000;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Debug)]
pub(super) struct Row {
    pub seq: u64,
    pub device: String,
    pub batch_id: String,
    pub bytes: Vec<u8>,
}

pub(super) enum PushOutcome {
    Ack { seq: u64, dup: bool },
    Rejected { code: &'static str, message: String },
}

pub(super) struct ChatRooms {
    doc_host: DocHost,
    computer_device: String,
    rooms: Mutex<HashMap<String, Arc<ChatRoom>>>,
}

impl ChatRooms {
    pub(super) fn new(doc_host: DocHost, computer_device: String) -> Arc<Self> {
        let rooms = Arc::new(Self {
            doc_host,
            computer_device,
            rooms: Mutex::new(HashMap::new()),
        });
        let weak = Arc::downgrade(&rooms);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(30));
            loop {
                tick.tick().await;
                let Some(rooms) = weak.upgrade() else { break };
                rooms.close_idle();
            }
        });
        rooms
    }

    /// The chat's room, opening its doc on first use.
    pub(super) fn room(&self, chat_id: &str) -> Result<Arc<ChatRoom>, String> {
        if !valid_chat_id(chat_id) {
            return Err("invalid chat id".into());
        }
        let mut rooms = lock(&self.rooms);
        if let Some(room) = rooms.get(chat_id) {
            room.touch();
            return Ok(room.clone());
        }
        let handle = self
            .doc_host
            .open_local(chat_id)
            .map_err(|e| format!("couldn't open the chat: {e}"))?;
        let room = ChatRoom::open(handle, self.computer_device.clone())?;
        rooms.insert(chat_id.to_string(), room.clone());
        Ok(room)
    }

    /// Drops every room (the link stopped).
    pub(super) fn close_all(&self) {
        for (_, room) in lock(&self.rooms).drain() {
            room.closed.cancel();
        }
    }

    fn close_idle(&self) {
        let now = now_ms();
        lock(&self.rooms).retain(|_, room| {
            let idle = room.sockets.load(Ordering::Acquire) == 0
                && now - room.last_used.load(Ordering::Acquire) > IDLE_CLOSE_MS;
            if idle {
                room.closed.cancel();
            }
            !idle
        });
    }
}

fn valid_chat_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

pub(super) struct ChatRoom {
    handle: Arc<ChatDocHandle>,
    /// A live reference to the doc: while the room exists the engine treats
    /// the doc as in use and never swaps it for a fresh copy.
    doc: Arc<SessionDoc>,
    computer_device: String,
    state: Mutex<RoomState>,
    tx: broadcast::Sender<Arc<Row>>,
    sockets: AtomicUsize,
    last_used: AtomicI64,
    closed: CancellationToken,
    _changes: loro::Subscription,
}

struct RoomState {
    head: u64,
    checkpoint_seq: u64,
    checkpoint: Arc<Vec<u8>>,
    /// The version the checkpoint contains (an encoded version vector).
    frontier: Vec<u8>,
    rows: Vec<Arc<Row>>,
    row_bytes: usize,
    /// Per peer, the op counter below which everything is in the
    /// checkpoint or a row.
    published: HashMap<u64, i32>,
    /// Phone batch ids already logged (re-pushes after a reconnect).
    batches: HashMap<String, u64>,
}

impl ChatRoom {
    fn open(handle: Arc<ChatDocHandle>, computer_device: String) -> Result<Arc<Self>, String> {
        let doc = handle.doc_arc();
        let changed = Arc::new(Notify::new());
        let notify = changed.clone();
        let subscription = doc
            .doc()
            .subscribe_root(Arc::new(move |_| notify.notify_one()));
        let (checkpoint, frontier, published) = checkpoint_of(&doc)?;
        let base = (now_ms().max(0) as u64) * 1000;
        let (tx, _) = broadcast::channel(1024);
        let room = Arc::new(Self {
            handle,
            doc,
            computer_device,
            state: Mutex::new(RoomState {
                head: base,
                checkpoint_seq: base,
                checkpoint,
                frontier,
                rows: Vec::new(),
                row_bytes: 0,
                published,
                batches: HashMap::new(),
            }),
            tx,
            sockets: AtomicUsize::new(0),
            last_used: AtomicI64::new(now_ms()),
            closed: CancellationToken::new(),
            _changes: subscription,
        });
        let weak = Arc::downgrade(&room);
        let closed = room.closed.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = closed.cancelled() => break,
                    _ = changed.notified() => {}
                }
                // A streaming run commits in quick bursts: one row per burst.
                tokio::time::sleep(Duration::from_millis(25)).await;
                let Some(room) = weak.upgrade() else { break };
                room.publish_local_changes();
            }
        });
        Ok(room)
    }

    fn touch(&self) {
        self.last_used.store(now_ms(), Ordering::Release);
    }

    /// Logs whatever the doc holds beyond the log: the engine's own changes
    /// (a phone's pushes are already logged as they land).
    fn publish_local_changes(&self) {
        let doc = self.doc.doc();
        let mut st = lock(&self.state);
        let current = doc.oplog_vv();
        let mut spans = Vec::new();
        for (peer, end) in current.iter() {
            let start = st.published.get(peer).copied().unwrap_or(0);
            if *end > start {
                spans.push(loro::IdSpan::new(*peer, start, *end));
            }
        }
        if spans.is_empty() {
            return;
        }
        let bytes = match doc.export(loro::ExportMode::updates_in_range(spans)) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(%err, "phone link: couldn't export chat changes");
                return;
            }
        };
        for (peer, end) in current.iter() {
            let published = st.published.entry(*peer).or_insert(0);
            *published = (*published).max(*end);
        }
        let batch = format!("host-{}", st.head + 1);
        self.append(&mut st, self.computer_device.clone(), batch, bytes);
        self.maybe_checkpoint(&mut st);
    }

    fn append(&self, st: &mut RoomState, device: String, batch_id: String, bytes: Vec<u8>) -> u64 {
        st.head += 1;
        let row = Arc::new(Row {
            seq: st.head,
            device,
            batch_id,
            bytes,
        });
        st.row_bytes += row.bytes.len();
        st.rows.push(row.clone());
        // Sent under the lock, so every socket sees rows in seq order.
        let _ = self.tx.send(row);
        st.head
    }

    fn maybe_checkpoint(&self, st: &mut RoomState) {
        if st.rows.len() < MAX_ROWS && st.row_bytes < MAX_ROW_BYTES {
            return;
        }
        // `published` stays: changes committed since the last row are in
        // this snapshot but still go out as the next row, so a phone that
        // stays connected (and never reads the checkpoint) still gets them.
        match checkpoint_of(&self.doc) {
            Ok((checkpoint, frontier, _)) => {
                st.checkpoint = checkpoint;
                st.frontier = frontier;
                st.checkpoint_seq = st.head;
                st.rows.clear();
                st.row_bytes = 0;
                st.batches.clear();
            }
            Err(err) => tracing::warn!(%err, "phone link: chat checkpoint failed"),
        }
    }

    /// A phone's update: imported into the live doc (the engine reacts to
    /// it like any other device's), then logged for every reader.
    pub(super) fn push(&self, device: &str, batch_id: &str, bytes: Vec<u8>) -> PushOutcome {
        self.touch();
        if bytes.is_empty() {
            return PushOutcome::Rejected {
                code: "empty",
                message: "empty push".into(),
            };
        }
        if bytes.len() > zeren_sync::chat_client::MAX_PUSH_BYTES {
            return PushOutcome::Rejected {
                code: "too_large",
                message: "push too large".into(),
            };
        }
        let mut st = lock(&self.state);
        if let Some(seq) = st.batches.get(batch_id) {
            return PushOutcome::Ack {
                seq: *seq,
                dup: true,
            };
        }
        let meta = loro::LoroDoc::decode_import_blob_meta(&bytes, false).ok();
        let imported = self
            .handle
            .import_transcript(|| self.doc.doc().import_with(&bytes, ""));
        match imported {
            Ok(status) => {
                // The phone's ops are now logged: don't log them again as
                // the engine's. Only where the phone's range starts within
                // what's published (no hole left behind).
                if status.pending.is_none()
                    && let Some(meta) = meta
                {
                    for (peer, end) in meta.partial_end_vv.iter() {
                        let start = meta.partial_start_vv.get(peer).copied().unwrap_or(0);
                        let published = st.published.entry(*peer).or_insert(0);
                        if *published >= start {
                            *published = (*published).max(*end);
                        }
                    }
                }
            }
            Err(err) => {
                tracing::warn!(%err, "phone link: a phone's chat update didn't import");
                return PushOutcome::Rejected {
                    code: "bad_push",
                    message: err.to_string(),
                };
            }
        }
        let seq = self.append(&mut st, device.to_string(), batch_id.to_string(), bytes);
        st.batches.insert(batch_id.to_string(), seq);
        PushOutcome::Ack { seq, dup: false }
    }

    /// The hello answer: header + the checkpoint's frontier.
    pub(super) fn state(&self) -> (serde_json::Value, Vec<u8>) {
        self.touch();
        self.publish_local_changes();
        let st = lock(&self.state);
        (
            json!({
                "headSeq": st.head,
                "seqFloor": st.checkpoint_seq,
                "checkpointSeq": st.checkpoint_seq,
                "checkpointSize": st.checkpoint.len(),
                "rowCount": st.rows.len(),
                "rowBytes": st.row_bytes,
            }),
            st.frontier.clone(),
        )
    }

    pub(super) fn head(&self) -> u64 {
        lock(&self.state).head
    }

    /// Rows after `after` and the head they reach. `None`: rows that old
    /// were folded into a checkpoint (the reader must start over).
    pub(super) fn rows_after(&self, after: u64) -> Option<(Vec<Arc<Row>>, u64)> {
        self.touch();
        let st = lock(&self.state);
        if after < st.checkpoint_seq {
            return None;
        }
        let rows = st.rows.iter().filter(|r| r.seq > after).cloned().collect();
        Some((rows, st.head))
    }

    /// Rows after `after`, clamped to what the log still holds (the HTTP
    /// pull: the reader plans from the state frame sent alongside).
    pub(super) fn rows_from(&self, after: u64) -> (Vec<Arc<Row>>, u64) {
        self.touch();
        let st = lock(&self.state);
        let rows = st.rows.iter().filter(|r| r.seq > after).cloned().collect();
        (rows, st.head)
    }

    pub(super) fn checkpoint(&self) -> (u64, Arc<Vec<u8>>) {
        self.touch();
        let st = lock(&self.state);
        (st.checkpoint_seq, st.checkpoint.clone())
    }
}

fn checkpoint_of(doc: &SessionDoc) -> Result<(Arc<Vec<u8>>, Vec<u8>, HashMap<u64, i32>), String> {
    let doc = doc.doc();
    // The version first: whatever commits between it and the export is in
    // the snapshot AND goes out again as a row (a harmless repeat).
    let vv = doc.oplog_vv();
    let bytes = doc
        .export(loro::ExportMode::Snapshot)
        .map_err(|e| format!("snapshot export: {e}"))?;
    let published = vv.iter().map(|(peer, end)| (*peer, *end)).collect();
    Ok((Arc::new(bytes), vv.encode(), published))
}

pub(super) fn row_frame(row: &Row) -> Vec<u8> {
    chat_frames::encode(
        frame_type::ROW,
        &json!({ "seq": row.seq, "device": row.device, "batchId": row.batch_id }),
        &row.bytes,
    )
}

/// One phone socket on a chat room.
pub(super) async fn serve_socket(rooms: Arc<ChatRooms>, chat_id: String, ws: Ws, device: String) {
    let (mut sink, mut stream) = ws.split();
    let room = match rooms.room(&chat_id) {
        Ok(room) => room,
        Err(err) => {
            let frame = chat_frames::encode(
                frame_type::ERROR,
                &json!({ "code": "unavailable", "message": err }),
                &[],
            );
            let _ = sink.send(Message::Binary(frame)).await;
            let _ = sink.send(Message::Close(None)).await;
            return;
        }
    };
    room.sockets.fetch_add(1, Ordering::AcqRel);
    let mut rows_rx = room.tx.subscribe();
    let mut joined = false;
    let mut last_sent = 0u64;
    'socket: loop {
        tokio::select! {
            message = stream.next() => {
                let bytes = match message {
                    Some(Ok(Message::Binary(bytes))) => bytes,
                    Some(Ok(Message::Text(text))) if text == "ping" => {
                        if sink.send(Message::Text("pong".into())).await.is_err() {
                            break;
                        }
                        continue;
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => continue,
                };
                let Some(frame) = chat_frames::decode(&bytes) else { continue };
                match frame.kind {
                    frame_type::HELLO => {
                        let (header, frontier) = room.state();
                        let state = chat_frames::encode(frame_type::STATE, &header, &frontier);
                        if sink.send(Message::Binary(state)).await.is_err() {
                            break;
                        }
                    }
                    frame_type::ROWS_REQ => {
                        let after = frame.header["after"].as_u64().unwrap_or(0);
                        // Own rows too: a re-import is a no-op for the
                        // phone, and the log stays contiguous for it.
                        let Some((rows, head)) = room.rows_after(after) else {
                            break; // trimmed: the phone rejoins and re-plans
                        };
                        for row in rows {
                            if sink.send(Message::Binary(row_frame(&row))).await.is_err() {
                                break 'socket;
                            }
                        }
                        let done = chat_frames::encode(frame_type::ROWS_DONE, &json!({ "headSeq": head }), &[]);
                        if sink.send(Message::Binary(done)).await.is_err() {
                            break;
                        }
                        last_sent = last_sent.max(head);
                        joined = true;
                    }
                    frame_type::PUSH => {
                        let batch_id = frame.header["batchId"].as_str().unwrap_or_default().to_owned();
                        let outcome = room.push(&device, &batch_id, frame.payload);
                        // Rows logged before this one go out before its ack,
                        // or the phone reads the ack as a gap.
                        while let Ok(row) = rows_rx.try_recv() {
                            if joined && row.seq > last_sent {
                                if sink.send(Message::Binary(row_frame(&row))).await.is_err() {
                                    break 'socket;
                                }
                                last_sent = row.seq;
                            }
                        }
                        let reply = match outcome {
                            PushOutcome::Ack { seq, dup } => chat_frames::encode(
                                frame_type::ACK,
                                &json!({ "batchId": batch_id, "seq": seq, "dup": dup }),
                                &[],
                            ),
                            PushOutcome::Rejected { code, message } => chat_frames::encode(
                                frame_type::ERROR,
                                &json!({ "code": code, "message": message, "batchId": batch_id }),
                                &[],
                            ),
                        };
                        if sink.send(Message::Binary(reply)).await.is_err() {
                            break;
                        }
                    }
                    frame_type::PROBE => {
                        let ok = chat_frames::encode(frame_type::PROBE_OK, &json!({ "headSeq": room.head() }), &[]);
                        if sink.send(Message::Binary(ok)).await.is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            row = rows_rx.recv() => match row {
                Ok(row) => {
                    if joined && row.seq > last_sent {
                        if sink.send(Message::Binary(row_frame(&row))).await.is_err() {
                            break;
                        }
                        last_sent = row.seq;
                    }
                }
                // Fell behind the broadcast: rejoin to catch up from the log.
                Err(broadcast::error::RecvError::Lagged(_)) => break,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = room.closed.cancelled() => break,
        }
    }
    let _ = sink.send(Message::Close(None)).await;
    room.touch();
    room.sockets.fetch_sub(1, Ordering::AcqRel);
}

/// `GET /chat2/{id}/rows?after=` body: u32-LE length-prefixed frames —
/// state, rows, rowsDone.
pub(super) fn pull_body(room: &ChatRoom, after: u64) -> Vec<u8> {
    let (header, frontier) = room.state();
    let (rows, head) = room.rows_from(after);
    let mut body = Vec::new();
    let mut put = |frame: Vec<u8>| {
        body.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        body.extend_from_slice(&frame);
    };
    put(chat_frames::encode(frame_type::STATE, &header, &frontier));
    for row in rows {
        put(row_frame(&row));
    }
    put(chat_frames::encode(
        frame_type::ROWS_DONE,
        &json!({ "headSeq": head }),
        &[],
    ));
    body
}
