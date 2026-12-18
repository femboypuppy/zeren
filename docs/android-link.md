# Zeren Link (Android)

A companion app for following and steering the coding agents that run in Zeren on your computer. It lives in
`apps/android-link` (package `sh.zeren.link`), apart from the account-based Android app in `apps/android`, and it needs
no account and no Zeren server: the phone talks **directly** to your computer over an encrypted connection
([protocol](phone-link.md)).

## What it does

- Link a computer by scanning a QR code (or pasting the pairing link), comparing a six-digit code on both screens.
- **Sessions**, with the same **Activity | Project** switch as the desktop (Activity by default, remembered):
  Activity lists sessions newest first under Today / Yesterday / This week / Earlier; Project groups them by project.
- Open a session, read its history (Markdown, code blocks with a copy button, long-press/selection copy, earlier
  messages on request), see the agent and whether it is working or waiting, and send it a message. Replies appear as
  they arrive (the open conversation is polled every two seconds while connected).
- **Computers**: rename, add an address by hand, unlink (the computer is told when it can be reached).
- **Settings**: theme, keep/clear the saved copy, permissions, background limits.

## What it does not do

- **Approvals** cannot be answered from the phone. The protocol has no request for them, and the app says so. Approve
  on the computer.
- **No background connection and no notifications.** The connection exists only while the app is on screen. Android
  does not allow a reliable always-on connection without a push service in the middle, and this app uses none, so
  nothing arrives while it is closed. Messages written offline are kept and sent when the app next connects.
- Tool calls and reasoning are not shown (only what the person and the agent said in text).

## Install

Requires Android 8.0 (API 26) or newer. API 26 is the oldest level that has `java.util.Base64`, the Keystore
features used for storage encryption and everything the Compose UI needs, and it covers the vast majority of phones.

**From a release:** download `zeren-link-<version>-android.apk` from the repository's GitHub release and open it
(allow "install unknown apps" for your browser or file manager when Android asks).

- A file ending **`-android-debug.apk`** means no release key was configured when that release was built. It is signed
  with a throw-away debug key: it installs and works, **for testing only**. Updating from it to a properly signed
  build needs an uninstall first (Android refuses a different signature). Nothing here calls an unsigned APK
  installable: an unsigned release build is never produced or published.
- Check the download against the `.sha256` file next to it.

**From a build:** the *Android Link* workflow uploads `zeren-link-debug-apk` (installable, debug-signed) on every push.

**Build it yourself** (JDK 21 and the Android SDK with platform 37 and build-tools 37.0.0):

```sh
cd apps/android-link
./gradlew :app:assembleDebug        # app/build/outputs/apk/debug/app-debug.apk
./gradlew :app:testDebugUnitTest    # unit tests (JVM, no device)
./gradlew :app:lintDebug
```

## Pair a phone with a computer

1. On the computer: Zeren → **Settings → Link phone → Link a phone**. A QR code appears (valid five minutes, usable
   once).
2. On the phone: **Link a computer → Scan the code**. Android asks for the camera only now; if you decline, paste the
   pairing link instead (the text form of the same code, `zeren-link://v1/…`).
3. Both screens show a six-digit code. If they are the same, press **Codes match** on the phone and **Codes match,
   link phone** on the computer. If not, press **They differ**: nothing is linked.
4. The phone shows the sessions of that computer. Nothing is sent from the phone to the computer in a second QR code:
   the phone always dials out, so a single QR is enough.

Rejected, with a reason on the phone: not a Zeren code, a newer incompatible code version, expired, damaged, already
used or no longer open on the computer (the computer hangs up), unreachable addresses.

To remove a phone: **Computers → Unlink this computer** on the phone, or **Revoke** on the computer. Either side's
removal is respected; a phone removed on the computer is told the next time it connects.

## Connecting from another network

The phone dials the computer, so the phone's own network (including a mobile carrier's NAT) does not matter. The
**computer** must be reachable and **running Zeren**:

- Same Wi-Fi: works straight away.
- Different networks: Zeren asks your router (UPnP) to forward the port and puts the forwarded address in the QR. If your
  router has no UPnP, refuses, or sits behind a second NAT (carrier-grade NAT), a direct connection is **not**
  possible, and no server or relay will quietly make it work: the Zeren settings page and the app both say what they
  found. Options: forward the port yourself and add the address under **Computers → Add an address**, use a VPN or mesh
  you already run, or use an IPv6 address with the port allowed in your firewall.
- Not promised: that direct connections work on every network. Some mobile carriers, hotel and office networks block
  inbound connections. Connection states, a retry countdown, "Try now" and these explanations are on screen. The app
  reconnects by itself when the network changes.

