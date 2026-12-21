// A voice call with Zeren's orchestrator, on this computer's own microphone and speakers.
//
// The engine runs the call (a Codex realtime voice session whose tools list, read and message your chats); this
// side asks it to start, listens to its events for the orb and captions, and keeps the call alive with heartbeats.
// It speaks the same protocol the phone apps do, with the host's own audio standing in for the phone's WebRTC.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use serde_json::{Value as Json, json};
use zeren_proto::voice::{
    VoiceEvent, VoicePhase, VoiceRole, VoiceWork,
    remote::{AttemptKey, LOCAL_OFFER},
};
use zeren_orb::{OrbAnimator, OrbSize, OrbState, engine::Frame};
use zgx_script::{ScriptHost, Value};

use crate::engine::{
    self,
    rpc::{Rpc, Watch},
};
use crate::plugins::json_value;

const HEARTBEAT: Duration = Duration::from_secs(5);
const PEAK_FULL: f64 = 12_000.0;

/// What the call panel shows.
#[derive(Clone, Debug, PartialEq)]
struct View {
    /// idle, starting, live, ending
    phase: &'static str,
    muted: bool,
    /// What was last said, and by whom (user, assistant, or live while it is still being worked out).
    caption: String,
    role: &'static str,
    item: Option<String>,
    work: &'static str,
    playing: bool,
    error: Option<&'static str>,
    chat_id: Option<String>,
}

impl View {
    fn idle() -> Self {
        Self {
            phase: "idle",
            muted: false,
            caption: String::new(),
            role: "",
            item: None,
            work: "idle",
            playing: false,
            error: None,
            chat_id: None,
        }
    }

    fn json(&self) -> Json {
        json!({
            "phase": self.phase,
            "muted": self.muted,
            "caption": self.caption,
            "role": self.role,
            "work": self.work,
            "playing": self.playing,
            "error": self.error,
            "chatId": self.chat_id,
        })
    }

    /// What an event from the engine changes. Returns whether anything the panel shows did.
    fn hear(&mut self, event: &VoiceEvent) -> bool {
        let before = self.clone();
        match event {
            VoiceEvent::Snapshot { snapshot } => {
                self.chat_id = Some(snapshot.chat_id.clone());
                self.playing = snapshot.playing;
                self.work = match snapshot.work {
                    VoiceWork::Working => "working",
                    VoiceWork::AwaitingInput => "waiting",
                    VoiceWork::Idle => "idle",
                };
                if snapshot.phase == VoicePhase::Active && self.phase == "starting" {
                    self.phase = "live";
                }
            }
            VoiceEvent::Partial { item_id, text, .. } => {
                if self.item != *item_id || self.role != "live" {
                    self.caption.clear();
                }
                self.item = item_id.clone();
                self.role = "live";
                self.caption.push_str(text);
            }
            VoiceEvent::Final { transcript } => {
                self.item = Some(transcript.item_id.clone());
                self.role = match transcript.role {
                    VoiceRole::User => "user",
                    VoiceRole::Assistant => "assistant",
                };
                self.caption = transcript.text.clone();
            }
            VoiceEvent::InvalidatePlayout { .. } | VoiceEvent::Levels { .. } | VoiceEvent::Audio { .. } => {}
            VoiceEvent::Closed { .. } => {}
        }
        *self != before
    }
}

/// A microphone or speaker peak as 0..1, lifted so quiet speech still moves the orb.
fn level(peak: u16) -> f64 {
    (f64::from(peak) / PEAK_FULL).clamp(0.0, 1.0).sqrt()
}

/// The reason an engine refusal gives, as the code the panel words ("chatgptRequired" and so on).
fn reason_of(message: &str) -> &'static str {
    for (debug, code) in [
        ("NativeRuntimeUnavailable", "nativeRuntimeUnavailable"),
        ("ChatgptRequired", "chatgptRequired"),
        ("Busy", "busy"),
        ("WrongHarness", "wrongHarness"),
        ("DeviceUnavailable", "deviceUnavailable"),
        ("MicrophonePermissionDenied", "microphonePermissionDenied"),
        ("Unsupported", "unsupported"),
        ("Disabled", "disabled"),
        ("InvalidLease", "ended"),
    ] {
        if message.to_lowercase().contains(&debug.to_lowercase()) {
            return code;
        }
    }
    if message == "offline" { "offline" } else { "failed" }
}

