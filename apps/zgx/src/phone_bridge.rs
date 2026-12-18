//! What a linked phone may ask this computer, once its connection is up (protocol v2, docs/phone-link.md).
//!
//! The phone never talks to the engine: every request is one of the few fixed shapes below, checked here, and
//! answered from the same engine calls the desktop UI makes. Nothing is cached or logged, and a request this
//! file does not know is refused, so the phone can only do what is listed.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value as Json, json};

/// A frame holds at most 65519 bytes of plaintext; replies stay well under it.
const REPLY_BUDGET: usize = 56_000;
const MAX_TEXT: usize = 8_000;
const MAX_SENT: usize = 8_000;
const SESSION_LIMIT: usize = 150;
const HISTORY_LIMIT: usize = 40;
const REMEMBERED_SENDS: usize = 512;
const WAIT: Duration = Duration::from_secs(4);

pub const FEATURES: &[&str] = &["sessions", "history", "send"];

/// What the bridge needs from the engine, so tests can stand in for it.
pub trait Engine: Send + Sync {
    fn call(&self, method: &str, params: Json) -> Result<Json, String>;
    /// The first item of a watch (a snapshot), then the watch is closed.
    fn first(&self, method: &str, params: Json) -> Result<Json, String>;
}

/// The real engine, reached over its local socket from the connection's own thread.
pub struct Local {
    endpoint: Arc<Mutex<Option<(u16, PathBuf)>>>,
}

impl Local {
    pub fn new(endpoint: Arc<Mutex<Option<(u16, PathBuf)>>>) -> Self {
        Self { endpoint }
    }

    fn at(&self) -> Result<(u16, PathBuf), String> {
        self.endpoint.lock().unwrap_or_else(PoisonError::into_inner).clone().ok_or_else(|| "offline".to_owned())
    }
}

impl Engine for Local {
    fn call(&self, method: &str, params: Json) -> Result<Json, String> {
        let (port, dir) = self.at()?;
        crate::engine::rpc::call_blocking(port, &dir, method, params, WAIT)
    }

    fn first(&self, method: &str, params: Json) -> Result<Json, String> {
        let (port, dir) = self.at()?;
        crate::engine::rpc::first_item_blocking(port, &dir, method, params, WAIT)
    }
}

/// Answers a connected phone's requests. `None` from [`Bridge::handle`] means "not a request I know".
pub trait Bridge: Send + Sync {
    fn handle(&self, request: &Json) -> Option<Json>;
}

pub struct Idle;

impl Bridge for Idle {
    fn handle(&self, _: &Json) -> Option<Json> {
        None
    }
}

pub struct Phone<E: Engine> {
    engine: E,
    sent: Mutex<VecDeque<String>>,
}

impl<E: Engine> Phone<E> {
    pub fn new(engine: E) -> Self {
        Self { engine, sent: Mutex::new(VecDeque::new()) }
    }
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn list(item: &Json) -> Vec<Json> {
    match item {
        Json::Array(rows) => rows.clone(),
        other => other["list"].as_array().cloned().unwrap_or_default(),
    }
}

fn stamp(value: &Json) -> i64 {
    value.as_str().and_then(crate::sessions::unix_seconds).unwrap_or(0)
}

fn clip(text: &str) -> (String, bool) {
    if text.chars().count() <= MAX_TEXT {
        return (text.to_owned(), false);
    }
    (text.chars().take(MAX_TEXT).collect(), true)
}

fn status_of(live: Option<&Json>) -> &'static str {
    let Some(row) = live else { return "idle" };
    if !row["waiting"].is_null() || row["status"].as_str() == Some("input") {
        "waiting"
    } else if row["status"].as_str().is_some_and(|s| s != "idle") {
        "running"
    } else {
        "idle"
    }
}

fn fit(mut reply: Json, key: &str) -> Json {
    while reply.to_string().len() > REPLY_BUDGET {
        let Some(rows) = reply[key].as_array_mut() else { break };
        if rows.pop().is_none() {
            break;
        }
        reply["cut"] = json!(true);
    }
    reply
}

fn error(id: &Json, code: &str) -> Json {
    json!({ "type": "error", "id": id, "code": code })
}

