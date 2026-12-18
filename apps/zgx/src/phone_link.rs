//! Phone linking, protocol v1 (docs/phone-link.md).
//!
//! The desktop listens on a TCP port and a phone connects straight to it, using the addresses and one-time secret
//! in a QR code. There is no server, account, signaling service, STUN or TURN involved: if the phone can't reach
//! one of the desktop's own addresses, the link fails and the settings page says why. Pairing is Noise
//! `XKpsk3` (the phone knows the desktop's key from the QR, the QR's secret proves the phone scanned it), and both
//! people then compare a six-digit code derived from the handshake before the phone is trusted.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use snow::{Builder, TransportState};
use zgx_script::{ScriptHost, Value};

use crate::auth::text;
use crate::engine;
use crate::plugins::json_value;

const VERSION: u8 = 1;
const MODE_PAIR: u8 = 1;
const MODE_RECONNECT: u8 = 2;
const PAIR_PARAMS: &str = "Noise_XKpsk3_25519_ChaChaPoly_SHA256";
const RECONNECT_PARAMS: &str = "Noise_XK_25519_ChaChaPoly_SHA256";
const PROLOGUE_PAIR: &[u8] = b"zeren-link/1/pair";
const PROLOGUE_RECONNECT: &[u8] = b"zeren-link/1/reconnect";
const SAS_LABEL: &[u8] = b"zeren-link/1/sas";
const LINK_PREFIX: &str = "zeren-link://v1/";
const PAIR_SECONDS: i64 = 300;
const VERIFY_SECONDS: u64 = 120;
const IDLE_SECONDS: u64 = 60;
const MAX_CONNECTIONS: usize = 4;
const MAX_NAME: usize = 40;
const QR_PREFIX: &str = "phone-link-pairing-";

type Fail = &'static str;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn params(name: &str) -> snow::params::NoiseParams {
    name.parse().expect("the Noise pattern names are constants")
}

fn random32() -> Result<[u8; 32], Fail> {
    let mut out = [0u8; 32];
    getrandom::fill(&mut out).map_err(|_| "random")?;
    Ok(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A phone's id is the start of the SHA-256 of its public key, so it can be compared by eye and never repeats by accident.
fn fingerprint(key: &[u8]) -> String {
    hex(&Sha256::digest(key)[..8])
}

/// The six digits both screens show: derived from the whole handshake, so a different key or secret on either side gives different digits.
fn sas(handshake_hash: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(SAS_LABEL);
    hasher.update(handshake_hash);
    let d = hasher.finalize();
    let n = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

fn clean_name(raw: &str) -> String {
    let name: String = raw.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() { "Phone".to_owned() } else { name }
}

// ---- framing: u16 big-endian length, then that many bytes ------------------------------------------------------

fn write_frame(to: &mut impl Write, data: &[u8]) -> io::Result<()> {
    let len = u16::try_from(data.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
    let mut out = Vec::with_capacity(2 + data.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(data);
    to.write_all(&out)
}

fn read_frame(from: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut head = [0u8; 2];
    from.read_exact(&mut head)?;
    let mut body = vec![0u8; u16::from_be_bytes(head) as usize];
    from.read_exact(&mut body)?;
    Ok(body)
}

fn timed_out(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

fn send(t: &mut TransportState, to: &mut impl Write, message: &Json) -> Result<(), Fail> {
    let plain = message.to_string();
    let mut out = vec![0u8; plain.len() + 16];
    let n = t.write_message(plain.as_bytes(), &mut out).map_err(|_| "noise")?;
    write_frame(to, &out[..n]).map_err(|_| "io")
}

fn recv(t: &mut TransportState, from: &mut impl Read) -> Result<Json, Fail> {
    let sealed = read_frame(from).map_err(|_| "io")?;
    open(t, &sealed)
}

fn open(t: &mut TransportState, sealed: &[u8]) -> Result<Json, Fail> {
    let mut out = vec![0u8; sealed.len()];
    let n = t.read_message(sealed, &mut out).map_err(|_| "noise")?;
    serde_json::from_slice(&out[..n]).map_err(|_| "protocol")
}

// ---- what is kept on disk --------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Device {
    id: String,
    name: String,
    key: String,
    added: i64,
    #[serde(default)]
    seen: Option<i64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    port: u16,
    #[serde(default)]
    private: String,
    #[serde(default)]
    public: String,
    #[serde(default)]
    devices: Vec<Device>,
}

struct Store {
    path: Option<PathBuf>,
    data: Data,
}

impl Store {
    /// A file that is there but unreadable stays untouched: linking is unavailable rather than starting over on top of it.
    fn load(path: Option<PathBuf>) -> Result<Self, Fail> {
        let data = match path.as_deref().map(std::fs::read) {
            None => Data::default(),
            Some(Ok(bytes)) => serde_json::from_slice(&bytes).map_err(|_| "unreadable")?,
            Some(Err(e)) if e.kind() == io::ErrorKind::NotFound => Data::default(),
            Some(Err(_)) => return Err("unreadable"),
        };
        Ok(Self { path, data })
    }

    fn save(&self) -> Result<(), Fail> {
        let Some(path) = &self.path else { return Ok(()) };
        let bytes = serde_json::to_vec_pretty(&self.data).map_err(|_| "failed")?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, bytes).map_err(|_| "failed")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, path).map_err(|_| "failed")
    }

    fn identity(&mut self) -> Result<(Vec<u8>, Vec<u8>), Fail> {
        if self.data.private.is_empty() {
            let pair = Builder::new(params(PAIR_PARAMS)).generate_keypair().map_err(|_| "noise")?;
            self.data.private = B64.encode(&pair.private);
            self.data.public = B64.encode(&pair.public);
            self.save()?;
        }
        let private = B64.decode(&self.data.private).map_err(|_| "unreadable")?;
        let public = B64.decode(&self.data.public).map_err(|_| "unreadable")?;
        Ok((private, public))
    }
}

// ---- the pairing in progress -----------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    Waiting,
    Verifying { code: String, phone: String },
    Trusted(String),
    Declined,
    Expired,
    Failed(Fail),
}

#[derive(Default)]
struct Shared {
    stage: Stage,
    secret: Option<[u8; 32]>,
    expires: i64,
    decision: Option<bool>,
    attempts: u32,
    contact: Option<Fail>,
    qr: Option<PathBuf>,
}

struct Server {
    stop: Arc<AtomicBool>,
    port: u16,
}

struct Core {
    store: Mutex<Store>,
    shared: Mutex<Shared>,
    server: Mutex<Option<Server>>,
    active: AtomicUsize,
    name: String,
    dir: Option<PathBuf>,
}

fn computer_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
        .map_or_else(|| "Zeren desktop".to_owned(), |v| clean_name(&v))
}

#[derive(Debug, Clone, PartialEq)]
struct Candidate {
    addr: SocketAddr,
    kind: &'static str,
}

fn kind_of(ip: IpAddr) -> &'static str {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_private() {
                "lan"
            } else if o[0] == 100 && (64..128).contains(&o[1]) {
                "cgnat"
            } else {
                "public4"
            }
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            if first & 0xfe00 == 0xfc00 { "lan" } else { "global6" }
        }
    }
}

