# Phone linking (pairing v1, connection v2)

Links the Zeren Link Android app ([docs/android-link.md](android-link.md)) to a desktop **directly**, with no account,
hosted signaling service, STUN, TURN or relay. Source: `apps/zgx/src/phone_link.rs` (connection and pairing),
`phone_net.rs` (router port forwarding), `phone_bridge.rs` (what a linked phone may ask),
`apps/zgx/ui/screens/settings/phone.luau` (**Settings → Link phone**). This is separate from Zeren's account-based
multi-device sync (`crates/sync`) and shares nothing with it.

## What it can and cannot do

The desktop listens on a TCP port; the phone connects to one of the desktop's addresses. That is the whole
transport. It works across networks only where the desktop can be reached, so:

- The desktop must be **running** and **reachable** from the phone. Nothing is ever relayed, queued or forwarded,
  and Zeren never silently falls back to a hosted service.
- Same network, a VPN/mesh the user already runs, a public IPv6 address with the port allowed in the firewall, or a
  router that forwards the port (below) all work. The phone is always the one that dials out, so the phone's own NAT
  (a mobile carrier's, say) does not matter: only the desktop has to be reachable.
- A desktop behind a router that refuses to forward, or behind a second NAT (carrier-grade NAT), **cannot** be reached
  directly. With no third party there is no way to punch through, so Zeren does not claim to: the settings page says
  why, from what it can see. **Nothing is relayed and no STUN or signaling service is used.** If you want those, they
  are a deliberate, separate decision (below).
- The hints the page can show:

  | Hint | Meaning |
  | --- | --- |
  | `no_network` | no usable address on this computer |
  | `private_only` | only private addresses: same network/VPN, or a forwarded port / public IPv6 |
  | `cgnat` | a `100.64.0.0/10` carrier-grade-NAT address: outside phones usually can't reach it |
  | `firewall` | a public address exists: allow inbound TCP on the port |
  | `no_contact` | pairing opened or expired and no phone has connected yet |
  | `mapped` | the router forwards the port: a phone on another network can try the address marked "Forwarded" |
  | `upnp_no_router` | no router answered the automatic request (no UPnP, or it is switched off) |
  | `upnp_refused` | the router answered and refused |
  | `upnp_double_nat` | the router's own address is private or shared: another router sits in front of it |
  | `upnp_no_address` | this computer has no local address to forward to |

- Addresses are found by asking the OS which interface it would route through (a UDP `connect` sends nothing).
- **Automatic port forwarding (UPnP).** While the listener runs, and unless the person turns off *Open a port on my
  router automatically*, Zeren asks the router on the local network (UPnP IGD, SSDP multicast + SOAP to the router
  itself, via the `igd-next` crate) to forward the TCP port here, with a one-hour lease it renews every 30 minutes and
  removes when the listener stops. The router also reports its public address, so the QR gains a forwarded address
  with no third party. A router address that is private or `100.64.0.0/10` means a second NAT: the forward is removed
  and the page says so. This opens a port on the person's router, which is why it is a visible switch. NAT-PMP/PCP and
  IPv6 pinholes are not implemented.
- A phone can always be given an address by hand (Computers → Add an address), for a forward set up manually or a VPN.
- **What would make cross-network links reliable everywhere** is a rendezvous/STUN service and a relay (for carrier
  NAT on both ends). That means a hosted dependency and its trust and cost questions, so it is **not** included; it
  would be added only if the maintainers decide to, as an opt-in the person sees.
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

Pair, in order (pairing stays v1; a v2 phone pairs exactly like a v1 phone):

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
| either | `{"type":"ping"}` → `{"type":"pong"}` |

`hello.v` is the newest version the phone speaks; `ready.v` is `min(hello.v, 2)` (this computer's newest) and
`ready.features` lists what a v2 phone may ask (`["sessions","history","send"]`; empty for v1). Anything not listed is
answered `{"type":"error","id":…,"code":"unsupported"}`.

**Removing a phone, from either side.** The phone sends `{"type":"unlink"}`: the desktop removes it and answers
`{"type":"unlinked"}`. The desktop removing a phone (the Revoke button) takes effect on the next message of an open
connection, and a connected or reconnecting phone is told with `{"type":"error","code":"unlinked"}` (a phone it
does not know gets the same answer right after the handshake), so the phone can show "removed on your computer"
instead of retrying forever. The desktop closes idle connections after 60 s.

### Connection v2: requests (phone → computer)

Every request has an integer `id`; the answer repeats it. The computer answers one request at a time, in order, and
checks every field: ids are `[A-Za-z0-9_-]{1,80}`, texts are bounded, and anything else is `bad_request`. Replies
are at most ~56 KB (a frame holds 65519): a list or history that would be bigger loses its oldest entries and says so.

| Request | Answer |
| --- | --- |
| `{"type":"sessions","id":1}` | `{"type":"sessions","id":1,"projects":[{"id","name"}],"sessions":[{"id","title","project"?,"agent"?,"status":"running"\|"waiting"\|"idle","updated":<unix s>}],"cut"?:true}` (newest 150, archived left out) |
| `{"type":"history","id":2,"chat":"…","limit"?:1..60,"before"?:n}` | `{"type":"history","id":2,"chat","messages":[{"id","role":"user"\|"assistant","text","cut","at"}],"from":n,"total":n,"running","more"}`: user and assistant text only (tool calls and reasoning are not sent); `from` is the index of the first message returned, so older ones are asked with `before: from`; `cut` marks a text shortened to 8000 characters; `more` says the computer itself has only loaded the tail |
| `{"type":"send","id":3,"chat":"…","cid":"…","text":"…"}` | `{"type":"sent","id":3,"cid","queued":bool}` or, for a repeat of the same `cid`, `{"type":"sent",…,"duplicate":true}` |

`send` goes to the engine's `QueueMessage` (the same path other devices' messages take), held for the end of the
current turn when the session is running (`queued: true`). The computer remembers the last 512 delivered `cid`s, so a
phone that never saw the answer can resend the same `cid` without sending the message twice. Errors:
`{"type":"error","id","code"}` with `bad_request`, `engine` (this computer's engine did not answer), `unavailable`,
`unsupported`.

**Not offered: approvals.** There is no request for answering a pending approval. Whether a phone should be able to
approve tool use is a security decision this protocol does not make for you; the Android app says so on screen and
approvals stay on the computer.

Nothing in these replies is logged or cached on the computer.

## Desktop data

`phone-link.json` in the engine data folder: the desktop's identity key, the port, whether router forwarding is on,
and the linked phones (`id`, `name`, public key, added, last seen). Written atomically. **The private key is sealed**:
on Windows with DPAPI (`CryptProtectData`, readable only by that Windows user on that computer; an older plain key is
sealed the next time it is used), elsewhere stored plain in a file only the user can read (mode 0600). There is no
OS-keychain integration on macOS/Linux yet. A file that cannot be parsed is left untouched and linking is reported
unavailable. Phones can be renamed and revoked in the page.

## Security notes

- Eavesdroppers on the path see only Noise ciphertext. A man in the middle needs the QR secret `p` *and* would get
  different verification digits.
- Anyone who photographs the QR in its 5-minute window can start a pairing, but cannot finish it without the user
  confirming matching digits on both screens.
- At most 4 connections are handled at once; handshake reads time out after 10 s.
- Not implemented: rate-limiting repeated failures, NAT-PMP/PCP, key rotation, any relay or rendezvous service.

## Tests

`cargo test --features beta --bin zeren-zgx -- phone_link:: phone_bridge:: phone_net::` runs a phone-side implementation
against the desktop over loopback (pairing, decline, wrong secret, reconnect, v1/v2 negotiation, unlink and revoke
from both sides, forwarded-address QR redraw) and the bridge and router-mapping logic with fakes, and `zgx test ui`
runs `tests/phone_settings.test.luau`. The Android app has its own copy of the protocol checked against the same
Noise reference vectors (`apps/android-link/app/src/test/resources/noise-vectors.json`) and against a Kotlin
implementation of the desktop side (`FakeDesktop`).