impl<E: Engine> Phone<E> {
    fn live_status(&self, chat: &str) -> &'static str {
        let rows = self.engine.first("WatchSessions", json!({})).map(|i| list(&i)).unwrap_or_default();
        status_of(rows.iter().find(|r| r["chatId"].as_str() == Some(chat)))
    }

    fn sessions(&self, id: &Json) -> Json {
        let (chats, spaces, live) = (
            self.engine.first("WatchChats", json!({})),
            self.engine.first("WatchSpaces", json!({})),
            self.engine.first("WatchSessions", json!({})),
        );
        let Ok(chats) = chats else { return error(id, "engine") };
        let live = live.map(|i| list(&i)).unwrap_or_default();
        let spaces = spaces.map(|i| list(&i)).unwrap_or_default();
        let mut chats: Vec<Json> = list(&chats).into_iter().filter(|c| c["archived"].as_bool() != Some(true) && c["id"].is_string()).collect();
        chats.sort_by_key(|c| std::cmp::Reverse(stamp(&c["lastMessageAt"]).max(stamp(&c["createdAt"]))));
        chats.truncate(SESSION_LIMIT);
        let projects: Vec<Json> = spaces
            .iter()
            .filter_map(|s| {
                let name = s["name"].as_str().filter(|n| !n.trim().is_empty());
                Some(json!({ "id": s["id"].as_str()?, "name": name.unwrap_or("Project") }))
            })
            .collect();
        let sessions: Vec<Json> = chats
            .iter()
            .map(|c| {
                let chat = c["id"].as_str().unwrap_or_default();
                let title = c["title"].as_str().filter(|t| !t.trim().is_empty()).or(c["lastMessagePreview"].as_str().filter(|t| !t.trim().is_empty()));
                json!({
                    "id": chat,
                    "title": title.map(|t| t.chars().take(120).collect::<String>()).unwrap_or_else(|| "New session".into()),
                    "project": c["spaceId"].as_str().filter(|p| projects.iter().any(|x| x["id"] == *p)),
                    "agent": c["config"]["harness"].as_str(),
                    "status": status_of(live.iter().find(|r| r["chatId"].as_str() == Some(chat))),
                    "updated": stamp(&c["lastMessageAt"]).max(stamp(&c["createdAt"])),
                })
            })
            .collect();
        fit(json!({ "type": "sessions", "id": id, "projects": projects, "sessions": sessions }), "sessions")
    }

    fn history(&self, request: &Json) -> Json {
        let id = &request["id"];
        let Some(chat) = request["chat"].as_str().filter(|c| plain_id(c)) else { return error(id, "bad_request") };
        let frame = match self.engine.first("WatchDocMessages", json!({ "chatId": chat, "openingTail": true })) {
            Ok(frame) => frame,
            Err(_) => return error(id, "engine"),
        };
        let Some(entries) = frame["reset"].as_array() else { return error(id, "unavailable") };
        let mut streaming = false;
        let all: Vec<Json> = entries
            .iter()
            .filter_map(|e| {
                let role = e["role"].as_str().filter(|r| matches!(*r, "user" | "assistant"))?;
                streaming |= e["status"].as_str() == Some("streaming");
                let text = e["parts"]
                    .as_array()?
                    .iter()
                    .filter(|p| p["kind"].as_str() == Some("text"))
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if text.trim().is_empty() {
                    return None;
                }
                let (text, cut) = clip(&text);
                Some(json!({ "id": e["id"].as_str()?, "role": role, "text": text, "cut": cut, "at": stamp(&e["createdAt"]) }))
            })
            .collect();
        let limit = request["limit"].as_u64().map_or(HISTORY_LIMIT, |l| (l as usize).clamp(1, 60));
        let end = request["before"].as_u64().map_or(all.len(), |b| (b as usize).min(all.len()));
        let from = end.saturating_sub(limit);
        let running = streaming || self.live_status(chat) != "idle";
        // Newest first while trimming, so a reply that is too big loses its oldest messages.
        let mut kept: Vec<Json> = all[from..end].iter().rev().cloned().collect();
        let mut reply = json!({ "type": "history", "id": id, "chat": chat, "total": all.len(), "running": running, "more": frame["historyPending"].as_bool() == Some(true) });
        loop {
            reply["messages"] = Json::Array(kept.iter().rev().cloned().collect());
            reply["from"] = json!(end - kept.len());
            if reply.to_string().len() <= REPLY_BUDGET || kept.len() <= 1 {
                return reply;
            }
            kept.pop();
        }
    }

    fn send(&self, request: &Json) -> Json {
        let id = &request["id"];
        let (Some(chat), Some(cid), Some(text)) = (
            request["chat"].as_str().filter(|c| plain_id(c)),
            request["cid"].as_str().filter(|c| plain_id(c)),
            request["text"].as_str().map(str::trim).filter(|t| !t.is_empty() && t.len() <= MAX_SENT),
        ) else {
            return error(id, "bad_request");
        };
        // The phone retries a send whose answer it never saw: the same `cid` is delivered once.
        if self.sent.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|seen| seen == cid) {
            return json!({ "type": "sent", "id": id, "cid": cid, "duplicate": true });
        }
        let running = self.live_status(chat) != "idle";
        match self.engine.call("QueueMessage", json!({ "chatId": chat, "text": text, "holdForTurnEnd": running })) {
            Ok(_) => {
                let mut sent = self.sent.lock().unwrap_or_else(PoisonError::into_inner);
                sent.push_back(cid.to_owned());
                while sent.len() > REMEMBERED_SENDS {
                    sent.pop_front();
                }
                json!({ "type": "sent", "id": id, "cid": cid, "queued": running })
            }
            Err(_) => error(id, "engine"),
        }
    }
}