fn reason_code(reason: Option<zeren_proto::voice::VoiceRejection>) -> Option<&'static str> {
    reason.map(|r| reason_of(&format!("{r:?}")))
}

/// The orb the phone apps draw (the same crate), stepped here and drawn by the panel.
struct Orb {
    animator: OrbAnimator,
    frame: Frame,
}

impl Orb {
    fn new() -> Self {
        Self {
            animator: OrbAnimator::new(OrbState::Breathing, OrbSize::Hero).with_transition(Duration::from_millis(300)),
            frame: Frame::new(),
        }
    }

    /// The next frame as numbers: lines are x1 y1 x2 y2 width shade alpha, dots are x y radius shade alpha.
    fn step(&mut self, view: &View, levels: (f32, f32), animating: bool) -> Json {
        let want = orb_state(view);
        if self.animator.state() != want {
            self.animator.set_state(want, &self.frame);
        }
        let (mic, speaker) = if view.phase == "live" && !view.muted { levels } else { (0.0, 0.0) };
        let now = Instant::now();
        self.animator.set_audio_levels(mic, speaker, now);
        self.animator.tick(now, animating, false);
        self.animator.draw(&mut self.frame);
        let r_min = self.animator.r_min();
        let round = |v: f32| (f64::from(v) * 100.0).round() / 100.0;
        let lines: Vec<f64> = self
            .frame
            .lines
            .iter()
            .filter(|l| l.a >= 0.02)
            .flat_map(|l| [l.x1, l.y1, l.x2, l.y2, l.w, l.white, l.a])
            .map(round)
            .collect();
        let dots: Vec<f64> = self
            .frame
            .dots
            .iter()
            .filter(|d| d.a >= 0.02)
            .flat_map(|d| [d.x, d.y, d.r.max(r_min), d.white, d.a])
            .map(round)
            .collect();
        json!({ "size": self.animator.pixels(), "lines": lines, "dots": dots })
    }
}

fn orb_state(view: &View) -> OrbState {
    if view.phase == "starting" {
        OrbState::Connecting
    } else if view.phase != "live" || view.muted {
        OrbState::Breathing
    } else if view.playing {
        OrbState::Composing
    } else if view.work == "working" {
        OrbState::Working
    } else if view.work == "waiting" {
        OrbState::Solving
    } else {
        OrbState::Listening
    }
}

struct Call {
    orb: RefCell<Orb>,
    orb_shared: zgx_script::Shared,
    audio: Cell<(f32, f32)>,
    animating: Cell<bool>,
    view: RefCell<View>,
    shared: zgx_script::Shared,
    levels: zgx_script::Shared,
    /// Bumped by every start and stop, so a call that was ended never touches the panel again.
    run: Cell<u64>,
    watch: RefCell<Option<Watch>>,
    lease: RefCell<Option<Json>>,
    host: RefCell<String>,
    sequence: Cell<u64>,
    closed: RefCell<Option<Option<&'static str>>>,
    heard: Cell<bool>,
    generation: Cell<u64>,
}

impl Call {
    fn publish(&self) {
        let now = json_value(&self.view.borrow().json());
        if self.shared.signal().with_untracked(Value::clone) != now {
            self.shared.set(now);
        }
    }

    /// Steps the orb at about 30 frames a second while a call is up, then leaves it still.
    fn animate(self: &Rc<Self>) {
        if self.animating.replace(true) {
            return;
        }
        let me = self.clone();
        engine::get().spawn(async move {
            loop {
                let on = me.view.borrow().phase != "idle";
                let frame = me.orb.borrow_mut().step(&me.view.borrow(), me.audio.get(), on);
                me.orb_shared.set(json_value(&frame));
                if !on {
                    break;
                }
                zgx::timer::sleep(Duration::from_millis(33)).await;
            }
            me.animating.set(false);
        });
    }

    fn set(&self, change: impl FnOnce(&mut View)) {
        change(&mut self.view.borrow_mut());
        self.publish();
    }

    fn envelope(&self, payload: Json) -> Json {
        json!({ "targetDeviceId": *self.host.borrow(), "payload": payload })
    }

    fn lease(&self) -> Json {
        self.lease.borrow().clone().unwrap_or(Json::Null)
    }

    async fn report(&self, rpc: &Rpc) -> Result<(), String> {
        let sequence = self.sequence.get() + 1;
        self.sequence.set(sequence);
        let body = json!({
            "lease": self.lease(),
            "sequence": sequence,
            "muted": self.view.borrow().muted,
            "state": "ready",
        });
        rpc.call_with_timeout("ReportVoiceMediaV2", self.envelope(body), Duration::from_secs(10))
            .await
            .map(|_| ())
    }