/// The addresses this computer has, found by asking the OS which interface it would use: a UDP `connect` sends no packet.
fn own_addresses() -> Vec<IpAddr> {
    let mut found = Vec::new();
    let mut ask = |bind: &str, toward: &str| {
        if let Ok(socket) = UdpSocket::bind(bind) {
            if socket.connect(toward).is_ok() {
                if let Ok(addr) = socket.local_addr() {
                    found.push(addr.ip());
                }
            }
        }
    };
    ask("0.0.0.0:0", "192.0.2.1:9");
    ask("[::]:0", "[2001:db8::1]:9");
    found.retain(|ip| {
        let link_local = match ip {
            IpAddr::V4(v4) => v4.is_link_local(),
            IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 == 0xfe80,
        };
        !ip.is_loopback() && !ip.is_unspecified() && !link_local
    });
    found
}

fn candidates(port: u16) -> Vec<Candidate> {
    own_addresses().into_iter().map(|ip| Candidate { addr: SocketAddr::new(ip, port), kind: kind_of(ip) }).collect()
}

/// Why a phone may not get through, from the addresses alone. Only what can be known without a third party is said.
fn hints(found: &[Candidate], stage: &Stage, attempts: u32) -> Vec<&'static str> {
    let mut out = Vec::new();
    let has = |kind: &str| found.iter().any(|c| c.kind == kind);
    if found.is_empty() {
        out.push("no_network");
    } else {
        if has("cgnat") {
            out.push("cgnat");
        }
        out.push(if has("public4") || has("global6") { "firewall" } else { "private_only" });
    }
    if matches!(stage, Stage::Waiting | Stage::Expired) && attempts == 0 {
        out.push("no_contact");
    }
    out
}

fn render_qr(data: &str, path: &Path) -> Result<(), Fail> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::L).map_err(|_| "qr")?;
    let n = code.width();
    let (scale, quiet) = (6usize, 4usize);
    let side = (n + 2 * quiet) * scale;
    let colors = code.to_colors();
    let mut pixels = vec![255u8; side * side];
    for y in 0..n {
        for x in 0..n {
            if colors[y * n + x] == Color::Dark {
                for dy in 0..scale {
                    let row = ((y + quiet) * scale + dy) * side + (x + quiet) * scale;
                    pixels[row..row + scale].fill(0);
                }
            }
        }
    }
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, side as u32, side as u32);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().and_then(|mut w| w.write_image_data(&pixels)).map_err(|_| "qr")?;
    }
    std::fs::write(path, png).map_err(|_| "failed")
}

