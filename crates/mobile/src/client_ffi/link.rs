//! Phone link over FFI: link this phone to a computer by scanning the QR
//! code in the computer's Settings → Phone (no account). The result is a
//! [`LinkCredentials`] the app keeps in secure storage and signs in with
//! (`Credentials::Link`).

use std::sync::Arc;

use zeren_client as zc;

use super::{CoreClient, CoreResult, LinkCredentials};

/// Whether `text` (a scanned QR code, a pasted code or link) is a link code.
#[uniffi::export]
pub fn is_link_code(text: String) -> bool {
    zc::link::is_link_code(&text)
}

/// The computer a link code points at, shown before connecting.
#[uniffi::export]
pub fn link_code_computer_name(text: String) -> Option<String> {
    zc::link::link_code_computer_name(&text)
}

/// Connects to the computer in `code` and asks to link. Returns once the
/// computer shows its approval prompt: show [`LinkPairing::code`] so the
/// person can compare it with the computer's screen, then await
/// [`LinkPairing::finish`].
#[uniffi::export]
pub async fn begin_link_pairing(
    code: String,
    device_id: String,
    device_name: String,
    platform: String,
) -> CoreResult<Arc<LinkPairing>> {
    let inner = zc::PhonePairing::begin(code, device_id, device_name, platform).await?;
    Ok(Arc::new(LinkPairing { inner }))
}

/// One pairing attempt.
#[derive(uniffi::Object)]
pub struct LinkPairing {
    inner: Arc<zc::PhonePairing>,
}

#[uniffi::export]
impl LinkPairing {
    /// Six digits (`"123 456"`) that must match the computer's screen.
    pub fn code(&self) -> String {
        self.inner.code().to_owned()
    }

    pub fn computer_name(&self) -> String {
        self.inner.computer_name().to_owned()
    }

    /// Waits for the person at the computer to allow this phone (up to the
    /// five-minute window). Fails when they deny it or [`Self::cancel`].
    pub async fn finish(&self) -> CoreResult<LinkCredentials> {
        Ok(self.inner.finish().await?.into())
    }

    pub async fn cancel(&self) {
        self.inner.cancel().await;
    }
}

/// Whether the linked computer is reachable.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LinkState {
    /// Nothing asked for it yet.
    Idle,
    Connecting,
    Connected,
    /// The last attempt failed (computer off, Zeren closed, phone access off).
    Unreachable {
        reason: String,
    },
    /// The computer removed this phone (`AuthExpired` follows).
    Unlinked,
}

#[uniffi::export]
impl CoreClient {
    /// Signed in through a phone link rather than an account.
    pub fn is_linked(&self) -> bool {
        self.client.link_state().is_some()
    }

    /// The linked computer's reachability (`None` for an account).
    pub fn link_state(&self) -> Option<LinkState> {
        self.client.link_state().map(|state| match state {
            zc::LinkState::Idle => LinkState::Idle,
            zc::LinkState::Connecting => LinkState::Connecting,
            zc::LinkState::Connected => LinkState::Connected,
            zc::LinkState::Unreachable(reason) => LinkState::Unreachable { reason },
            zc::LinkState::Unlinked => LinkState::Unlinked,
        })
    }
}
