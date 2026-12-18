//! Phone link: a computer and a phone pair once by QR code, then talk over
//! one end-to-end encrypted peer-to-peer connection.
//!
//! Transport is [iroh]: QUIC with NAT hole punching and an encrypted relay
//! fallback. Each side is identified by its own Ed25519 key; a connection
//! only completes against the key the dialer asked for, so the phone always
//! knows it reached the computer from the QR code, and the computer knows
//! which phone is calling.
//!
//! - [`ticket`]: what the QR code carries (the computer's key, address hints,
//!   a one-time pairing secret).
//! - [`pair`]: the pairing exchange (`zeren/pair/1`). The secret proves the
//!   phone saw the QR code; the person at the computer still approves the
//!   phone, comparing a six-digit code both screens show.
//! - [`tunnel`]: the phone's side of a linked session (`zeren/link/1`): a
//!   loopback port whose every TCP connection becomes one QUIC stream to the
//!   computer, so the phone's ordinary HTTP/WebSocket client works unchanged.
//!
//! The computer's side (the engine) accepts both protocols and serves each
//! link stream as HTTP; it lives in the engine because it answers from the
//! engine's own state.

pub mod pair;
pub mod qr;
pub mod ticket;
pub mod tunnel;
mod wire;

pub use iroh;
pub use iroh::{EndpointAddr, EndpointId, SecretKey};

pub use pair::{ComputerInfo, PairMessage, PhoneHello, sas_code};
pub use ticket::Ticket;
pub use tunnel::{Tunnel, TunnelState};
pub use wire::{read_message, write_message};

/// ALPN of a linked phone's session streams.
pub const LINK_ALPN: &[u8] = b"zeren/link/1";
/// ALPN of the one-time pairing exchange.
pub const PAIR_ALPN: &[u8] = b"zeren/pair/1";

/// How long a QR code stays valid.
pub const PAIRING_WINDOW_SECS: u64 = 300;

/// QUIC close code the computer uses for a phone it doesn't (or no longer)
/// accept: the phone stops dialing and signs out.
pub const CLOSE_UNLINKED: u32 = 403;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("this isn't a Zeren link code")]
    BadTicket,
    #[error("couldn't reach the computer: {0}")]
    Unreachable(String),
    #[error("the computer refused: {0}")]
    Refused(String),
    #[error("pairing timed out")]
    TimedOut,
    #[error("connection error: {0}")]
    Connection(String),
    #[error("protocol error: {0}")]
    Protocol(String),
}

/// Fresh random bytes from the OS.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("OS random source");
    out
}

/// `base64url` without padding (tokens, secrets, keys on the wire).
pub fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text.trim().trim_end_matches('='))
        .ok()
}

/// Hex SHA-256 — what the computer stores instead of a phone's token.
pub fn token_hash(token: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Equality that takes the same time wherever the inputs differ.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A secret key from its 32 stored bytes (base64url).
pub fn secret_key_from_b64(text: &str) -> Option<SecretKey> {
    let bytes: [u8; 32] = unb64(text)?.try_into().ok()?;
    Some(SecretKey::from_bytes(&bytes))
}

pub fn secret_key_to_b64(key: &SecretKey) -> String {
    b64(&key.to_bytes())
}

/// Binds an endpoint with the n0 defaults: its public relays for fallback
/// and hole punching, and DNS lookup of other endpoints by key. Only the
/// relay URL is published under the key, never this machine's IP addresses.
pub async fn bind_endpoint(
    key: SecretKey,
    alpns: Vec<Vec<u8>>,
) -> Result<iroh::Endpoint, LinkError> {
    iroh::Endpoint::builder(iroh::endpoint::presets::N0)
        .secret_key(key)
        .alpns(alpns)
        .bind()
        .await
        .map_err(|e| LinkError::Connection(format!("couldn't start networking: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_hash_stably_and_compare_exactly() {
        assert_eq!(token_hash("abc"), token_hash("abc"));
        assert_ne!(token_hash("abc"), token_hash("abd"));
        assert!(constant_time_eq(b"same", b"same"));
        assert!(!constant_time_eq(b"same", b"sane"));
        assert!(!constant_time_eq(b"short", b"longer"));
    }

    #[test]
    fn secret_keys_round_trip() {
        let key = SecretKey::generate();
        let text = secret_key_to_b64(&key);
        assert_eq!(secret_key_from_b64(&text).unwrap().public(), key.public());
        assert!(secret_key_from_b64("nope").is_none());
    }
}
