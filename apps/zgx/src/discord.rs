//! Discord Rich Presence (docs/discord-presence.md).
//!
//! Talks to the Discord desktop app over its local IPC pipe/socket: nothing leaves the machine except what
//! Discord itself shows. The settings page (ui/screens/settings/discord.luau) decides what to share and sends the
//! numbers it has read from the engine's usage ledger; this file only formats them, so a field the UI doesn't
//! send is a field that isn't shown.

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use serde_json::{Value as Json, json};
use zgx_script::{ScriptHost, Value};

use crate::auth::text;

/// The Discord application whose name and artwork are shown. Empty until a maintainer creates the application
/// (see docs/discord-presence.md); `ZEREN_DISCORD_APP_ID` overrides it at run time or build time.
const DEFAULT_APP_ID: &str = "1583803687287914528";
const LARGE_IMAGE: &str = "zeren";

/// The small corner picture: the agent in use, by the art-asset key of its icon (docs/discord-presence.md lists the
/// files). Matched on the name the engine reports; an agent without an icon here simply shows none.
fn agent_icon(agent: &str) -> Option<&'static str> {
    let name = agent.to_ascii_lowercase();
    // "pi" is matched as a whole word so it never catches the middle of another name (Copilot).
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    if name.contains("oh my pi") || words.contains(&"omp") {
        return Some("omp");
    }
    [
        ("devin", "devin"),
        ("grok", "grok"),
        ("hermes", "hermes"),
        ("claude", "claude"),
        ("codex", "openai"),
        ("openai", "openai"),
        ("chatgpt", "openai"),
        ("gpt", "openai"),
        ("antigravity", "antigravity"),
        ("muse", "muse"),
        ("cursor", "cursor"),
        ("opencode", "opencode"),
    ]
    .into_iter()
    .find(|(word, _)| name.contains(word))
    .map(|(_, key)| key)
    .or_else(|| words.contains(&"pi").then_some("pi"))
}
const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const RETRY: Duration = Duration::from_secs(15);
const MAX_FRAME: usize = 64 * 1024;

const OFF: u8 = 0;
const NO_APP_ID: u8 = 1;
const WAITING: u8 = 2;
const CONNECTED: u8 = 3;
static STATUS: AtomicU8 = AtomicU8::new(OFF);

fn status_name() -> &'static str {
    match STATUS.load(Ordering::Relaxed) {
        NO_APP_ID => "no_app_id",
        WAITING => "waiting",
        CONNECTED => "connected",
        _ => "off",
    }
}

fn valid_id(id: &str) -> bool {
    (17..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

fn app_id() -> Option<String> {
    // An empty value (an unset CI variable bakes in "") counts as not set.
    let id = std::env::var("ZEREN_DISCORD_APP_ID")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| option_env!("ZEREN_DISCORD_APP_ID").filter(|v| !v.trim().is_empty()).map(str::to_owned))
        .unwrap_or_else(|| DEFAULT_APP_ID.to_owned());
    let id = id.trim().to_owned();
    valid_id(&id).then_some(id)
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Show {
    agent: bool,
    tokens: bool,
    cost: bool,
    elapsed: bool,
}

/// What the settings page sent: the choices and the numbers it has. `None` means "not known", never zero.
#[derive(Debug, Default, Clone, PartialEq)]
struct Snapshot {
    show: Show,
    total: bool,
    agent: Option<String>,
    working: bool,
    input: Option<u64>,
    output: Option<u64>,
    cost: Option<f64>,
    started: Option<i64>,
}

fn count(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0).map(|n| n as u64)
}

fn flag(args: &Value, key: &str) -> bool {
    matches!(args.field(key), Some(Value::Bool(true)))
}

fn snapshot(args: &Value) -> Snapshot {
    Snapshot {
        show: Show { agent: flag(args, "show_agent"), tokens: flag(args, "show_tokens"), cost: flag(args, "show_cost"), elapsed: flag(args, "show_elapsed") },
        total: args.field("scope").map(text).as_deref() == Some("total"),
        agent: args.field("agent").map(text).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
        working: flag(args, "working"),
        input: count(args.field("input_tokens")),
        output: count(args.field("output_tokens")),
        cost: args.field("cost").and_then(Value::as_f64).filter(|c| c.is_finite() && *c >= 0.0),
        started: count(args.field("started")).map(|s| s as i64),
    }
}

fn short(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.2}M", n as f64 / 1e6),
        _ => format!("{:.2}B", n as f64 / 1e9),
    }
}

