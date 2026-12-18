# Phone linking (protocol v1)

Links the Zeren Android app to a desktop **directly**, with no account, hosted signaling service, STUN, TURN or
relay. Source: `apps/zgx/src/phone_link.rs` (desktop), `apps/zgx/ui/screens/settings/phone.luau` (**Settings → Link
phone**). This is separate from Zeren's account-based multi-device sync (`crates/sync`) and shares nothing with it.

## What it can and cannot do

The desktop listens on a TCP port; the phone connects to one of the desktop's own addresses. That is the whole
transport. So:

- The desktop must be **running** and **reachable** from the phone. Nothing is ever relayed, queued or forwarded,
  and Zeren never silently falls back to a hosted service.
- Same network, a VPN/mesh the user already runs, or a public IPv6 address with the port allowed in the firewall
  all work. A phone on mobile data behind carrier NAT, or a desktop behind a home router with only a private IPv4
  address, **cannot** connect without a port forward: with no third party there is no way to punch through NAT, and
  the settings page says so, from the addresses it can see:

  | Hint | Meaning |
  | --- | --- |
  | `no_network` | no usable address on this computer |
  | `private_only` | only private addresses: same network/VPN, or a forwarded port / public IPv6 |
  | `cgnat` | a `100.64.0.0/10` carrier-grade-NAT address: outside phones usually can't reach it |
  | `firewall` | a public address exists: allow inbound TCP on the port |
  | `no_contact` | pairing opened or expired and no phone has connected yet |

- Addresses are found by asking the OS which interface it would route through (a UDP `connect` sends nothing). The
  desktop's public IPv4 address cannot be learned without asking a server, so it is not shown; a user who forwards
  a port can add it on the phone by hand (not implemented in the foundation).
- Port: chosen once, kept in `phone-link.json`, reused so a router port forward keeps working.
- The listener runs only while a pairing is open or at least one phone is linked.

## Pairing flow

1. Desktop **Link a phone**: makes a one-time 32-byte secret `p`, valid 5 minutes, and shows a QR code.
2. Phone scans it and connects to one of the addresses in `a`.
3. Noise handshake (below). The phone proves it saw the QR (the secret `p` is mixed in); the desktop proves it
   holds the key `k` from the QR.
4. Both screens show the same six-digit code derived from the handshake. The user confirms on **both** devices.
5. Only then does the desktop store the phone's public key. A phone that was not confirmed is never trusted.

No second QR is needed: the phone always dials the desktop, so there is no reply for the desktop to receive.

### QR payload

`zeren-link://v1/` + base64url (no padding) of this JSON:

```json
{ "v": 1, "n": "Desk", "k": "<desktop static X25519 public key>", "p": "<32-byte one-time secret>",
  "a": ["192.168.1.20:41000", "[2001:db8::5]:41000"], "e": 1767225600 }
```

`v` protocol version, `n` desktop name (≤24 chars), `k`/`p` base64url, `a` candidate `ip:port` list, `e` expiry in
Unix seconds. Reject the code when `v` is not one you speak or `e` has passed.

### Framing

TCP stream of frames: `u16` big-endian length, then that many bytes (max 65535).

First frame from the phone: `version (1) || mode || noise message 1`, where `mode` is `1` (pair) or `2` (reconnect).
Every later frame is one Noise message. After the handshake, each frame is a Noise transport message whose
plaintext is one UTF-8 JSON object.

### Handshake

Library: [Noise Protocol Framework](https://noiseprotocol.org) (`snow` 0.9 on the desktop; on Android any
implementation of `XK` and `XKpsk3` with X25519, ChaCha20-Poly1305 and SHA-256, such as `noise-java`).

- Pair: `Noise_XKpsk3_25519_ChaChaPoly_SHA256`, prologue `zeren-link/1/pair`, `psk3 = p`. The phone is the
  initiator and knows the responder static key `k`; it sends its own static key in message 3.
- Reconnect: `Noise_XK_25519_ChaChaPoly_SHA256`, prologue `zeren-link/1/reconnect`, no psk.
- The phone generates one long-lived X25519 static key per desktop (keep it in the Android Keystore-backed
  storage). Its identity on the desktop is `hex(SHA-256(public key)[0..8])`.

### Verification code

`h` = the Noise handshake hash (identical on both sides after message 3).
`n = u32_be(SHA-256("zeren-link/1/sas" || h)[0..4]) mod 1_000_000`, shown as `NNN NNN`.
A different key, secret or tampered message gives a different `h`, hence different digits.

### Messages (JSON, encrypted)

Pair, in order:

| From | Message |
| --- | --- |
| phone | `{"type":"hello","v":1,"name":"Pixel 9"}` (name ≤ 40 chars, shown to the user) |
| desktop | `{"type":"confirm","ok":true}` after the user pressed **Codes match** (`false` = declined, then close) |
| phone | `{"type":"confirm","ok":true}` once the user confirmed the same code on the phone |
| desktop | `{"type":"trusted","id":"<phone id>","name":"<desktop name>"}` — now store the desktop's key `k` |

Waits: the desktop waits up to 120 s for its user and 120 s for the phone's `confirm`.

Reconnect (linked phones):

| From | Message |
| --- | --- |
| phone | `{"type":"hello","v":1}` |
| desktop | `{"type":"ready","v":1,"name":"Desk"}` |
| either | `{"type":"ping"}` → `{"type":"pong"}`; anything else is answered `{"type":"error","code":"unsupported"}` |

The desktop drops an unknown or revoked key right after the handshake, without a message, and closes idle
connections after 60 s. The foundation carries no application data yet; new message types need a new `v`.

## Desktop data

`phone-link.json` in the engine data folder: the desktop's identity key, the port, and the linked phones
(`id`, `name`, public key, added, last seen). Written atomically; on Unix with mode 0600. A file that cannot be
parsed is left untouched and linking is reported unavailable. Phones can be renamed and revoked in the page;
revoking takes effect for the next message of an open connection.

## Security notes

- Eavesdroppers on the path see only Noise ciphertext. A man in the middle needs the QR secret `p` *and* would get
  different verification digits.
- Anyone who photographs the QR in its 5-minute window can start a pairing, but cannot finish it without the user
  confirming matching digits on both screens.
- At most 4 connections are handled at once; handshake reads time out after 10 s.
- Not implemented (deliberately, in the foundation): rate-limiting repeated failures, entering an address by hand
  on the phone, UPnP/NAT-PMP port mapping (it would open the router without the user's say-so), key rotation.

## Tests

`cargo test --features beta --bin zeren-zgx -- phone_link::` runs a full phone-side implementation against the
desktop over loopback (pairing, decline, wrong secret, reconnect, revoke) — a working reference for the Android
implementation — and `zgx test ui` runs `tests/phone_settings.test.luau`.