impl<E: Engine> Bridge for Phone<E> {
    fn handle(&self, request: &Json) -> Option<Json> {
        Some(match request["type"].as_str()? {
            "sessions" => self.sessions(&request["id"]),
            "history" => self.history(request),
            "send" => self.send(request),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Fake {
        watches: HashMap<&'static str, Json>,
        calls: Mutex<Vec<(String, Json)>>,
        down: bool,
    }

    impl Engine for Fake {
        fn call(&self, method: &str, params: Json) -> Result<Json, String> {
            if self.down {
                return Err("offline".into());
            }
            self.calls.lock().unwrap().push((method.into(), params));
            Ok(json!({ "id": "q1" }))
        }
        fn first(&self, method: &str, _: Json) -> Result<Json, String> {
            if self.down {
                return Err("offline".into());
            }
            self.watches.get(method).cloned().ok_or_else(|| "none".into())
        }
    }

    fn engine() -> Fake {
        let mut fake = Fake::default();
        fake.watches.insert(
            "WatchChats",
            json!([
                { "id": "old", "title": "Older", "spaceId": "p1", "lastMessageAt": "2026-01-01T10:00:00Z", "config": { "harness": "claude" } },
                { "id": "new", "title": "", "lastMessagePreview": "Fix the build", "spaceId": "gone", "lastMessageAt": "2026-01-02T10:00:00Z" },
                { "id": "arch", "title": "Archived", "archived": true, "lastMessageAt": "2026-01-03T10:00:00Z" }
            ]),
        );
        fake.watches.insert("WatchSpaces", json!([{ "id": "p1", "name": "Website" }]));
        fake.watches.insert("WatchSessions", json!([{ "chatId": "old", "status": "working" }]));
        fake.watches.insert(
            "WatchDocMessages",
            json!({ "reset": [
                { "id": "m1", "role": "user", "parts": [{ "kind": "text", "text": "hi" }] },
                { "id": "m2", "role": "assistant", "parts": [{ "kind": "tool" }] },
                { "id": "m3", "role": "assistant", "status": "streaming", "parts": [{ "kind": "text", "text": "hello" }, { "kind": "text", "text": "there" }] },
                { "id": "m4", "role": "system", "parts": [{ "kind": "text", "text": "hidden" }] }
            ] }),
        );
        fake
    }

    fn ask(bridge: &impl Bridge, request: Json) -> Json {
        bridge.handle(&request).expect("a known request")
    }

    #[test]
    fn sessions_are_newest_first_without_archived_ones_and_know_their_project_and_status() {
        let reply = ask(&Phone::new(engine()), json!({ "type": "sessions", "id": 1 }));
        let ids: Vec<_> = reply["sessions"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["new", "old"]);
        assert_eq!(reply["sessions"][0]["title"], "Fix the build");
        assert_eq!(reply["sessions"][0]["project"], Json::Null, "a project this phone was not told about is not named");
        assert_eq!(reply["sessions"][1]["project"], "p1");
        assert_eq!(reply["sessions"][1]["status"], "running");
        assert_eq!(reply["sessions"][1]["agent"], "claude");
        assert_eq!(reply["projects"], json!([{ "id": "p1", "name": "Website" }]));
    }

    #[test]
    fn history_keeps_only_what_people_said_and_tells_when_it_is_still_streaming() {
        let reply = ask(&Phone::new(engine()), json!({ "type": "history", "id": 2, "chat": "old" }));
        let said: Vec<_> = reply["messages"].as_array().unwrap().iter().map(|m| (m["role"].as_str().unwrap(), m["text"].as_str().unwrap())).collect();
        assert_eq!(said, [("user", "hi"), ("assistant", "hello\n\nthere")]);
        assert_eq!(reply["running"], true);
        assert_eq!(reply["total"], 2);
    }

    #[test]
    fn history_pages_backwards_and_stays_within_a_frame() {
        let mut fake = engine();
        let many: Vec<Json> = (0..100).map(|i| json!({ "id": format!("m{i}"), "role": "user", "parts": [{ "kind": "text", "text": "x".repeat(2000) }] })).collect();
        fake.watches.insert("WatchDocMessages", json!({ "reset": many }));
        let phone = Phone::new(fake);
        let latest = ask(&phone, json!({ "type": "history", "id": 1, "chat": "c", "limit": 60 }));
        assert!(latest.to_string().len() <= REPLY_BUDGET, "{}", latest.to_string().len());
        let from = latest["from"].as_u64().unwrap();
        assert_eq!(latest["messages"].as_array().unwrap().last().unwrap()["id"], "m99", "the newest message always arrives");
        assert!(from > 40, "the oldest were dropped to fit");
        let older = ask(&phone, json!({ "type": "history", "id": 2, "chat": "c", "before": from, "limit": 5 }));
        assert_eq!(older["messages"].as_array().unwrap().last().unwrap()["id"], format!("m{}", from - 1));
    }

    #[test]
    fn a_long_message_is_cut_and_says_so() {
        let mut fake = engine();
        fake.watches.insert("WatchDocMessages", json!({ "reset": [{ "id": "m", "role": "assistant", "parts": [{ "kind": "text", "text": "y".repeat(20_000) }] }] }));
        let reply = ask(&Phone::new(fake), json!({ "type": "history", "id": 1, "chat": "c" }));
        assert_eq!(reply["messages"][0]["cut"], true);
        assert_eq!(reply["messages"][0]["text"].as_str().unwrap().len(), MAX_TEXT);
    }

    #[test]
    fn a_message_is_delivered_once_even_when_the_phone_asks_twice() {
        let phone = Phone::new(engine());
        let send = json!({ "type": "send", "id": 3, "chat": "new", "cid": "c-1", "text": "  go on  " });
        let first = ask(&phone, send.clone());
        assert_eq!((first["type"].as_str(), first["queued"].clone()), (Some("sent"), json!(false)));
        let again = ask(&phone, send);
        assert_eq!(again["duplicate"], true);
        let calls = phone.engine.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1, json!({ "chatId": "new", "text": "go on", "holdForTurnEnd": false }));
    }

    #[test]
    fn a_message_to_a_running_session_waits_for_the_turn_to_end() {
        let phone = Phone::new(engine());
        let reply = ask(&phone, json!({ "type": "send", "id": 1, "chat": "old", "cid": "c-2", "text": "also" }));
        assert_eq!(reply["queued"], true);
        assert_eq!(phone.engine.calls.lock().unwrap()[0].1["holdForTurnEnd"], true);
    }

    #[test]
    fn a_failed_send_is_not_remembered_so_it_can_be_retried() {
        let phone = Phone::new(Fake { down: true, ..engine() });
        let send = json!({ "type": "send", "id": 1, "chat": "new", "cid": "c-3", "text": "hello" });
        assert_eq!(ask(&phone, send)["code"], "engine");
        assert!(phone.sent.lock().unwrap().is_empty());
    }

    #[test]
    fn requests_that_are_malformed_or_unknown_are_refused() {
        let phone = Phone::new(engine());
        for bad in [
            json!({ "type": "send", "id": 1, "chat": "../x", "cid": "c", "text": "t" }),
            json!({ "type": "send", "id": 1, "chat": "c", "cid": "c", "text": "   " }),
            json!({ "type": "send", "id": 1, "chat": "c", "cid": "c", "text": "t".repeat(MAX_SENT + 1) }),
            json!({ "type": "history", "id": 1, "chat": "" }),
        ] {
            assert_eq!(ask(&phone, bad)["code"], "bad_request");
        }
        assert!(phone.handle(&json!({ "type": "approve", "id": 1 })).is_none(), "approvals are not offered");
        assert!(phone.handle(&json!({ "id": 1 })).is_none());
    }

    #[test]
    fn an_engine_that_is_not_there_is_an_error_not_an_empty_list() {
        let phone = Phone::new(Fake { down: true, ..Fake::default() });
        assert_eq!(ask(&phone, json!({ "type": "sessions", "id": 1 }))["code"], "engine");
        assert_eq!(ask(&phone, json!({ "type": "history", "id": 1, "chat": "c" }))["code"], "engine");
    }
}