fn clip(s: &str) -> String {
    s.chars().take(48).collect()
}

/// The activity Discord shows. Only the agent's name, the numbers the user switched on, and a start time go in:
/// no project, prompt, path or conversation ever reaches this function.
fn activity(s: &Snapshot) -> Json {
    let details = match (&s.agent, s.show.agent) {
        (Some(agent), true) if s.working => format!("Working with {}", clip(agent)),
        (Some(agent), true) => format!("Using {}", clip(agent)),
        _ => "Using Zeren".to_owned(),
    };
    let mut parts = Vec::new();
    if s.show.tokens {
        parts.push(match (s.input, s.output) {
            (None, None) => "Usage unavailable".to_owned(),
            (Some(input), Some(output)) => {
                format!("{} tokens ({} in · {} out)", short(input.saturating_add(output)), short(input), short(output))
            }
            // Only one side reported: say that side, not a zero for the other.
            (Some(input), None) => format!("{} tokens in", short(input)),
            (None, Some(output)) => format!("{} tokens out", short(output)),
        });
    }
    if s.show.cost {
        // No cost is better than a made-up one: the harness reports it, or it is left out.
        if let Some(cost) = s.cost {
            parts.push(format!("est. ${cost:.2}"));
        }
    }
    let mut assets = json!({ "large_image": LARGE_IMAGE, "large_text": "Zeren" });
    if let (Some(agent), true) = (&s.agent, s.show.agent) {
        if let Some(icon) = agent_icon(agent) {
            assets["small_image"] = json!(icon);
            assets["small_text"] = json!(clip(agent));
        }
    }
    let mut out = json!({ "details": details, "assets": assets });
    if !parts.is_empty() {
        let scope = if s.total { "Total" } else { "Session" };
        out["state"] = json!(format!("{scope}: {}", parts.join(" · ")));
    }
    if let (true, Some(start)) = (s.show.elapsed, s.started) {
        out["timestamps"] = json!({ "start": start });
    }
    out
}

