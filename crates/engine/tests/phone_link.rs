//! Phone link, end to end over real P2P networking: a phone's client pairs
//! with this engine by its link code (the person at the computer allows it),
//! then — with no edge anywhere — sees the computer's workspace, starts a
//! chat on it, sends a message, and reads the agent's reply. Removing the
//! phone cuts it off.
//!
//! Needs network access for iroh's relays/discovery only as a fallback: the
//! code carries this machine's direct addresses, which the phone dials.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;

use zeren_doc::{MessagePart, MessageRole};
use zeren_engine::phone_link::PhoneLink;
use zeren_engine::{EngineCore, EngineProfile, HarnessRegistry};
use zeren_harness::{Harness, HarnessError, RunControls};
use zeren_proto::{
    AgentEvent, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest, SteeringMode,
};

struct OneLinerHarness;

#[async_trait]
impl Harness for OneLinerHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "OneLiner"
    }
    fn supports_steering(&self) -> bool {
        false
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::TurnBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[ReasoningLevel::Medium]
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        _controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        let events: Vec<Result<AgentEvent, HarnessError>> = vec![
            Ok(AgentEvent::SessionStarted {
                harness: HarnessId::Mock,
                model: "mock-1".into(),
                tools: vec![],
                cwd: request.cwd.clone(),
                session_id: "sess-phone".into(),
                assistant_message_id: "a-1".into(),
            }),
            Ok(AgentEvent::TextDelta {
                text: "the codeword is PINEAPPLE".into(),
            }),
            Ok(AgentEvent::Done {
                status: DoneStatus::Completed,
                result: None,
                error: None,
                session_id: Some("sess-phone".into()),
            }),
        ];
        Ok(futures::stream::iter(events).boxed())
    }
}

struct Quiet;

impl zeren_client::ClientListener for Quiet {
    fn on_event(&self, _event: zeren_client::ClientEvent) {}
}

async fn wait_for<F>(mut predicate: F, what: &str, secs: u64)
where
    F: FnMut() -> bool,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    while !predicate() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn reply_text(session: &zeren_client::SessionHandle) -> String {
    session
        .snapshot()
        .entries
        .iter()
        .filter(|e| e.role() == MessageRole::Assistant)
        .flat_map(|e| e.parts().to_vec())
        .filter_map(|part| match part {
            MessagePart::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_phone_runs_a_chat_on_the_computer() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("zeren_engine::phone_link=debug,zeren_link=debug,warn")
        .with_test_writer()
        .try_init();
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("computer");
    let registry = HarnessRegistry::new();
    registry.register(Arc::new(OneLinerHarness));
    let core = EngineCore::assemble_with_profile(
        EngineProfile::local(&data).unwrap(),
        Arc::new(registry),
        HarnessId::Mock,
        None,
    )
    .expect("engine core assembles");

    let link = PhoneLink::open(
        &data,
        zeren_link::ComputerInfo {
            device_id: core.device_id.clone(),
            name: "Test computer".into(),
            org_id: core.workspace.org_id().to_string(),
            user_id: "local-user".into(),
        },
    );
    link.start(
        core.rpc_service(),
        core.doc_host.clone(),
        core.workspace.clone(),
    );
    assert!(
        !link.status().running,
        "nothing listens before a phone links"
    );

    // Settings → Phone → "Link a phone".
    let status = link.start_pairing().await.expect("a pairing window opens");
    let url = status.pairing.expect("a link code").url;
    assert!(url.starts_with("zeren://link?t="));

    // The person at the computer allows the phone once it asks.
    let approver = {
        let link = link.clone();
        tokio::spawn(async move {
            let mut rx = link.watch();
            loop {
                let request = rx.borrow_and_update().request.clone();
                if let Some(request) = request {
                    link.decide(&request.id, true)
                        .expect("the request is waiting");
                    return request;
                }
                rx.changed().await.expect("link alive");
            }
        })
    };
    let pairing = zeren_client::PhonePairing::begin(
        url.clone(),
        "android-test0001".into(),
        "Test phone".into(),
        "android".into(),
    )
    .await
    .expect("the phone reaches the computer");
    let request = tokio::time::timeout(Duration::from_secs(20), approver)
        .await
        .expect("the computer is asked")
        .unwrap();
    assert_eq!(request.name, "Test phone");
    assert_eq!(
        request.code,
        pairing.code(),
        "both screens show the same code"
    );
    let creds = pairing
        .finish()
        .await
        .expect("the computer allows the phone");
    assert_eq!(creds.computer_device_id, core.device_id);
    assert_eq!(creds.computer_name, "Test computer");
    let phones = link.status().phones;
    assert_eq!(phones.len(), 1);
    assert_eq!(phones[0].device_id, "android-test0001");

    // The code was single use.
    let reused = zeren_client::PhonePairing::begin(
        url,
        "android-test0002".into(),
        "Someone else".into(),
        "android".into(),
    )
    .await;
    assert!(reused.is_err(), "a spent link code must not pair again");

    // The phone's client, against the computer instead of an edge.
    let phone = zeren_client::Client::new(
        zeren_client::ClientConfig {
            edge_url: String::new(),
            data_dir: tmp.path().join("phone"),
            device_id: "android-test0001".into(),
            device_name: "Test phone".into(),
            platform: "android".into(),
            app_version: "test".into(),
            relay_layer: false,
        },
        zeren_client::Credentials::Link(creds.clone()),
        Arc::new(Quiet),
    )
    .expect("the phone's client starts");

    wait_for(
        || {
            phone
                .workspace()
                .devices
                .iter()
                .any(|d| d.id == core.device_id)
        },
        "the computer in the phone's device list",
        60,
    )
    .await;

    // A chat the phone starts runs on the computer.
    let chat_id = phone
        .create_session(zeren_client::NewSession {
            target: zeren_client::SessionTarget::Projectless {
                device_id: core.device_id.clone(),
            },
            config: None,
            branch: None,
            cwd: None,
            title: Some("From the phone".into()),
        })
        .expect("the phone creates a chat");
    wait_for(
        || core.workspace.chat(&chat_id).ok().flatten().is_some(),
        "the phone's chat on the computer",
        30,
    )
    .await;
    let session = phone.open_session(&chat_id).expect("the chat opens");
    session
        .send(zeren_client::SendRequest::text("what's the codeword?"))
        .expect("the message sends");
    wait_for(
        || reply_text(&session).contains("PINEAPPLE"),
        "the computer's reply on the phone",
        60,
    )
    .await;

    // Unlinked: the phone's requests are refused from now on.
    let phone_id = link.status().phones[0].id.clone();
    let status = link.remove_phone(&phone_id).await.expect("removed");
    assert!(status.phones.is_empty());
    assert!(!status.running, "no phone linked: nothing listens");
    // The phone learns it was removed (the app signs out) instead of redialing.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while phone.link_state() != Some(zeren_link::TunnelState::Unlinked) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the phone never saw itself unlinked: {:?}",
            phone.link_state()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    phone.shutdown();
    link.shutdown().await;
    core.shutdown().await;
}
