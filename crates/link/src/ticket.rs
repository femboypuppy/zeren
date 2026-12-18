//! The pairing ticket: what the computer's QR code carries.
//!
//! Binary layout (version 1), sent as `zeren://link?t=<base64url>`:
//!
//! ```text
//! u8   version = 1
//! [32] computer endpoint id (Ed25519 public key)
//! [32] one-time pairing secret
//! u8   name length, name (UTF-8)
//! u8   relay URL length, relay URL (0 = none)
//! u8   address count, then per address: u8 family (4|6), ip (4|16), u16 port (BE)
//! ```
//!
//! The endpoint id is what makes the QR code trustworthy: the phone's
//! connection only completes against that key, so a code shown by the
//! computer can't be redirected elsewhere. Addresses and the relay are only
//! hints — the phone also finds the computer by its key.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use iroh::{EndpointAddr, EndpointId, RelayUrl, TransportAddr};

use crate::LinkError;

const VERSION: u8 = 1;
/// The deep link the QR code opens on a phone with Zeren installed.
pub const URL_PREFIX: &str = "zeren://link?t=";
const MAX_NAME: usize = 64;
const MAX_ADDRS: usize = 6;

#[derive(Clone, PartialEq, Eq)]
pub struct Ticket {
    pub endpoint: EndpointId,
    pub secret: [u8; 32],
    /// The computer's name, shown on the phone before it connects.
    pub name: String,
    pub relay: Option<RelayUrl>,
    pub addrs: Vec<SocketAddr>,
}

impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the secret.
        f.debug_struct("Ticket")
            .field("endpoint", &self.endpoint.fmt_short().to_string())
            .field("name", &self.name)
            .field("relay", &self.relay)
            .field("addrs", &self.addrs.len())
            .finish()
    }
}

impl Ticket {
    /// A ticket for `addr` (typically `endpoint.addr()` once online).
    pub fn new(addr: &EndpointAddr, secret: [u8; 32], name: &str) -> Self {
        let relay = addr.relay_urls().next().cloned();
        // Prefer IPv4 and private-network addresses: they fit the QR code
        // and are what a phone on the same Wi-Fi can use directly.
        let mut addrs: Vec<SocketAddr> = addr.ip_addrs().copied().collect();
        addrs.sort_by_key(|a| (!a.is_ipv4(), !is_private(a.ip())));
        addrs.truncate(MAX_ADDRS);
        Self {
            endpoint: addr.id,
            secret,
            name: truncate_utf8(name, MAX_NAME).to_string(),
            relay,
            addrs,
        }
    }