fn frame(op: u32, payload: &Json) -> Vec<u8> {
    let body = payload.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn read_frame(from: &mut (impl Read + ?Sized)) -> io::Result<(u32, Json)> {
    let mut head = [0u8; 8];
    from.read_exact(&mut head)?;
    let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut body = vec![0u8; len];
    from.read_exact(&mut body)?;
    Ok((op, serde_json::from_slice(&body).unwrap_or(Json::Null)))
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

#[cfg(windows)]
fn open_pipe() -> Option<Box<dyn Pipe>> {
    (0..10).find_map(|n| {
        let file = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\?\pipe\discord-ipc-{n}")).ok()?;
        Some(Box::new(file) as Box<dyn Pipe>)
    })
}

#[cfg(unix)]
fn open_pipe() -> Option<Box<dyn Pipe>> {
    use std::os::unix::net::UnixStream;
    let mut dirs: Vec<String> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().filter_map(|k| std::env::var(k).ok()).collect();
    dirs.push("/tmp".into());
    let mut roots = Vec::new();
    for dir in dirs {
        roots.push(dir.clone());
        roots.push(format!("{dir}/app/com.discordapp.Discord"));
        roots.push(format!("{dir}/snap.discord"));
    }
    for root in roots {
        for n in 0..10 {
            if let Ok(stream) = UnixStream::connect(format!("{root}/discord-ipc-{n}")) {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                return Some(Box::new(stream));
            }
        }
    }
    None
}

#[cfg(not(any(windows, unix)))]
fn open_pipe() -> Option<Box<dyn Pipe>> {
    None
}

fn connect(app_id: &str) -> Option<Box<dyn Pipe>> {
    let mut pipe = open_pipe()?;
    pipe.write_all(&frame(OP_HANDSHAKE, &json!({ "v": 1, "client_id": app_id }))).ok()?;
    let (op, answer) = read_frame(&mut pipe).ok()?;
    (op == OP_FRAME && answer["evt"] == "READY").then_some(pipe)
}

fn set_activity(pipe: &mut dyn Pipe, activity: Option<&Json>, nonce: &mut u64) -> io::Result<()> {
    *nonce += 1;
    let request = json!({
        "cmd": "SET_ACTIVITY",
        "args": { "pid": std::process::id(), "activity": activity },
        "nonce": nonce.to_string(),
    });
    pipe.write_all(&frame(OP_FRAME, &request))?;
    // Discord answers every request; reading it keeps the pipe from filling and tells a dead connection from a live one.
    read_frame(pipe).map(|_| ())
}

fn worker(app_id: String, rx: mpsc::Receiver<Option<Json>>) {
    let mut pipe: Option<Box<dyn Pipe>> = None;
    let mut wanted: Option<Json> = None;
    let mut shown: Option<Option<Json>> = None;
    let mut nonce = 0u64;
    loop {
        match rx.recv_timeout(RETRY) {
            Ok(next) => wanted = next,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while let Ok(next) = rx.try_recv() {
            wanted = next;
        }
        if wanted.is_none() && shown.is_none() {
            STATUS.store(OFF, Ordering::Relaxed);
            continue;
        }
        if pipe.is_none() {
            pipe = connect(&app_id);
            shown = None;
            STATUS.store(if pipe.is_some() { CONNECTED } else { WAITING }, Ordering::Relaxed);
        }
        let Some(open) = pipe.as_mut() else { continue };
        if shown.as_ref() == Some(&wanted) {
            continue;
        }
        match set_activity(open.as_mut(), wanted.as_ref(), &mut nonce) {
            Ok(()) if wanted.is_none() => {
                // Cleared: let go of Discord until something is to be shown again.
                pipe = None;
                shown = None;
                STATUS.store(OFF, Ordering::Relaxed);
            }
            Ok(()) => shown = Some(wanted.clone()),
            Err(_) => {
                pipe = None;
                shown = None;
                STATUS.store(WAITING, Ordering::Relaxed);
            }
        }
    }
}

fn sender(app_id: &str) -> mpsc::Sender<Option<Json>> {
    static WORKER: OnceLock<Mutex<mpsc::Sender<Option<Json>>>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            let id = app_id.to_owned();
            std::thread::spawn(move || worker(id, rx));
            Mutex::new(tx)
        })
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

pub fn install(host: &ScriptHost) {
    host.async_action("discord.set", |args| async move {
        let on = flag(&args, "enabled");
        if !on && STATUS.load(Ordering::Relaxed) == OFF {
            return Ok(Value::from("off"));
        }
        let Some(id) = app_id() else {
            if on {
                STATUS.store(NO_APP_ID, Ordering::Relaxed);
            }
            return Ok(Value::from(if on { "no_app_id" } else { "off" }));
        };
        let wanted = on.then(|| activity(&snapshot(&args)));
        let _ = sender(&id).send(wanted);
        if on && STATUS.load(Ordering::Relaxed) == OFF {
            STATUS.store(WAITING, Ordering::Relaxed);
        }
        Ok(Value::from(if on { status_name() } else { "off" }))
    });
    host.async_action("discord.status", |_| async {
        if STATUS.load(Ordering::Relaxed) == NO_APP_ID && app_id().is_some() {
            STATUS.store(OFF, Ordering::Relaxed);
        }
        Ok(Value::from(status_name()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Snapshot {
        Snapshot {
            show: Show { agent: true, tokens: true, cost: true, elapsed: true },
            agent: Some("Claude Code".into()),
            working: false,
            input: Some(8_100),
            output: Some(4_200),
            cost: Some(0.4237),
            started: Some(1_700_000_000),
            ..Snapshot::default()
        }
    }

    #[test]
    fn everything_switched_on_is_shown_and_the_cost_is_an_estimate() {
        let a = activity(&all());
        assert_eq!(a["details"], "Using Claude Code");
        assert_eq!(a["state"], "Session: 12.3K tokens (8.1K in · 4.2K out) · est. $0.42");
        assert_eq!(a["timestamps"]["start"], 1_700_000_000);
    }

    #[test]
    fn a_working_agent_is_said_to_be_working_and_a_total_says_so() {
        let mut s = all();
        s.working = true;
        s.total = true;
        let a = activity(&s);
        assert_eq!(a["details"], "Working with Claude Code");
        assert!(a["state"].as_str().unwrap().starts_with("Total: "));
    }

    #[test]
    fn nothing_switched_on_shows_only_that_zeren_is_in_use() {
        let mut s = all();
        s.show = Show::default();
        let a = activity(&s);
        assert_eq!(a["details"], "Using Zeren");
        assert!(a.get("state").is_none());
        assert!(a.get("timestamps").is_none());
    }

    #[test]
    fn unknown_usage_is_said_so_and_an_unknown_cost_is_left_out() {
        let mut s = all();
        s.input = None;
        s.output = None;
        s.cost = None;
        let a = activity(&s);
        assert_eq!(a["state"], "Session: Usage unavailable");
        assert!(!a.to_string().contains('$'));
    }

    #[test]
    fn only_one_known_side_of_the_tokens_is_not_invented_for_the_other() {
        let mut s = all();
        s.show.cost = false;
        s.input = Some(1_500);
        s.output = None;
        assert_eq!(activity(&s)["state"], "Session: 1.5K tokens in");
    }

    #[test]
    fn the_start_time_is_left_out_unless_elapsed_time_is_on_and_known() {
        let mut s = all();
        s.show.elapsed = false;
        assert!(activity(&s).get("timestamps").is_none());
        let mut s = all();
        s.started = None;
        assert!(activity(&s).get("timestamps").is_none());
    }

    #[test]
    fn the_agent_stays_private_when_its_switch_is_off() {
        let mut s = all();
        s.show.agent = false;
        assert!(!activity(&s).to_string().contains("Claude"));
    }

    #[test]
    fn the_agent_in_use_gets_its_small_icon_only_when_shown() {
        let names = ["Claude Code", "Codex", "ChatGPT", "Antigravity", "Muse Spark", "Cursor", "OpenCode"];
        let keys: Vec<_> = names.iter().map(|n| agent_icon(n).unwrap()).collect();
        assert_eq!(keys, ["claude", "openai", "openai", "antigravity", "muse", "cursor", "opencode"]);
        assert_eq!(
            ["Devin", "Grok", "Hermes", "Pi", "Oh My Pi", "OMP"].map(|n| agent_icon(n).unwrap()),
            ["devin", "grok", "hermes", "pi", "omp", "omp"]
        );
        assert!(agent_icon("GitHub Copilot").is_none());
        assert!(agent_icon("Some New Agent").is_none());
        let mut s = all();
        s.agent = Some("Claude Code".into());
        assert_eq!(activity(&s)["assets"]["small_image"], "claude");
        assert_eq!(activity(&s)["assets"]["small_text"], "Claude Code");
        s.show.agent = false;
        assert!(activity(&s)["assets"].get("small_image").is_none());
        s.show.agent = true;
        s.agent = Some("Some New Agent".into());
        assert!(activity(&s)["assets"].get("small_image").is_none());
    }

    #[test]
    fn nothing_but_the_known_fields_ever_goes_out() {
        let a = activity(&all());
        let mut keys: Vec<&str> = a.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["assets", "details", "state", "timestamps"]);
    }

    #[test]
    fn big_numbers_are_short() {
        assert_eq!([short(999), short(1_500), short(2_340_000), short(5_000_000_000)], ["999", "1.5K", "2.34M", "5.00B"]);
    }

    #[test]
    fn an_application_id_is_the_digits_discord_hands_out() {
        assert!(valid_id("1234567890123456789"));
        assert!(!valid_id(""));
        assert!(!valid_id("12345"));
        assert!(!valid_id("12345678901234567x"));
    }

    #[test]
    fn frames_round_trip_and_an_oversized_one_is_refused() {
        let bytes = frame(OP_FRAME, &json!({ "cmd": "SET_ACTIVITY" }));
        let (op, body) = read_frame(&mut &bytes[..]).unwrap();
        assert_eq!((op, body["cmd"].as_str()), (OP_FRAME, Some("SET_ACTIVITY")));
        let mut huge = Vec::new();
        huge.extend_from_slice(&1u32.to_le_bytes());
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_frame(&mut &huge[..]).is_err());
    }
}
