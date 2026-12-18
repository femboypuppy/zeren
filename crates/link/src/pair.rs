//! Pairing (`zeren/pair/1`): one bidirectional stream, length-prefixed JSON.
//!
//! ```text
//! phone → computer   hello    { secret, name, deviceId, platform }
//! computer → phone   waiting  { code }          secret accepted; asking the person
//! computer → phone   accepted { token, computer } | refused { reason }
//! ```
//!
//! The secret only proves the phone saw this QR code (anyone who saw the
//! screen could have too), so the person at the computer still approves the
//! phone. Both screens show the same six-digit code, derived from the two
//! keys and the secret, so they can tell their phone from someone else's.

use std::time::Duration;

use iroh::{Endpoint, EndpointId, SecretKey, endpoint::Connection};
use serde::{Deserialize, Serialize};

use crate::wire::{read_message, write_message};
use crate::{LinkError, PAIR_ALPN, Ticket};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneHello {
    /// The phone's device id in the workspace (`android-…`).
    pub device_id: String,
    /// The phone's name, as the computer will list it.
    pub name: String,
    pub platform: String,
}

/// Who the phone linked to; also what it needs to present itself as a
/// client of that computer's workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ComputerInfo {
    pub device_id: String,
    pub name: String,
    pub org_id: String,
    pub user_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum PairMessage {
    #[serde(rename_all = "camelCase")]
    Hello {
        v: u32,
        secret: String,
        #[serde(flatten)]
        phone: PhoneHello,
    },
    Waiting {
        code: String,
    },
    Accepted {
        token: String,
        computer: ComputerInfo,
    },
    Refused {
        reason: String,
    },
}

/// The six-digit code both screens show for one pairing attempt.
pub fn sas_code(computer: &EndpointId, phone: &EndpointId, secret: &[u8; 32]) -> String {
    use sha2::Digest;
    let mut hash = sha2::Sha256::new();
    hash.update(b"zeren-link-sas-v1");
    hash.update(computer.as_bytes());
    hash.update(phone.as_bytes());
    hash.update(secret);
    let digest = hash.finalize();
    let n = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// The result of an approved pairing.
#[derive(Debug, Clone)]
pub struct Paired {
    pub token: String,
    pub computer: ComputerInfo,
}

/// A pairing in progress on the phone: connected, secret accepted, waiting
/// for the person at the computer.
pub struct Pairing {
    endpoint: Endpoint,
    conn: Connection,
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
    code: String,
    computer_name: String,
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

impl Pairing {
    /// Connects to the ticket's computer and presents the secret. Returns
    /// once the computer has accepted the secret and is asking its user.
    pub async fn start(
        ticket: &Ticket,
        phone_key: SecretKey,
        phone: PhoneHello,
    ) -> Result<Self, LinkError> {
        let phone_id = phone_key.public();
        let endpoint = crate::bind_endpoint(phone_key, Vec::new()).await?;
        let result = async {
            let conn = tokio::time::timeout(
                CONNECT_TIMEOUT,
                endpoint.connect(ticket.endpoint_addr(), PAIR_ALPN),
            )
            .await
            .map_err(|_| {
                LinkError::Unreachable(
                    "no answer. Is Zeren open on the computer, still showing the code?".into(),
                )
            })?
            .map_err(|e| LinkError::Unreachable(e.to_string()))?;
            let (mut send, mut recv) = conn
                .open_bi()
                .await
                .map_err(|e| LinkError::Connection(e.to_string()))?;
            write_message(
                &mut send,
                &PairMessage::Hello {
                    v: 1,
                    secret: crate::b64(&ticket.secret),
                    phone,
                },
            )
            .await?;
            let reply: PairMessage = tokio::time::timeout(CONNECT_TIMEOUT, read_message(&mut recv))
                .await
                .map_err(|_| LinkError::TimedOut)??;
            match reply {
                PairMessage::Waiting { code } => {
                    // The code is ours to compute: it must come out the same
                    // on both screens from what each side knows.
                    let expected = sas_code(&ticket.endpoint, &phone_id, &ticket.secret);
                    if code != expected {
                        return Err(LinkError::Protocol("pairing codes disagree".into()));
                    }
                    Ok((conn, send, recv, expected))
                }
                PairMessage::Refused { reason } => Err(LinkError::Refused(reason)),
                _ => Err(LinkError::Protocol("unexpected reply".into())),
            }
        }
        .await;
        match result {
            Ok((conn, send, recv, code)) => Ok(Self {
                endpoint,
                conn,
                send,
                recv,
                code,
                computer_name: ticket.name.clone(),
            }),
            Err(err) => {
                endpoint.close().await;
                Err(err)
            }
        }
    }

    /// The code to compare with the computer's screen.
    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn computer_name(&self) -> &str {
        &self.computer_name
    }

    /// Waits for the person at the computer to allow or deny this phone.
    pub async fn finish(self) -> Result<Paired, LinkError> {
        self.finish_unless(std::future::pending()).await
    }

    /// [`Self::finish`], given up (as [`LinkError::Refused`]) when
    /// `cancelled` completes first.
    pub async fn finish_unless(
        mut self,
        cancelled: impl std::future::Future<Output = ()>,
    ) -> Result<Paired, LinkError> {
        let window = Duration::from_secs(crate::PAIRING_WINDOW_SECS + 30);
        let reply = tokio::select! {
            reply = tokio::time::timeout(window, read_message::<_, PairMessage>(&mut self.recv)) => Some(reply),
            () = cancelled => None,
        };
        let outcome = match reply {
            None => Err(LinkError::Refused("Cancelled.".into())),
            Some(Err(_)) => Err(LinkError::TimedOut),
            Some(Ok(Err(err))) => Err(err),
            Some(Ok(Ok(PairMessage::Accepted { token, computer }))) => {
                Ok(Paired { token, computer })
            }
            Some(Ok(Ok(PairMessage::Refused { reason }))) => Err(LinkError::Refused(reason)),
            Some(Ok(Ok(_))) => Err(LinkError::Protocol("unexpected reply".into())),
        };
        let _ = self.send.finish();
        let code: u32 = if outcome.is_ok() { 0 } else { 1 };
        self.conn.close(code.into(), b"done");
        self.endpoint.close().await;
        outcome
    }

    /// Gives up (the phone's Cancel).
    pub async fn cancel(self) {
        self.conn.close(1u32.into(), b"cancelled");
        self.endpoint.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_bind_both_keys_and_the_secret() {
        let a = SecretKey::generate().public();
        let b = SecretKey::generate().public();
        let c = SecretKey::generate().public();
        let code = sas_code(&a, &b, &[1; 32]);
        assert_eq!(code.len(), 7);
        assert_eq!(code, sas_code(&a, &b, &[1; 32]));
        assert_ne!(code, sas_code(&a, &c, &[1; 32]));
        assert_ne!(code, sas_code(&a, &b, &[2; 32]));
    }

    #[test]
    fn messages_have_a_stable_shape() {
        let hello = PairMessage::Hello {
            v: 1,
            secret: "s".into(),
            phone: PhoneHello {
                device_id: "android-1".into(),
                name: "Pixel".into(),
                platform: "android".into(),
            },
        };
        let json = serde_json::to_value(&hello).unwrap();
        assert_eq!(json["t"], "hello");
        assert_eq!(json["deviceId"], "android-1");
        let back: PairMessage = serde_json::from_value(json).unwrap();
        assert!(matches!(back, PairMessage::Hello { v: 1, .. }));
    }
}