    /// Where to dial: the key plus every hint the ticket carries.
    pub fn endpoint_addr(&self) -> EndpointAddr {
        let mut transports: Vec<TransportAddr> =
            self.addrs.iter().copied().map(TransportAddr::Ip).collect();
        if let Some(relay) = &self.relay {
            transports.push(TransportAddr::Relay(relay.clone()));
        }
        EndpointAddr::from_parts(self.endpoint, transports)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(128);
        out.push(VERSION);
        out.extend_from_slice(self.endpoint.as_bytes());
        out.extend_from_slice(&self.secret);
        let name = truncate_utf8(&self.name, MAX_NAME);
        out.push(name.len() as u8);
        out.extend_from_slice(name.as_bytes());
        let relay = self
            .relay
            .as_ref()
            .map(|r| r.to_string())
            .unwrap_or_default();
        let relay = if relay.len() > 255 {
            ""
        } else {
            relay.as_str()
        };
        out.push(relay.len() as u8);
        out.extend_from_slice(relay.as_bytes());
        let addrs = &self.addrs[..self.addrs.len().min(MAX_ADDRS)];
        out.push(addrs.len() as u8);
        for addr in addrs {
            match addr.ip() {
                IpAddr::V4(ip) => {
                    out.push(4);
                    out.extend_from_slice(&ip.octets());
                }
                IpAddr::V6(ip) => {
                    out.push(6);
                    out.extend_from_slice(&ip.octets());
                }
            }
            out.extend_from_slice(&addr.port().to_be_bytes());
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LinkError> {
        let mut r = Reader(bytes);
        if r.u8()? != VERSION {
            return Err(LinkError::BadTicket);
        }
        let id: [u8; 32] = r.take(32)?.try_into().map_err(|_| LinkError::BadTicket)?;
        let endpoint = EndpointId::from_bytes(&id).map_err(|_| LinkError::BadTicket)?;
        let secret: [u8; 32] = r.take(32)?.try_into().map_err(|_| LinkError::BadTicket)?;
        let name_len = r.u8()? as usize;
        let name =
            String::from_utf8(r.take(name_len)?.to_vec()).map_err(|_| LinkError::BadTicket)?;
        let relay_len = r.u8()? as usize;
        let relay = if relay_len == 0 {
            None
        } else {
            let text = std::str::from_utf8(r.take(relay_len)?).map_err(|_| LinkError::BadTicket)?;
            Some(text.parse::<RelayUrl>().map_err(|_| LinkError::BadTicket)?)
        };
        let count = r.u8()? as usize;
        if count > MAX_ADDRS {
            return Err(LinkError::BadTicket);
        }
        let mut addrs = Vec::with_capacity(count);
        for _ in 0..count {
            let ip = match r.u8()? {
                4 => {
                    let o: [u8; 4] = r.take(4)?.try_into().map_err(|_| LinkError::BadTicket)?;
                    IpAddr::V4(Ipv4Addr::from(o))
                }
                6 => {
                    let o: [u8; 16] = r.take(16)?.try_into().map_err(|_| LinkError::BadTicket)?;
                    IpAddr::V6(Ipv6Addr::from(o))
                }
                _ => return Err(LinkError::BadTicket),
            };
            let port = u16::from_be_bytes(r.take(2)?.try_into().map_err(|_| LinkError::BadTicket)?);
            addrs.push(SocketAddr::new(ip, port));
        }
        Ok(Self {
            endpoint,
            secret,
            name,
            relay,
            addrs,
        })
    }

    /// The QR code's text.
    pub fn to_url(&self) -> String {
        format!("{URL_PREFIX}{}", crate::b64(&self.to_bytes()))
    }

    /// Accepts the full `zeren://link?t=…` URL or just its code (pasted).
    pub fn parse(text: &str) -> Result<Self, LinkError> {
        let text = text.trim();
        let code = match text.find("t=") {
            Some(at) if text.starts_with("zeren:") => &text[at + 2..],
            _ => text,
        };
        let code = code.split(['&', '#', ' ', '\n']).next().unwrap_or_default();
        let bytes = crate::unb64(code).ok_or(LinkError::BadTicket)?;
        Self::from_bytes(&bytes)
    }
}

fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

fn truncate_utf8(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Result<u8, LinkError> {
        Ok(self.take(1)?[0])
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], LinkError> {
        if self.0.len() < n {
            return Err(LinkError::BadTicket);
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Ticket {
        let key = iroh::SecretKey::generate();
        let addr = EndpointAddr::from_parts(
            key.public(),
            [
                TransportAddr::Ip("192.168.1.20:52000".parse().unwrap()),
                TransportAddr::Ip("[2001:db8::1]:52000".parse().unwrap()),
                TransportAddr::Relay(
                    "https://euc1-1.relay.n0.iroh-canary.iroh.link./"
                        .parse()
                        .unwrap(),
                ),
            ],
        );
        Ticket::new(&addr, [7; 32], "Desk PC")
    }

    #[test]
    fn round_trips_through_the_qr_text() {
        let ticket = sample();
        let url = ticket.to_url();
        assert!(url.starts_with(URL_PREFIX));
        assert_eq!(Ticket::parse(&url).unwrap(), ticket);
        // The bare code (pasted) works too.
        let code = &url[URL_PREFIX.len()..];
        assert_eq!(Ticket::parse(code).unwrap(), ticket);
        assert_eq!(ticket.addrs[0], "192.168.1.20:52000".parse().unwrap());
        assert!(url.len() < 300, "QR payload stays small: {}", url.len());
    }

    #[test]
    fn rejects_garbage() {
        assert!(Ticket::parse("hello").is_err());
        assert!(Ticket::parse("zeren://link?t=AAAA").is_err());
        let mut bytes = sample().to_bytes();
        bytes[0] = 9;
        assert!(Ticket::from_bytes(&bytes).is_err());
        bytes.truncate(40);
        assert!(Ticket::from_bytes(&bytes).is_err());
    }

    #[test]
    fn debug_never_prints_the_secret() {
        let text = format!("{:?}", sample());
        assert!(!text.contains("7, 7"));
    }
}