Optional additions that would make this more reliable (a STUN/rendezvous service, a relay) are hosted dependencies. They
are **not** included, and are a decision for the maintainers to make deliberately.

## Privacy

- **Keys**: generated on the phone, one per linked computer, and stored sealed with an AES-256-GCM key held in the
  Android Keystore (never exported). Nothing secret is in the APK.
- **Network**: everything between the two devices is a Noise-encrypted stream; Zeren has no server in the path.
- **Permissions**: `INTERNET` and `ACCESS_NETWORK_STATE` only. The camera is requested when you tap *Scan the code*
  (and the app works without it, by pasting the link). No notifications, location, contacts or storage.
- **Saved copy**: the session list and the last messages of up to 20 conversations are kept on the phone, **sealed
  with the same Keystore key**, so they can be read offline. *Settings → Keep a saved copy* turns it off (and deletes it)
  and *Clear saved data* removes it without unlinking. Unlinking also clears it. Android cloud backup and device
  transfer are disabled for the app.
- **Logs and notifications**: the app writes no logs of conversation content and posts no notifications.
- **Outgoing messages**: a message you write is kept sealed on the phone until the computer confirms it. Each has an
  id, reused on every retry and delivered once by the computer, so a retry after a lost answer never sends twice. The
  screen shows *Waiting for a connection*, *Sending*, *Sent* or *Not sent* for each, with Retry and Discard. A message
  that waited more than 24 hours is marked *Not sent* instead of being sent late.

## Troubleshooting

| You see | Meaning and what to try |
| --- | --- |
| Can't reach your computer | Nothing answered at any address: is Zeren running and the computer awake? Same network? Check Settings → Link phone on the computer. |
| Your computer refused the connection | The code was used or expired, or the computer no longer knows this phone: create a new code, or unlink and link again. |
| This phone was removed on your computer | Someone pressed Revoke. Link again, or remove it here. |
| Your computer stopped answering | The connection went quiet; the app retries by itself. |
| Saved copy | You are reading what was saved earlier; it updates when the computer is reachable. |
| Nothing in the list | Start a session in Zeren; archived sessions are not listed. |

## Build, CI and releases

- `.github/workflows/android-link.yml` runs on pushes and pull requests that touch `apps/android-link`: unit tests
  (including the Noise reference vectors and a full pairing/reconnect run against a Kotlin copy of the desktop side),
  lint, and a debug APK uploaded as `zeren-link-debug-apk`.
- On a tag, `release.yml` calls it and the APK is attached to the GitHub release next to the desktop builds (not part of
  the desktop updater manifest). If the Android job fails the desktop release still goes out, without the APK, with a
  warning in the log. Nothing in these workflows creates a tag or a release by itself.
- **Signing.** No key is committed. To get a signed release APK, create a keystore and set these repository (or
  environment) secrets:

  | Secret | Value |
  | --- | --- |
  | `ZEREN_LINK_KEYSTORE_BASE64` | `base64 -w0 release.jks` |
  | `ZEREN_LINK_KEYSTORE_PASSWORD` | the keystore password |
  | `ZEREN_LINK_KEY_ALIAS` | the key alias |
  | `ZEREN_LINK_KEY_PASSWORD` | the key password |

  ```sh
  keytool -genkeypair -v -keystore release.jks -alias zeren-link -keyalg RSA -keysize 4096 -validity 10000
  ```

  Keep the keystore somewhere safe: losing it means users must uninstall to update. Without the secrets the workflow
  prints a notice, builds no release APK and the release carries the debug-signed APK, named `-android-debug.apk`.
  Locally, the same four values are read from `ZEREN_LINK_KEYSTORE`, `ZEREN_LINK_KEYSTORE_PASSWORD`,
  `ZEREN_LINK_KEY_ALIAS`, `ZEREN_LINK_KEY_PASSWORD` for `./gradlew :app:assembleRelease`.
- The version is the workspace version in `Cargo.toml`; the version code is `2000 + run number` in CI.

## Code map

`crypto/Noise.kt` (the two Noise handshakes on BouncyCastle's X25519, ChaCha20-Poly1305, SHA-256, HMAC; no new
primitives), `protocol/Protocol.kt` (pairing link, verification code, ids), `net/Wire.kt` and `net/Client.kt`
(framing, dialing every address at once, pairing, connection, reconnect/backoff state), `data/` (sealed storage,
sessions model, Activity/Project organizer, outbox, saved copy), `AppModel.kt` (all screen state, plain Kotlin), `ui/`
(Compose screens, theme, Markdown).