/// What the QR holds: `zeren-link://v1/` and the base64url of this JSON (docs/phone-link.md).
fn pairing_link(desktop_key: &[u8], secret: &[u8; 32], found: &[Candidate], expires: i64, name: &str) -> String {
    let payload = json!({
        "v": 1,
        "n": clean_name(name).chars().take(24).collect::<String>(),
        "k": B64.encode(desktop_key),
        "p": B64.encode(secret),
        "a": found.iter().map(|c| c.addr.to_string()).collect::<Vec<_>>(),
        "e": expires,
    });
    format!("{LINK_PREFIX}{}", B64.encode(payload.to_string()))
}

impl Core {
    fn new(path: Option<PathBuf>, name: String) -> Result<Arc<Self>, Fail> {
        let dir = path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        Ok(Arc::new(Self {
            store: Mutex::new(Store::load(path)?),
            shared: Mutex::new(Shared::default()),
            server: Mutex::new(None),
            active: AtomicUsize::new(0),
            name,
            dir,
        }))
    }

    fn identity(&self) -> Result<(Vec<u8>, Vec<u8>), Fail> {
        lock(&self.store).identity()
    }

    /// Each pairing's QR is its own file, so the picture on screen can never be a previous pairing's.
    fn forget_qr(&self) {
        let shown = lock(&self.shared).qr.take();
        if let Some(path) = shown {
            let _ = std::fs::remove_file(path);
        }
        // A file a crash left behind.
        for entry in self.dir.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(QR_PREFIX) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    fn has_devices(&self) -> bool {
        !lock(&self.store).data.devices.is_empty()
    }

    // -- the listener --

    fn ensure_server(self: &Arc<Self>) -> Result<u16, Fail> {
        let mut server = lock(&self.server);
        if let Some(running) = server.as_ref() {
            return Ok(running.port);
        }
        let wanted = lock(&self.store).data.port;
        let v4 = TcpListener::bind((Ipv4Addr::UNSPECIFIED, wanted))
            .or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))
            .map_err(|_| "bind")?;
        let port = v4.local_addr().map_err(|_| "bind")?.port();
        if port != wanted {
            let mut store = lock(&self.store);
            store.data.port = port;
            let _ = store.save();
        }
        // Where the IPv4 socket is already dual-stack this bind fails, harmlessly.
        let v6 = TcpListener::bind(("::", port)).ok();
        let stop = Arc::new(AtomicBool::new(false));
        for listener in [Some(v4), v6].into_iter().flatten() {
            let _ = listener.set_nonblocking(true);
            let (core, stop) = (Arc::clone(self), Arc::clone(&stop));
            std::thread::spawn(move || core.accept(listener, &stop));
        }
        *server = Some(Server { stop, port });
        Ok(port)
    }

    fn accept(self: Arc<Self>, listener: TcpListener, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if self.active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                        self.active.fetch_sub(1, Ordering::SeqCst);
                        continue;
                    }
                    let core = Arc::clone(&self);
                    std::thread::spawn(move || {
                        let result = core.serve(&mut stream);
                        core.finished(result);
                        core.active.fetch_sub(1, Ordering::SeqCst);
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(150)),
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }

    /// The listener stays only while a pairing is open or a phone is linked.
    fn stop_if_idle(&self) {
        let pairing = lock(&self.shared).secret.is_some();
        if pairing || self.has_devices() {
            return;
        }
        if let Some(server) = lock(&self.server).take() {
            server.stop.store(true, Ordering::Relaxed);
        }
    }

    // -- one connection --

    fn serve(&self, s: &mut TcpStream) -> Result<(), Fail> {
        s.set_nonblocking(false).map_err(|_| "io")?;
        let _ = s.set_nodelay(true);
        patience(s, 10);
        let first = read_frame(s).map_err(|_| "io")?;
        match first.as_slice() {
            [VERSION, MODE_PAIR, msg1 @ ..] => self.pair(s, msg1),
            [VERSION, MODE_RECONNECT, msg1 @ ..] => self.reconnect(s, msg1),
            [VERSION, ..] => Err("mode"),
            _ => Err("version"),
        }
    }

    fn finished(&self, result: Result<(), Fail>) {
        let Err(why) = result else { return };
        let mut shared = lock(&self.shared);
        if matches!(shared.stage, Stage::Verifying { .. }) {
            shared.stage = Stage::Failed(why);
            shared.secret = None;
        } else if shared.stage == Stage::Waiting && matches!(why, "bad_code" | "protocol" | "noise") {
            shared.contact = Some(why);
        }
    }

    fn pair(&self, s: &mut TcpStream, msg1: &[u8]) -> Result<(), Fail> {
        let secret = {
            let mut shared = lock(&self.shared);
            let secret = shared.secret.filter(|_| shared.expires > now() && shared.stage == Stage::Waiting).ok_or("no_pairing")?;
            shared.attempts += 1;
            shared.contact = None;
            secret
        };
        let (private, _) = self.identity()?;
        let mut hs = Builder::new(params(PAIR_PARAMS))
            .local_private_key(&private)
            .psk(3, &secret)
            .prologue(PROLOGUE_PAIR)
            .build_responder()
            .map_err(|_| "noise")?;
        let mut buf = vec![0u8; 65535];
        hs.read_message(msg1, &mut buf).map_err(|_| "noise")?;
        let n = hs.write_message(&[], &mut buf).map_err(|_| "noise")?;
        write_frame(s, &buf[..n]).map_err(|_| "io")?;
        let msg3 = read_frame(s).map_err(|_| "io")?;
        hs.read_message(&msg3, &mut buf).map_err(|_| "bad_code")?;
        let phone_key = hs.get_remote_static().ok_or("noise")?.to_vec();
        let code = sas(hs.get_handshake_hash());
        let mut t = hs.into_transport_mode().map_err(|_| "noise")?;

        let hello = recv(&mut t, s)?;
        if hello["type"] != "hello" || hello["v"].as_u64() != Some(u64::from(VERSION)) {
            return Err("protocol");
        }
        let phone = clean_name(hello["name"].as_str().unwrap_or(""));
        {
            let mut shared = lock(&self.shared);
            if shared.stage != Stage::Waiting {
                return Err("busy");
            }
            shared.stage = Stage::Verifying { code, phone: phone.clone() };
            shared.decision = None;
        }
        let accepted = self.wait_for_decision()?;
        send(&mut t, s, &json!({ "type": "confirm", "ok": accepted }))?;
        if !accepted {
            self.settle(Stage::Declined);
            return Ok(());
        }
        patience(s, VERIFY_SECONDS);
        let theirs = recv(&mut t, s)?;
        if theirs["type"] != "confirm" || theirs["ok"] != true {
            self.settle(Stage::Declined);
            return Ok(());
        }
        let id = self.trust(&phone_key, &phone)?;
        self.settle(Stage::Trusted(id.clone()));
        send(&mut t, s, &json!({ "type": "trusted", "id": id, "name": self.name }))
    }

    fn wait_for_decision(&self) -> Result<bool, Fail> {
        let deadline = now() + VERIFY_SECONDS as i64;
        while now() < deadline {
            {
                let mut shared = lock(&self.shared);
                if let Some(decision) = shared.decision.take() {
                    return Ok(decision);
                }
                if !matches!(shared.stage, Stage::Verifying { .. }) {
                    return Err("cancelled");
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err("timeout")
    }

    fn settle(&self, stage: Stage) {
        let mut shared = lock(&self.shared);
        shared.stage = stage;
        shared.secret = None;
        drop(shared);
        self.forget_qr();
    }

    fn trust(&self, key: &[u8], name: &str) -> Result<String, Fail> {
        let id = fingerprint(key);
        let mut store = lock(&self.store);
        let encoded = B64.encode(key);
        match store.data.devices.iter_mut().find(|d| d.id == id) {
            Some(known) => known.name = name.to_owned(),
            None => store.data.devices.push(Device { id: id.clone(), name: name.to_owned(), key: encoded, added: now(), seen: None }),
        }
        store.save()?;
        Ok(id)
    }

    fn reconnect(&self, s: &mut TcpStream, msg1: &[u8]) -> Result<(), Fail> {
        let (private, _) = self.identity()?;
        let mut hs = Builder::new(params(RECONNECT_PARAMS))
            .local_private_key(&private)
            .prologue(PROLOGUE_RECONNECT)
            .build_responder()
            .map_err(|_| "noise")?;
        let mut buf = vec![0u8; 65535];
        hs.read_message(msg1, &mut buf).map_err(|_| "noise")?;
        let n = hs.write_message(&[], &mut buf).map_err(|_| "noise")?;
        write_frame(s, &buf[..n]).map_err(|_| "io")?;
        let msg3 = read_frame(s).map_err(|_| "io")?;
        hs.read_message(&msg3, &mut buf).map_err(|_| "noise")?;
        let id = fingerprint(hs.get_remote_static().ok_or("noise")?);
        let mut t = hs.into_transport_mode().map_err(|_| "noise")?;
        self.seen(&id).ok_or("unknown_device")?;
        let hello = recv(&mut t, s)?;
        if hello["type"] != "hello" {
            return Err("protocol");
        }
        send(&mut t, s, &json!({ "type": "ready", "v": VERSION, "name": self.name }))?;
        patience(s, 5);
        let mut quiet = 0;
        while quiet < IDLE_SECONDS / 5 {
            match read_frame(s) {
                Ok(sealed) => {
                    quiet = 0;
                    if self.seen(&id).is_none() {
                        return Err("revoked");
                    }
                    let reply = match open(&mut t, &sealed)?["type"].as_str() {
                        Some("ping") => json!({ "type": "pong" }),
                        _ => json!({ "type": "error", "code": "unsupported" }),
                    };
                    send(&mut t, s, &reply)?;
                }
                Err(e) if timed_out(&e) => {
                    quiet += 1;
                    if self.seen(&id).is_none() {
                        return Err("revoked");
                    }
                }
                Err(_) => return Ok(()),
            }
        }
        Ok(())
    }

    /// Marks a trusted phone as just seen; `None` when it is not (or no longer) one.
    fn seen(&self, id: &str) -> Option<()> {
        let mut store = lock(&self.store);
        store.data.devices.iter_mut().find(|d| d.id == id)?.seen = Some(now());
        let _ = store.save();
        Some(())
    }

    // -- what the settings page asks for --

    fn begin(self: &Arc<Self>) -> Result<(), Fail> {
        let port = self.ensure_server()?;
        let (_, public) = self.identity()?;
        let secret = random32()?;
        let expires = now() + PAIR_SECONDS;
        let link = pairing_link(&public, &secret, &candidates(port), expires, &self.name);
        self.forget_qr();
        let qr = self.dir.as_ref().map(|d| d.join(format!("{QR_PREFIX}{expires}-{}.png", hex(&secret[..4]))));
        if let Some(path) = &qr {
            render_qr(&link, path)?;
        }
        let mut shared = lock(&self.shared);
        *shared = Shared { stage: Stage::Waiting, secret: Some(secret), expires, qr, ..Shared::default() };
        Ok(())
    }

    fn cancel(&self) {
        self.forget_qr();
        *lock(&self.shared) = Shared::default();
        self.stop_if_idle();
    }

    fn decide(&self, accept: bool) {
        let mut shared = lock(&self.shared);
        if matches!(shared.stage, Stage::Verifying { .. }) {
            shared.decision = Some(accept);
        }
    }

    fn rename(&self, id: &str, name: &str) -> Result<(), Fail> {
        let mut store = lock(&self.store);
        store.data.devices.iter_mut().find(|d| d.id == id).ok_or("unknown_device")?.name = clean_name(name);
        store.save()
    }

    fn revoke(&self, id: &str) -> Result<(), Fail> {
        {
            let mut store = lock(&self.store);
            let before = store.data.devices.len();
            store.data.devices.retain(|d| d.id != id);
            if store.data.devices.len() == before {
                return Err("unknown_device");
            }
            store.save()?;
        }
        self.stop_if_idle();
        Ok(())
    }

    fn status(&self) -> Json {
        {
            let mut shared = lock(&self.shared);
            if shared.stage == Stage::Waiting && shared.expires <= now() {
                shared.stage = Stage::Expired;
                shared.secret = None;
                drop(shared);
                self.forget_qr();
                self.stop_if_idle();
            }
        }
        let shared = lock(&self.shared);
        let store = lock(&self.store);
        let listening = lock(&self.server).as_ref().map(|s| s.port);
        let port = listening.unwrap_or(store.data.port);
        let found = if port == 0 { Vec::new() } else { candidates(port) };
        let (stage, extra) = match &shared.stage {
            Stage::Idle => ("idle", json!({})),
            Stage::Waiting => ("waiting", json!({ "expires_in": (shared.expires - now()).max(0) })),
            Stage::Verifying { code, phone } => ("verifying", json!({ "code": code, "phone": phone })),
            Stage::Trusted(id) => ("trusted", json!({ "device": id })),
            Stage::Declined => ("declined", json!({})),
            Stage::Expired => ("expired", json!({})),
            Stage::Failed(why) => ("failed", json!({ "error": why })),
        };
        let qr = shared.qr.as_ref().filter(|p| shared.stage == Stage::Waiting && p.exists()).map(|p| p.to_string_lossy().into_owned());
        let mut out = json!({
            "stage": stage,
            "attempts": shared.attempts,
            "contact": shared.contact,
            "listening": listening.is_some(),
            "port": port,
            "name": self.name,
            "qr": qr,
            "candidates": found.iter().map(|c| json!({ "addr": c.addr.to_string(), "kind": c.kind })).collect::<Vec<_>>(),
            "hints": hints(&found, &shared.stage, shared.attempts),
            "devices": store.data.devices.iter().map(|d| json!({
                "id": d.id, "name": d.name, "added": d.added, "seen": d.seen,
            })).collect::<Vec<_>>(),
        });
        for (k, v) in extra.as_object().into_iter().flatten() {
            out[k] = v.clone();
        }
        out
    }
}

fn patience(s: &TcpStream, seconds: u64) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(seconds)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
}

static CORE: OnceLock<Arc<Core>> = OnceLock::new();

fn core() -> Result<Arc<Core>, Fail> {
    if let Some(core) = CORE.get() {
        return Ok(Arc::clone(core));
    }
    // Without the engine's data folder nothing could be kept, so nothing is started (and nothing is cached).
    let path = engine::data_dir().map(|d| d.join("phone-link.json")).ok_or("unavailable")?;
    let core = Core::new(Some(path), computer_name())?;
    Ok(Arc::clone(CORE.get_or_init(|| core)))
}

pub fn install(host: &ScriptHost) {
    // A phone that is already linked can reconnect as soon as Zeren is running.
    if let Ok(core) = core() {
        if core.has_devices() {
            let _ = core.ensure_server();
        }
    }
    host.async_action("phone.status", |_| async { core().map(|c| json_value(&c.status())).map_err(String::from) });
    host.async_action("phone.start", |_| {
        let allowed = crate::plugins::preview::refuse("phone.start");
        async move {
            allowed?;
            let core = core()?;
            core.begin()?;
            Ok(json_value(&core.status()))
        }
    });
    host.async_action("phone.cancel", |_| {
        let allowed = crate::plugins::preview::refuse("phone.cancel");
        async move {
            allowed?;
            let core = core()?;
            core.cancel();
            Ok(json_value(&core.status()))
        }
    });
    host.async_action("phone.confirm", |args| {
        let allowed = crate::plugins::preview::refuse("phone.confirm");
        let accept = matches!(args.field("accept"), Some(Value::Bool(true)));
        async move {
            allowed?;
            let core = core()?;
            core.decide(accept);
            Ok(json_value(&core.status()))
        }
    });
    host.async_action("phone.rename", |args| {
        let allowed = crate::plugins::preview::refuse("phone.rename");
        let id = args.field("id").map(text).unwrap_or_default();
        let name = args.field("name").map(text).unwrap_or_default();
        async move {
            allowed?;
            let core = core()?;
            core.rename(&id, &name)?;
            Ok(json_value(&core.status()))
        }
    });
    host.async_action("phone.revoke", |args| {
        let allowed = crate::plugins::preview::refuse("phone.revoke");
        let id = args.field("id").map(text).unwrap_or_default();
        async move {
            allowed?;
            let core = core()?;
            core.revoke(&id)?;
            Ok(json_value(&core.status()))
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zeren-phone-link-{tag}-{}-{}", std::process::id(), now()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("phone-link.json")
    }

    /// The phone's side of protocol v1, as an Android app would implement it.
    struct Phone {
        stream: TcpStream,
        t: TransportState,
        hash: Vec<u8>,
        public: Vec<u8>,
    }

    fn dial(port: u16, mode: u8, desktop_key: &[u8], secret: Option<&[u8; 32]>, private: &[u8]) -> Result<Phone, Fail> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|_| "io")?;
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let (name, prologue) = if mode == MODE_PAIR { (PAIR_PARAMS, PROLOGUE_PAIR) } else { (RECONNECT_PARAMS, PROLOGUE_RECONNECT) };
        let builder = Builder::new(params(name)).local_private_key(private).remote_public_key(desktop_key).prologue(prologue);
        let mut hs = match secret {
            Some(secret) => builder.psk(3, secret).build_initiator(),
            None => builder.build_initiator(),
        }
        .map_err(|_| "noise")?;
        let mut buf = vec![0u8; 65535];
        let n = hs.write_message(&[], &mut buf).map_err(|_| "noise")?;
        let mut first = vec![VERSION, mode];
        first.extend_from_slice(&buf[..n]);
        write_frame(&mut stream, &first).map_err(|_| "io")?;
        let msg2 = read_frame(&mut stream).map_err(|_| "io")?;
        hs.read_message(&msg2, &mut buf).map_err(|_| "noise")?;
        let n = hs.write_message(&[], &mut buf).map_err(|_| "noise")?;
        write_frame(&mut stream, &buf[..n]).map_err(|_| "io")?;
        let hash = hs.get_handshake_hash().to_vec();
        let t = hs.into_transport_mode().map_err(|_| "noise")?;
        Ok(Phone { stream, t, hash, public: Vec::new() })
    }

    fn keypair() -> (Vec<u8>, Vec<u8>) {
        let pair = Builder::new(params(PAIR_PARAMS)).generate_keypair().unwrap();
        (pair.private, pair.public)
    }

    fn decode_link(link: &str) -> Json {
        let body = link.strip_prefix(LINK_PREFIX).expect("the link has its prefix");
        serde_json::from_slice(&B64.decode(body).unwrap()).unwrap()
    }

    fn wait_for(core: &Core, want: &str) -> Json {
        for _ in 0..100 {
            let status = core.status();
            if status["stage"] == want {
                return status;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("never reached {want}: {}", core.status());
    }

    fn open_pairing(tag: &str) -> (Arc<Core>, u16, Vec<u8>, [u8; 32]) {
        let core = Core::new(Some(temp(tag)), "Test desktop".into()).unwrap();
        core.begin().unwrap();
        let port = lock(&core.server).as_ref().unwrap().port;
        let (_, public) = core.identity().unwrap();
        let secret = lock(&core.shared).secret.unwrap();
        (core, port, public, secret)
    }

    #[test]
    fn a_phone_is_linked_only_after_both_sides_confirm_the_same_code() {
        let (core, port, desktop_key, secret) = open_pairing("pair");
        let (private, public) = keypair();
        let mut phone = dial(port, MODE_PAIR, &desktop_key, Some(&secret), &private).unwrap();
        phone.public = public.clone();
        send(&mut phone.t, &mut phone.stream, &json!({ "type": "hello", "v": 1, "name": "Pixel 9" })).unwrap();

        let status = wait_for(&core, "verifying");
        assert_eq!(status["code"], sas(&phone.hash));
        assert_eq!(status["phone"], "Pixel 9");
        assert!(core.status()["devices"].as_array().unwrap().is_empty(), "not trusted before anyone confirms");

        core.decide(true);
        assert_eq!(recv(&mut phone.t, &mut phone.stream).unwrap()["ok"], true);
        send(&mut phone.t, &mut phone.stream, &json!({ "type": "confirm", "ok": true })).unwrap();
        assert_eq!(recv(&mut phone.t, &mut phone.stream).unwrap()["type"], "trusted");

        let status = wait_for(&core, "trusted");
        assert_eq!(status["devices"][0]["id"], fingerprint(&public));
        assert_eq!(status["devices"][0]["name"], "Pixel 9");
    }

    #[test]
    fn declining_on_the_desktop_trusts_nothing() {
        let (core, port, desktop_key, secret) = open_pairing("decline");
        let (private, _) = keypair();
        let mut phone = dial(port, MODE_PAIR, &desktop_key, Some(&secret), &private).unwrap();
        send(&mut phone.t, &mut phone.stream, &json!({ "type": "hello", "v": 1, "name": "Phone" })).unwrap();
        wait_for(&core, "verifying");
        core.decide(false);
        assert_eq!(recv(&mut phone.t, &mut phone.stream).unwrap()["ok"], false);
        let status = wait_for(&core, "declined");
        assert!(status["devices"].as_array().unwrap().is_empty());
    }

    #[test]
    fn a_phone_that_did_not_scan_the_code_cannot_pair() {
        let (core, port, desktop_key, _) = open_pairing("wrong");
        let (private, _) = keypair();
        let wrong = random32().unwrap();
        let mut phone = dial(port, MODE_PAIR, &desktop_key, Some(&wrong), &private).unwrap();
        let _ = send(&mut phone.t, &mut phone.stream, &json!({ "type": "hello", "v": 1, "name": "Phone" }));
        for _ in 0..50 {
            if core.status()["contact"] == "bad_code" {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let status = core.status();
        assert_eq!(status["stage"], "waiting");
        assert_eq!(status["contact"], "bad_code");
        assert_eq!(status["attempts"], 1);
        assert!(status["devices"].as_array().unwrap().is_empty());
    }

    #[test]
    fn a_linked_phone_reconnects_until_it_is_revoked() {
        let (core, port, desktop_key, secret) = open_pairing("reconnect");
        let (private, public) = keypair();
        let mut phone = dial(port, MODE_PAIR, &desktop_key, Some(&secret), &private).unwrap();
        send(&mut phone.t, &mut phone.stream, &json!({ "type": "hello", "v": 1, "name": "Phone" })).unwrap();
        wait_for(&core, "verifying");
        core.decide(true);
        recv(&mut phone.t, &mut phone.stream).unwrap();
        send(&mut phone.t, &mut phone.stream, &json!({ "type": "confirm", "ok": true })).unwrap();
        recv(&mut phone.t, &mut phone.stream).unwrap();
        wait_for(&core, "trusted");

        let mut again = dial(port, MODE_RECONNECT, &desktop_key, None, &private).unwrap();
        send(&mut again.t, &mut again.stream, &json!({ "type": "hello", "v": 1 })).unwrap();
        assert_eq!(recv(&mut again.t, &mut again.stream).unwrap()["type"], "ready");
        send(&mut again.t, &mut again.stream, &json!({ "type": "ping" })).unwrap();
        assert_eq!(recv(&mut again.t, &mut again.stream).unwrap()["type"], "pong");

        core.revoke(&fingerprint(&public)).unwrap();
        let (stranger, _) = keypair();
        // With its last phone revoked the listener stops, so the stranger may not even get a connection.
        if let Ok(mut refused) = dial(port, MODE_RECONNECT, &desktop_key, None, &stranger) {
            let _ = send(&mut refused.t, &mut refused.stream, &json!({ "type": "hello", "v": 1 }));
            assert!(recv(&mut refused.t, &mut refused.stream).is_err(), "an unknown phone is dropped without an answer");
        }
    }

    #[test]
    fn an_expired_pairing_stops_taking_phones_and_says_so() {
        let (core, _, _, _) = open_pairing("expired");
        lock(&core.shared).expires = now() - 1;
        let status = core.status();
        assert_eq!(status["stage"], "expired");
        assert!(status["qr"].is_null());
        assert!(status["hints"].as_array().unwrap().iter().any(|h| h == "no_contact"));
    }

    #[test]
    fn the_pairing_link_carries_what_a_phone_needs_and_nothing_else() {
        let (_, public) = keypair();
        let secret = random32().unwrap();
        let found = vec![Candidate { addr: "192.168.1.20:4000".parse().unwrap(), kind: "lan" }];
        let link = pairing_link(&public, &secret, &found, 1_700_000_300, "My desktop");
        let payload = decode_link(&link);
        let mut keys: Vec<&str> = payload.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["a", "e", "k", "n", "p", "v"]);
        assert_eq!(payload["a"][0], "192.168.1.20:4000");
        assert_eq!(B64.decode(payload["k"].as_str().unwrap()).unwrap(), public);
        assert_eq!(B64.decode(payload["p"].as_str().unwrap()).unwrap(), secret);
    }

    #[test]
    fn the_qr_is_a_png_big_enough_to_scan() {
        let path = temp("qr").with_file_name("qr.png");
        render_qr(&format!("{LINK_PREFIX}{}", "A".repeat(300)), &path).unwrap();
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
        let side = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        assert!(side >= 200, "{side}");
    }

    #[test]
    fn the_code_is_six_digits_that_depend_on_the_whole_handshake() {
        let a = sas(b"one handshake");
        assert_eq!(a.len(), 7);
        assert!(a.chars().all(|c| c.is_ascii_digit() || c == ' '));
        assert_eq!(a, sas(b"one handshake"));
        assert_ne!(a, sas(b"another handshake"));
    }

    #[test]
    fn addresses_are_told_apart_by_how_far_they_reach() {
        let kind = |s: &str| kind_of(s.parse().unwrap());
        assert_eq!(kind("192.168.1.5"), "lan");
        assert_eq!(kind("10.0.0.5"), "lan");
        assert_eq!(kind("100.72.1.9"), "cgnat");
        assert_eq!(kind("203.0.113.9"), "public4");
        assert_eq!(kind("fd12::1"), "lan");
        assert_eq!(kind("2001:db8::1"), "global6");
    }

    #[test]
    fn what_blocks_a_phone_is_said_from_the_addresses_only() {
        let at = |ip: &str| Candidate { addr: SocketAddr::new(ip.parse().unwrap(), 4000), kind: kind_of(ip.parse().unwrap()) };
        assert_eq!(hints(&[], &Stage::Idle, 0), ["no_network"]);
        assert_eq!(hints(&[at("192.168.1.5")], &Stage::Idle, 0), ["private_only"]);
        assert_eq!(hints(&[at("100.72.1.9")], &Stage::Idle, 0), ["cgnat", "private_only"]);
        assert_eq!(hints(&[at("2001:db8::1")], &Stage::Waiting, 0), ["firewall", "no_contact"]);
        assert_eq!(hints(&[at("2001:db8::1")], &Stage::Waiting, 2), ["firewall"]);
    }

    #[test]
    fn names_are_trimmed_and_never_empty() {
        assert_eq!(clean_name("  Pixel\u{7} 9 "), "Pixel 9");
        assert_eq!(clean_name("   "), "Phone");
        assert_eq!(clean_name(&"x".repeat(100)).len(), MAX_NAME);
    }

    #[test]
    fn linked_phones_are_kept_across_restarts_and_a_broken_file_is_left_alone() {
        let path = temp("store");
        let core = Core::new(Some(path.clone()), "d".into()).unwrap();
        core.trust(b"a phone key", "Pixel").unwrap();
        core.rename(&fingerprint(b"a phone key"), "Work phone").unwrap();
        let again = Core::new(Some(path.clone()), "d".into()).unwrap();
        assert_eq!(lock(&again.store).data.devices[0].name, "Work phone");
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(Core::new(Some(path.clone()), "d".into()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{ not json");
    }

    #[test]
    fn frames_round_trip_and_an_oversized_one_is_refused() {
        let mut wire = Vec::new();
        write_frame(&mut wire, b"hello").unwrap();
        assert_eq!(read_frame(&mut &wire[..]).unwrap(), b"hello");
        assert!(write_frame(&mut Vec::new(), &vec![0u8; 70_000]).is_err());
    }
}