    fn heard_event(&self, item: Json, run: u64) {
        if self.run.get() != run {
            return;
        }
        self.heard.set(true);
        let Ok(event) = serde_json::from_value::<VoiceEvent>(item) else { return };
        let current = self.generation.get();
        match &event {
            VoiceEvent::Levels { generation, microphone, speaker } if current == 0 || *generation == current => {
                let (mic, speaker) = (level(*microphone), level(*speaker));
                self.audio.set((mic as f32, speaker as f32));
                self.levels.set(json_value(&json!({ "mic": mic, "speaker": speaker })));
                return;
            }
            VoiceEvent::Closed { reason, .. } => {
                *self.closed.borrow_mut() = Some(reason_code(*reason));
                return;
            }
            _ => {}
        }
        if self.view.borrow_mut().hear(&event) {
            self.publish();
        }
    }
}

async fn run(call: Rc<Call>, rpc: Rpc, run: u64) -> Result<(), String> {
    let host = engine::local_device(&rpc).await.ok_or("offline")?;
    *call.host.borrow_mut() = host;
    let config = zeren_proto::ChatConfig {
        harness: zeren_proto::HarnessId::Codex,
        model: None,
        reasoning: None,
        unrecognized_reasoning: None,
        unrecognized_sandbox: None,
        model_options: Default::default(),
        sandbox: zeren_proto::SandboxLevel::WorkspaceWrite,
        access: Default::default(),
        plan: false,
    };
    let key = AttemptKey::new();
    let prepare = json!({ "attemptKey": key, "config": config, "voice": Json::Null });
    let prepared = rpc
        .call_with_timeout("PrepareVoiceV2", call.envelope(prepare), Duration::from_secs(65))
        .await?;
    let lease = prepared["lease"].clone();
    if call.run.get() != run {
        // Hung up while the engine was still setting the call up: it was never ours to keep, so end it there.
        let _ = rpc.call_with_timeout("StopVoiceV2", call.envelope(lease), Duration::from_secs(8)).await;
        return Ok(());
    }
    *call.lease.borrow_mut() = Some(lease);
    if let Some(generation) = prepared["lease"]["voice"]["generation"].as_u64() {
        call.generation.set(generation);
    }

    let heard = Rc::downgrade(&call);
    *call.watch.borrow_mut() = Some(rpc.watch("OwnVoiceV2", call.envelope(call.lease()), move |item| {
        if let Some(call) = heard.upgrade() {
            call.heard_event(item, run);
        }
    }));
    // The engine takes the call as owned once it has read the subscription; the first event is the sign of it.
    let mut waited = 0;
    while !call.heard.get() && waited < 60 && call.run.get() == run {
        zgx::timer::sleep(Duration::from_millis(50)).await;
        waited += 1;
    }

    // The engine drops a call whose owner goes 15s without a report, and setting up the audio can take longer than
    // that, so the heartbeat runs from the first event on, as the phones' does.
    let (beat, beat_rpc) = (call.clone(), rpc.clone());
    engine::get().spawn(async move {
        loop {
            zgx::timer::sleep(HEARTBEAT).await;
            if beat.run.get() != run || beat.report(&beat_rpc).await.is_err() {
                break;
            }
        }
    });

    let negotiation = AttemptKey::new();
    let negotiate = json!({ "lease": call.lease(), "negotiationId": negotiation.clone(), "offer": LOCAL_OFFER });
    if let Err(message) = rpc
        .call_with_timeout("NegotiateVoiceV2", call.envelope(negotiate), Duration::from_secs(95))
        .await
    {
        // The engine says why it closed the call (no voice runtime, say) in an event just after refusing.
        for _ in 0..10 {
            if let Some(Some(code)) = call.closed.borrow_mut().take() {
                return Err(code.to_owned());
            }
            zgx::timer::sleep(Duration::from_millis(50)).await;
        }
        return Err(message);
    }
    let confirm = json!({ "lease": call.lease(), "negotiationId": negotiation, "muted": call.view.borrow().muted });
    rpc.call_with_timeout("ConfirmVoiceMediaV2", call.envelope(confirm), Duration::from_secs(8))
        .await?;
    if call.run.get() != run {
        return Ok(());
    }
    call.set(|v| v.phase = "live");

    let tick = Duration::from_millis(200);
    while call.run.get() == run {
        if let Some(reason) = call.closed.borrow_mut().take() {
            return match reason {
                Some(code) => Err(code.to_owned()),
                None => Ok(()),
            };
        }
        if rpc.is_closed() {
            return Err("offline".into());
        }
        zgx::timer::sleep(tick).await;
    }
    Ok(())
}

