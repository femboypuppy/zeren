//! Phone link: this phone pairs with one computer by scanning the QR code in
//! the computer's Settings → Phone, then talks to that computer's engine
//! directly — peer to peer, end-to-end encrypted, no account (`zeren-link`).
//!
//! After pairing, the client runs exactly as it does against the edge: a
//! small tunnel on this phone's loopback carries the edge protocol to the
//! computer, which answers it from its own state. So everything the client
//! does (chats, sending, questions, terminals) works the same.

use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use zeren_link::pair::Pairing;
use zeren_link::{LinkError, PhoneHello, SecretKey, Ticket, Tunnel};

use crate::error::{ClientError, Result};

/// A linked computer, as the phone keeps it (in its secure storage).
#[derive(Clone, PartialEq, Eq)]
pub struct LinkCredentials {
    /// Where the computer is: its key plus address hints (a spent link code).
    pub address: String,
    pub computer_device_id: String,
    pub computer_name: String,
    /// This phone's link key (base64). Secret.
    pub phone_key: String,
    /// Shown to the computer on every request. Secret.
    pub token: String,
    /// The computer's workspace org and user (who this phone acts as).
    pub org_id: String,
    pub user_id: String,
}

impl std::fmt::Debug for LinkCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkCredentials")
            .field("computer_device_id", &self.computer_device_id)
            .field("computer_name", &self.computer_name)
            .field("org_id", &self.org_id)
            .finish_non_exhaustive()
    }
}

impl LinkCredentials {
    pub(crate) fn open_tunnel(&self) -> Result<Tunnel> {
        let ticket = Ticket::parse(&self.address)
            .map_err(|_| ClientError::InvalidArgument("bad computer address".into()))?;
        let key = zeren_link::secret_key_from_b64(&self.phone_key)
            .ok_or_else(|| ClientError::InvalidArgument("bad phone key".into()))?;
        Tunnel::spawn(
            crate::runtime::shared().handle(),
            key,
            ticket.endpoint_addr(),
        )
        .map_err(|e| ClientError::Internal(format!("couldn't open the link tunnel: {e}")))
    }
}

fn link_error(err: LinkError) -> ClientError {
    match err {
        LinkError::BadTicket => {
            ClientError::InvalidArgument("That isn't a Zeren link code.".into())
        }
        LinkError::Refused(reason) => ClientError::Auth(reason),
        LinkError::Unreachable(reason) => ClientError::HostUnavailable(reason),
        LinkError::TimedOut => {
            ClientError::HostUnavailable("The computer didn't answer in time.".into())
        }
        LinkError::Connection(reason) | LinkError::Protocol(reason) => ClientError::Network(reason),
    }
}

/// Whether `text` is a link code (the QR code's text or the bare code).
pub fn is_link_code(text: &str) -> bool {
    Ticket::parse(text).is_ok()
}

/// The computer a link code points at (shown before connecting).
pub fn link_code_computer_name(text: &str) -> Option<String> {
    Ticket::parse(text).ok().map(|ticket| ticket.name)
}

/// One pairing attempt on the phone.
pub struct PhonePairing {
    pairing: std::sync::Mutex<Option<Pairing>>,
    cancel: CancellationToken,
    code: String,
    computer_name: String,
    address: String,
    phone_key: String,
}

impl PhonePairing {
    /// Connects to the computer in `code_text` (a scanned QR code) and asks
    /// to link. Returns once the computer shows its approval prompt; compare
    /// [`Self::code`] with the computer's screen, then [`Self::finish`].
    pub async fn begin(
        code_text: String,
        device_id: String,
        device_name: String,
        platform: String,
    ) -> Result<Arc<Self>> {
        let ticket = Ticket::parse(&code_text).map_err(link_error)?;
        crate::runtime::run(async move {
            let key = SecretKey::generate();
            let phone_key = zeren_link::secret_key_to_b64(&key);
            let pairing = Pairing::start(
                &ticket,
                key,
                PhoneHello {
                    device_id,
                    name: device_name,
                    platform,
                },
            )
            .await
            .map_err(link_error)?;
            // Kept for reaching the computer later; the secret is spent.
            let mut spent = ticket.clone();
            spent.secret = [0; 32];
            Ok(Arc::new(Self {
                code: pairing.code().to_string(),
                computer_name: pairing.computer_name().to_string(),
                pairing: std::sync::Mutex::new(Some(pairing)),
                cancel: CancellationToken::new(),
                address: zeren_link::b64(&spent.to_bytes()),
                phone_key,
            }))
        })
        .await
    }

    /// Six digits that must match the computer's screen.
    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn computer_name(&self) -> &str {
        &self.computer_name
    }

    /// Waits for the person at the computer to allow this phone.
    pub async fn finish(self: &Arc<Self>) -> Result<LinkCredentials> {
        let this = self.clone();
        crate::runtime::run(async move {
            let pairing = crate::lock(&this.pairing)
                .take()
                .ok_or(ClientError::Closed)?;
            let paired = pairing
                .finish_unless(this.cancel.cancelled())
                .await
                .map_err(link_error)?;
            Ok(LinkCredentials {
                address: this.address.clone(),
                computer_device_id: paired.computer.device_id,
                computer_name: paired.computer.name,
                phone_key: this.phone_key.clone(),
                token: paired.token,
                org_id: paired.computer.org_id,
                user_id: paired.computer.user_id,
            })
        })
        .await
    }

    /// Gives up (a pending [`Self::finish`] fails).
    pub async fn cancel(self: &Arc<Self>) {
        self.cancel.cancel();
        // Not waiting yet: close it here.
        let idle = crate::lock(&self.pairing).take();
        if let Some(pairing) = idle {
            let _ = crate::runtime::run(async move {
                pairing.cancel().await;
                Ok(())
            })
            .await;
        }
    }
}
