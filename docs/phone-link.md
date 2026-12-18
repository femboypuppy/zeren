# Linking a phone to a computer

The Zeren Android app can follow and drive the sessions of one computer without a Zeren account. Settings → Link phone shows a one-time QR code; the phone scans it, both screens show the same six digits, and the person at the computer allows the phone. From then on the phone reaches that computer's engine directly and shows its sessions as a synced device would (sessions, history, sending messages, with the same Activity | Project views as the desktop).

The design is a commit from a contributor's fork, ported onto this fork's UI. The code is `crates/link` (shared), `crates/engine/src/phone_link` (the computer's side), `crates/mobile/src/client_ffi/link.rs` and `apps/android/.../LinkComputerScreen.kt` (the phone's side), and `apps/zgx/src/phone_link.rs` plus `apps/zgx/ui/screens/settings/phone.luau` (the settings page).

## What is and is not in the path

- Transport is [iroh](https://www.iroh.computer): QUIC with NAT hole punching. Each side is identified by its own Ed25519 key and a connection only completes against the key the phone asked for, so a QR code can't be redirected elsewhere.
- **This uses hosted infrastructure.** The default iroh setup (`presets::N0`) uses n0's public **relay** servers when a direct path can't be punched, and n0's **DNS** to look the computer's key up. Relayed traffic is end-to-end encrypted and the relay can't read it. Only the relay's address is published under the computer's key, never the computer's IP addresses. If those services are unreachable, phones on the same network can still connect directly using the addresses in the QR code.
- No Zeren account or server is involved, and this is separate from account sync.
- **Zeren must be running on the computer** for a phone to reach it. Nothing listens until a phone is linked or a code is showing, and the "Allow linked phones to connect" switch stops all of it.

## Pairing (`zeren/pair/1`)

1. The computer opens a five-minute window and shows `zeren://link?t=<ticket>`: its key, a one-time 32-byte secret, its name, its relay and a few addresses (`crates/link/src/ticket.rs`).
2. The phone dials the computer and sends the secret, its name and device id. The secret only proves the phone saw the QR code.
3. Both screens show the same six-digit code (derived from both keys and the secret). The person compares them and presses **Codes match, link phone** at the computer, or **They differ**.
4. On accept the phone receives a random token. The computer stores only its SHA-256, plus the phone's key. The phone keeps the token and its key in its app storage.

Codes expire, work once, and are refused if malformed or from a newer incompatible version. A refused or expired attempt links nothing.

## After linking (`zeren/link/1`)

The phone opens a loopback port and carries each local TCP connection as one QUIC stream to the computer, so its ordinary workspace client works unchanged. The computer answers from its own registry, chat rooms and device RPC.

- Every request needs the phone's token, bound to the phone's key. Other apps on the phone can reach the loopback port and get nothing without it.
- Settings RPCs, including everything under Link phone, are local only: a phone can't link another phone or change settings.
- Removing a phone on the computer closes its connections with code `403`; the phone treats that as signed out. Signing out on the phone forgets the computer there.

## Pairing a phone

1. Install the Android app (the APK on the GitHub release, or built from `apps/android`).
2. On the computer open **Settings → Link phone → Link a phone**.
3. In the app choose **Link to a computer** and scan the code (Google's code scanner, which needs no camera permission for Zeren), open a `zeren://link` link from the camera app, or paste the code.
4. Compare the six digits and allow the phone on the computer.

## Limits

- Direct connections aren't guaranteed on every network; the relay is the fallback, and a very restrictive network can block it too. The settings page says whether a relay is reachable.
- The phone has no background connection of its own beyond what the Android app already does for synced devices.
- On the computer the link key and phone records are in `phone-link.json` in the device folder with the user's permissions, not in the OS keychain.