impl Call {
    fn start(self: &Rc<Self>) {
        if self.view.borrow().phase != "idle" {
            return;
        }
        let run_id = self.run.get() + 1;
        self.run.set(run_id);
        *self.view.borrow_mut() = View { phase: "starting", ..View::idle() };
        self.heard.set(false);
        self.sequence.set(0);
        self.generation.set(0);
        *self.closed.borrow_mut() = None;
        self.levels.set(json_value(&json!({ "mic": 0.0, "speaker": 0.0 })));
        self.audio.set((0.0, 0.0));
        self.publish();
        self.animate();
        let me = self.clone();
        engine::get().spawn(async move {
            let Some(rpc) = engine::get().connection(Duration::from_secs(10)).await else {
                me.finish(run_id, Err("offline".into())).await;
                return;
            };
            let result = run(me.clone(), rpc, run_id).await;
            me.finish(run_id, result).await;
        });
    }

    /// Ends the call it belongs to (a later call's panel is left alone) and tells the engine to hang up.
    async fn finish(self: &Rc<Self>, run_id: u64, result: Result<(), String>) {
        if self.run.get() != run_id {
            return;
        }
        let lease = self.lease.borrow_mut().take();
        self.watch.borrow_mut().take();
        self.run.set(run_id + 1);
        if let Err(message) = &result {
            eprintln!("zeren-zgx: voice: the call ended: {message}");
        }
        let error = result.err().map(|message| reason_of(&message));
        self.audio.set((0.0, 0.0));
        self.set(|v| {
            *v = View { error, ..View::idle() };
        });
        self.levels.set(json_value(&json!({ "mic": 0.0, "speaker": 0.0 })));
        if let (Some(lease), Some(rpc)) = (lease, engine::get().current()) {
            let envelope = self.envelope(lease);
            let _ = rpc.call_with_timeout("StopVoiceV2", envelope, Duration::from_secs(8)).await;
        }
    }

    fn stop(self: &Rc<Self>) {
        let phase = self.view.borrow().phase;
        if phase == "idle" || phase == "ending" {
            return;
        }
        let run_id = self.run.get();
        self.set(|v| v.phase = "ending");
        let me = self.clone();
        engine::get().spawn(async move {
            me.finish(run_id, Ok(())).await;
        });
    }

    /// Clears a call that ended with a reason (the panel's way of saying it was seen).
    fn dismiss(&self) {
        if self.view.borrow().phase == "idle" {
            self.set(|v| *v = View::idle());
        }
    }

    fn mute(self: &Rc<Self>, on: bool) {
        self.set(|v| v.muted = on);
        if self.view.borrow().phase != "live" {
            return;
        }
        let me = self.clone();
        engine::get().spawn(async move {
            if let Some(rpc) = engine::get().current() {
                let _ = me.report(&rpc).await;
            }
        });
    }
}

/// The panel says "system" for the default; the engine takes its absence. No names at all only asks.
fn devices_params(microphone: Option<String>, speaker: Option<String>) -> Json {
    if microphone.is_none() && speaker.is_none() {
        return json!({});
    }
    let named = |name: Option<String>| name.filter(|n| n != "system");
    json!({ "select": { "microphone": named(microphone), "speaker": named(speaker) } })
}

pub fn install(host: &ScriptHost) {
    let call = Rc::new(Call {
        orb: RefCell::new(Orb::new()),
        orb_shared: host.shared("voice_call_orb", json_value(&json!({ "size": 0, "lines": [], "dots": [] }))),
        audio: Cell::new((0.0, 0.0)),
        animating: Cell::new(false),
        view: RefCell::new(View::idle()),
        shared: host.shared("voice_call", json_value(&View::idle().json())),
        levels: host.shared("voice_call_levels", json_value(&json!({ "mic": 0.0, "speaker": 0.0 }))),
        run: Cell::new(0),
        watch: RefCell::default(),
        lease: RefCell::default(),
        host: RefCell::default(),
        sequence: Cell::new(0),
        closed: RefCell::default(),
        heard: Cell::new(false),
        generation: Cell::new(0),
    });
    let c = call.clone();
    host.action("voice.start", move |_| c.start());
    let c = call.clone();
    host.action("voice.stop", move |_| c.stop());
    let c = call.clone();
    host.action("voice.dismiss", move |_| c.dismiss());
    host.async_action("voice.devices", |args| {
        let pick = |key| match args.field(key) {
            Some(Value::String(name)) => Some(name.to_string()),
            _ => None,
        };
        let params = devices_params(pick("microphone"), pick("speaker"));
        async move {
            let found = engine::get().call("VoiceDevices", params).await?;
            Ok::<_, String>(json_value(&found))
        }
    });
    let c = call;
    host.action("voice.mute", move |args| c.mute(matches!(args.field("on"), Some(Value::Bool(true)))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeren_proto::voice::{VoiceSnapshot, VoiceTranscript};

    fn snapshot(phase: VoicePhase, work: VoiceWork, playing: bool) -> VoiceEvent {
        VoiceEvent::Snapshot {
            snapshot: VoiceSnapshot {
                session_id: "s".into(),
                chat_id: "voice-orchestrator-1".into(),
                generation: 1,
                phase,
                muted: false,
                playing,
                work,
                reason: None,
                voice: None,
                voices: vec![],
            },
        }
    }

    #[test]
    fn a_call_goes_live_when_the_engine_says_so_and_follows_what_the_agents_are_doing() {
        let mut v = View { phase: "starting", ..View::idle() };
        assert!(v.hear(&snapshot(VoicePhase::Starting, VoiceWork::Idle, false)) || v.phase == "starting");
        assert_eq!(v.phase, "starting");
        assert!(v.hear(&snapshot(VoicePhase::Active, VoiceWork::Working, true)));
        assert_eq!((v.phase, v.work, v.playing), ("live", "working", true));
        assert!(!v.hear(&snapshot(VoicePhase::Active, VoiceWork::Working, true)));
    }

    #[test]
    fn live_words_pile_up_per_item_and_a_final_one_replaces_them() {
        let mut v = View::idle();
        let partial = |item: &str, text: &str| VoiceEvent::Partial {
            generation: 1,
            item_id: Some(item.into()),
            text: text.into(),
        };
        v.hear(&partial("a", "Check "));
        v.hear(&partial("a", "the build"));
        assert_eq!((v.caption.as_str(), v.role), ("Check the build", "live"));
        v.hear(&partial("b", "Sure"));
        assert_eq!(v.caption, "Sure");
        v.hear(&VoiceEvent::Final {
            transcript: VoiceTranscript {
                session_id: "s".into(),
                item_id: "b".into(),
                role: VoiceRole::Assistant,
                text: "Sure, on it.".into(),
                promoted_message_id: None,
            },
        });
        assert_eq!((v.caption.as_str(), v.role), ("Sure, on it.", "assistant"));
    }

    #[test]
    fn levels_are_lifted_and_refusals_become_codes_the_panel_words() {
        assert_eq!(level(0), 0.0);
        assert!(level(1200) > 0.3 && level(1200) < 0.4);
        assert_eq!(level(u16::MAX), 1.0);
        assert_eq!(reason_of("voice unavailable: NativeRuntimeUnavailable"), "nativeRuntimeUnavailable");
        assert_eq!(reason_of("voice unavailable: ChatgptRequired"), "chatgptRequired");
        assert_eq!(reason_of("timed out"), "failed");
        assert_eq!(reason_of("offline"), "offline");
    }

    #[test]
    fn the_orb_draws_something_for_every_state_the_call_can_be_in() {
        let mut orb = Orb::new();
        for (phase, muted, playing, work) in [
            ("starting", false, false, "idle"),
            ("live", false, false, "idle"),
            ("live", true, false, "idle"),
            ("live", false, true, "idle"),
            ("live", false, false, "working"),
            ("live", false, false, "waiting"),
        ] {
            let view = View { phase, muted, playing, work, ..View::idle() };
            let frame = orb.step(&view, (0.5, 0.8), true);
            assert_eq!(frame["size"].as_f64(), Some(128.0));
            assert!(!frame["dots"].as_array().unwrap().is_empty(), "{phase} {muted} {playing} {work}");
        }
    }

    #[test]
    fn the_default_device_is_sent_as_none() {
        assert_eq!(devices_params(None, None), json!({}));
        assert_eq!(
            devices_params(Some("system".into()), Some("Headset".into())),
            json!({ "select": { "microphone": null, "speaker": "Headset" } })
        );
    }
}
