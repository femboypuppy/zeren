use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, ChildStdout, Command},
};
use zeren_proto::voice::VoiceRejection;
const MAX_FRAME: usize = 128 * 1024;

/// The microphone and speaker chosen for calls on this computer, by the names the helper lists them under.
/// `None` is the system's default.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DeviceSelection {
    pub microphone: Option<String>,
    pub speaker: Option<String>,
}

const SELECTION_FILE: &str = "voice-devices.json";

impl DeviceSelection {
    pub fn load(data_dir: &Path) -> Self {
        std::fs::read(data_dir.join(SELECTION_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        std::fs::write(data_dir.join(SELECTION_FILE), serde_json::to_vec(self)?)
    }
}

/// The microphones and speakers the helper can open, by name.
pub async fn list_devices(helper: &Path) -> Result<(Vec<String>, Vec<String>), VoiceRejection> {
    let mut host = NativeHost::open(helper, Default::default()).await?;
    if !host.device_selection {
        host.close();
        return Err(VoiceRejection::Unsupported);
    }
    let found = async { Ok((host.devices("input").await?, host.devices("output").await?)) }.await;
    host.close();
    found
}

pub struct NativeHost {
    stop: tokio_util::sync::CancellationToken,
    input: ChildStdin,
    output: ChildStdout,
    device_selection: bool,
    voice_lock: bool,
}
impl Drop for NativeHost {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
impl NativeHost {
    fn command(path: &Path) -> Command {
        let mut cmd = Command::new(path);
        cmd.env_clear();
        for (k, v) in std::env::vars_os() {
            if matches!(
                k.to_string_lossy().to_ascii_uppercase().as_str(),
                "SYSTEMROOT"
                    | "WINDIR"
                    | "HOME"
                    | "USERPROFILE"
                    | "LOCALAPPDATA"
                    | "APPDATA"
                    | "TEMP"
                    | "TMP"
                    | "TMPDIR"
                    | "XDG_RUNTIME_DIR"
                    | "PULSE_SERVER"
                    | "PULSE_COOKIE"
                    | "PIPEWIRE_REMOTE"
                    | "DBUS_SESSION_BUS_ADDRESS"
                    | "HTTP_PROXY"
                    | "HTTPS_PROXY"
                    | "ALL_PROXY"
                    | "NO_PROXY"
                    | "SSL_CERT_FILE"
                    | "SSL_CERT_DIR"
                    | "REQUESTS_CA_BUNDLE"
                    | "CURL_CA_BUNDLE"
            ) {
                cmd.env(k, v);
            }
        }
        for k in [
            "GST_PLUGIN_PATH",
            "GST_PLUGIN_PATH_1_0",
            "GST_PLUGIN_SYSTEM_PATH",
            "GST_PLUGIN_SYSTEM_PATH_1_0",
        ] {
            cmd.env(k, "");
        }
        cmd.env(
            "GST_REGISTRY",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GST_REGISTRY_UPDATE", "no")
        .env("GST_REGISTRY_FORK", "no");
        #[cfg(target_os = "linux")]
        for directory in [
            "/usr/lib/x86_64-linux-gnu/alsa-lib",
            "/usr/lib/aarch64-linux-gnu/alsa-lib",
            "/usr/lib64/alsa-lib",
            "/usr/lib/alsa-lib",
        ] {
            if Path::new(directory).is_dir() {
                cmd.env("ALSA_PLUGIN_DIR", directory);
                break;
            }
        }
        cmd.current_dir(path.parent().unwrap())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        cmd
    }
    pub async fn open(
        path: &Path,
        stop: tokio_util::sync::CancellationToken,
    ) -> Result<Self, VoiceRejection> {
        let (device_selection, voice_lock) = helper_features(path)?;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            Self::command(path).arg("--build-commit").output(),
        )
        .await
        .map_err(|_| VoiceRejection::NativeRuntimeUnavailable)?
        .map_err(|_| VoiceRejection::NativeRuntimeUnavailable)?;
        let commit = std::str::from_utf8(&result.stdout)
            .ok()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .filter(|_| result.status.success())
            .ok_or(VoiceRejection::NativeRuntimeUnavailable)?;
        let mut child = Self::command(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| VoiceRejection::NativeRuntimeUnavailable)?;
        let input = child.stdin.take().ok_or(VoiceRejection::Protocol)?;
        let output = child.stdout.take().ok_or(VoiceRejection::Protocol)?;
        let reaper_stop = stop.clone();
        tokio::spawn(async move {
            tokio::select! {biased;
                _=reaper_stop.cancelled()=>{let _=child.start_kill();let _=child.wait().await;},
                _=child.wait()=>{},
            }
        });
        let mut host = Self {
            stop: stop.clone(),
            input,
            output,
            device_selection,
            voice_lock,
        };
        let unavailable = |reason| match reason {
            VoiceRejection::Protocol => VoiceRejection::NativeRuntimeUnavailable,
            reason => reason,
        };
        host.expect(
            json!({"type":"hello","protocol":1,"buildCommit":commit}),
            "ready",
            30,
        )
        .await
        .map_err(unavailable)?;
        host.expect(json!({"type":"initializeRuntime"}), "runtimeReady", 30)
            .await
            .map_err(unavailable)?;
        Ok(host)
    }
    pub async fn exchange(
        &mut self,
        message: Value,
        seconds: u64,
    ) -> Result<Value, VoiceRejection> {
        if self.stop.is_cancelled() {
            return Err(VoiceRejection::Protocol);
        }
        struct ExchangeGuard(Option<tokio_util::sync::CancellationToken>);
        impl Drop for ExchangeGuard {
            fn drop(&mut self) {
                if let Some(stop) = &self.0 {
                    stop.cancel();
                }
            }
        }
        let mut guard = ExchangeGuard(Some(self.stop.clone()));
        let result = tokio::time::timeout(Duration::from_secs(seconds), async {
            let payload = serde_json::to_vec(&message).map_err(|_| VoiceRejection::Protocol)?;
            if payload.len() > MAX_FRAME {
                return Err(VoiceRejection::Overflow);
            }
            self.input
                .write_u32(payload.len() as u32)
                .await
                .map_err(|_| VoiceRejection::Protocol)?;
            self.input
                .write_all(&payload)
                .await
                .map_err(|_| VoiceRejection::Protocol)?;
            self.input
                .flush()
                .await
                .map_err(|_| VoiceRejection::Protocol)?;
            let length = self
                .output
                .read_u32()
                .await
                .map_err(|_| VoiceRejection::Protocol)? as usize;
            if length == 0 || length > MAX_FRAME {
                return Err(VoiceRejection::Overflow);
            }
            let mut payload = vec![0; length];
            self.output
                .read_exact(&mut payload)
                .await
                .map_err(|_| VoiceRejection::Protocol)?;
            serde_json::from_slice(&payload).map_err(|_| VoiceRejection::Protocol)
        })
        .await
        .map_err(|_| VoiceRejection::Protocol)?;
        if result.is_ok() {
            guard.0 = None;
        }
        result
    }
    pub async fn expect(
        &mut self,
        message: Value,
        expected: &str,
        seconds: u64,
    ) -> Result<(), VoiceRejection> {
        if self.exchange(message, seconds).await?["type"] != expected {
            self.stop.cancel();
            return Err(VoiceRejection::Protocol);
        }
        Ok(())
    }
    /// The helper's WebRTC offer. From Codex 0.178 it exits unless it first holds the lock
    /// that keeps two voice calls on this computer apart, the same file Codex's own app locks.
    pub async fn start_transport(&mut self) -> Result<Value, VoiceRejection> {
        if self.voice_lock {
            let path = voice_lock_path().ok_or(VoiceRejection::NativeRuntimeUnavailable)?;
            // The helper doesn't answer while another call holds the lock.
            self.expect(json!({"type":"claimVoice","lockPath":path.as_os_str()}), "voiceClaimed", 5)
                .await
                .map_err(|_| VoiceRejection::Busy)?;
        }
        self.exchange(json!({"type":"startTransport"}), 20).await
    }
    pub async fn controls(&mut self, muted: bool) -> Result<(), VoiceRejection> {
        self.expect(json!({"type":"setAudioControls","controls":{"microphoneMuted":muted,"speakerSuppressed":false}}),"audioControlsApplied",5).await
    }
    async fn devices(&mut self, kind: &str) -> Result<Vec<String>, VoiceRejection> {
        let v = self
            .exchange(json!({"type":"listDevices","kind":kind}), 10)
            .await?;
        let found = v["devices"].as_array().ok_or(VoiceRejection::Protocol)?;
        Ok(found
            .iter()
            .filter_map(|d| d["name"].as_str().map(str::to_owned))
            .collect())
    }
    pub async fn open_devices(&mut self, chosen: &DeviceSelection) -> Result<(), VoiceRejection> {
        let mut message = json!({"type":"openDevices"});
        if self.device_selection {
            let mut selection = json!({});
            for (key, kind, name) in [
                ("microphone", "input", &chosen.microphone),
                ("speaker", "output", &chosen.speaker),
            ] {
                // The helper dies on a name it can't find, so an unplugged device falls back to the default.
                if let Some(name) = name
                    && self.devices(kind).await?.contains(name)
                {
                    selection[key] = json!(name);
                }
            }
            message["selection"] = selection;
        }
        self.expect(message, "devicesOpened", 5).await
    }
    pub fn close(&self) {
        self.stop.cancel();
    }
    pub async fn levels(&mut self) -> Result<(u16, u16), VoiceRejection> {
        let v = self.exchange(json!({"type":"inspectAudio"}), 5).await?;
        if v["type"] != "audioState" {
            return Err(VoiceRejection::Protocol);
        }
        let mic = v["state"]["microphonePeak"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or(VoiceRejection::Protocol)?;
        let speaker = v["state"]["speakerPeak"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or(VoiceRejection::Protocol)?;
        Ok((mic, speaker))
    }
}

fn voice_lock_path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        var("XDG_RUNTIME_DIR")
            .or_else(|| var("XDG_DATA_HOME"))
            .or_else(|| var("HOME").map(|home| home.join(".local/share")))
    };
    Some(base?.join("com.openai.codex").join("voice.lock"))
}

/// Whether the helper takes a device selection, and whether it wants the voice lock claimed.
fn helper_features(path: &Path) -> Result<(bool, bool), VoiceRejection> {
    let root = path
        .parent()
        .and_then(Path::parent)
        .ok_or(VoiceRejection::NativeRuntimeUnavailable)?;
    let bytes = match std::fs::read(root.join("manifest.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((false, false)),
        Err(_) => return Err(VoiceRejection::NativeRuntimeUnavailable),
    };
    let manifest: Value =
        serde_json::from_slice(&bytes).map_err(|_| VoiceRejection::NativeRuntimeUnavailable)?;
    let version = manifest["appVersion"]
        .as_str()
        .and_then(|v| semver::Version::parse(v).ok())
        .ok_or(VoiceRejection::Unsupported)?;
    Ok((
        version >= semver::Version::new(0, 161, 0),
        version >= semver::Version::new(0, 178, 0),
    ))
}

fn runtime_target() -> Result<&'static str, VoiceRejection> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
        ("macos", "x86_64") => Ok("x86_64-apple-darwin"),
        ("linux", "x86_64") => Ok("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Ok("aarch64-unknown-linux-gnu"),
        ("windows", "x86_64") => Ok("x86_64-pc-windows-msvc"),
        ("windows", "aarch64") => Ok("aarch64-pc-windows-msvc"),
        _ => Err(VoiceRejection::Unsupported),
    }
}

const HELPER: &str = if cfg!(windows) {
    "bin/codex-voice-host.exe"
} else {
    "bin/codex-voice-host"
};

pub fn installed_helper(codex_executable: &Path) -> Result<PathBuf, VoiceRejection> {
    let binary = codex_executable
        .canonicalize()
        .map_err(|_| VoiceRejection::NativeRuntimeUnavailable)?;
    let beside = binary
        .parent()
        .and_then(Path::parent)
        .ok_or(VoiceRejection::NativeRuntimeUnavailable)?;
    let shimmed = if beside.join("codex-package.json").is_file() {
        None
    } else {
        npm_shim_package(binary.parent().unwrap_or(beside))
    };
    let root = shimmed.as_deref().unwrap_or(beside);
    let manifest: Value = std::fs::read(root.join("codex-package.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or(VoiceRejection::NativeRuntimeUnavailable)?;
    let version = manifest["version"]
        .as_str()
        .and_then(|v| semver::Version::parse(v).ok())
        .ok_or(VoiceRejection::Unsupported)?;
    if manifest["layoutVersion"] != 1 || version < semver::Version::new(0, 159, 0) {
        return Err(VoiceRejection::Unsupported);
    }
    let path = root.join("codex-resources/voice").join(HELPER);
    if path.canonicalize().ok().as_ref() != Some(&path) || !path.is_file() {
        return Err(VoiceRejection::NativeRuntimeUnavailable);
    }
    Ok(path)
}

fn npm_platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("codex-win32-x64"),
        ("windows", "aarch64") => Some("codex-win32-arm64"),
        ("macos", "aarch64") => Some("codex-darwin-arm64"),
        ("macos", "x86_64") => Some("codex-darwin-x64"),
        ("linux", "x86_64") => Some("codex-linux-x64"),
        ("linux", "aarch64") => Some("codex-linux-arm64"),
        _ => None,
    }
}

/// npm's Windows launcher (`codex.cmd`) sits beside `node_modules` and doesn't resolve to the package the way a
/// symlink does, so the package is found under it instead.
fn npm_shim_package(dir: &Path) -> Option<PathBuf> {
    dir.join("node_modules/@openai/codex/node_modules/@openai")
        .join(npm_platform()?)
        .join("vendor")
        .join(runtime_target().ok()?)
        .canonicalize()
        .ok()
        .filter(|root| root.join("codex-package.json").is_file())
}

pub fn media_helper(codex_executable: Option<&Path>) -> Result<PathBuf, VoiceRejection> {
    if let Some(path) = std::env::var_os("ZEREN_VOICE_MEDIA_DIR") {
        return verify_runtime(Path::new(&path));
    }
    installed_helper(codex_executable.ok_or(VoiceRejection::NativeRuntimeUnavailable)?)
}

pub const BUILD_COMMIT: &str = "a956835d020762cb2b570053af06f643a11c0ecc";

pub fn verify_runtime(root: &Path) -> Result<std::path::PathBuf, VoiceRejection> {
    use sha2::{Digest, Sha256};
    let reject = || VoiceRejection::NativeRuntimeUnavailable;
    if root.file_name() != Some("voice".as_ref())
        || root.parent().and_then(Path::file_name) != Some("codex-resources".as_ref())
    {
        return Err(reject());
    }
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(root.join("zeren-runtime.json")).map_err(|_| reject())?,
    )
    .map_err(|_| reject())?;
    if manifest["buildCommit"] != BUILD_COMMIT
        || manifest["protocol"] != 1
        || manifest["target"] != runtime_target()?
    {
        return Err(VoiceRejection::Unsupported);
    }
    let files = manifest["sha256"].as_object().ok_or_else(reject)?;
    if !files.contains_key(HELPER)
        || !files.contains_key("runtime.json")
        || !files.contains_key("NOTICE.md")
    {
        return Err(reject());
    }
    for (name, digest) in files {
        let path = Path::new(name);
        if path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(reject());
        }
        let bytes = std::fs::read(root.join(path)).map_err(|_| reject())?;
        if digest.as_str() != Some(format!("{:x}", Sha256::digest(&bytes)).as_str()) {
            return Err(reject());
        }
    }
    Ok(root.join(HELPER))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn codex_package(root: &Path, version: &str, helper: bool) -> PathBuf {
        let codex = root.join(if cfg!(windows) {
            "bin/codex.exe"
        } else {
            "bin/codex"
        });
        std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
        std::fs::write(&codex, "").unwrap();
        std::fs::write(
            root.join("codex-package.json"),
            json!({"layoutVersion":1,"version":version}).to_string(),
        )
        .unwrap();
        if helper {
            let path = root.join("codex-resources/voice").join(HELPER);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        codex
    }

    #[test]
    fn helper_is_resolved_from_the_installed_codex_package() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap().join("release");
        let codex = codex_package(&root, "0.160.0", true);
        assert_eq!(
            installed_helper(&codex).unwrap(),
            root.join("codex-resources/voice").join(HELPER)
        );
        codex_package(&root, "0.158.9", true);
        assert_eq!(
            installed_helper(&codex).unwrap_err(),
            VoiceRejection::Unsupported
        );
        let npm = temp.path().join("npm");
        let codex = codex_package(&npm, "0.160.0", false);
        assert_eq!(
            installed_helper(&codex).unwrap_err(),
            VoiceRejection::NativeRuntimeUnavailable
        );
        std::fs::remove_file(npm.join("codex-package.json")).unwrap();
        assert_eq!(
            installed_helper(&codex).unwrap_err(),
            VoiceRejection::NativeRuntimeUnavailable
        );
    }

    #[test]
    fn helper_device_choice_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(DeviceSelection::load(dir.path()), DeviceSelection::default());
        let chosen = DeviceSelection {
            microphone: Some("Headset".into()),
            speaker: None,
        };
        chosen.save(dir.path()).unwrap();
        assert_eq!(DeviceSelection::load(dir.path()), chosen);
    }

    #[test]
    fn helper_is_found_behind_npms_launcher_shim() {
        let temp = tempfile::tempdir().unwrap();
        let npm = temp.path().canonicalize().unwrap().join("npm");
        let package = npm
            .join("node_modules/@openai/codex/node_modules/@openai")
            .join(npm_platform().unwrap())
            .join("vendor")
            .join(runtime_target().unwrap());
        codex_package(&package, "0.179.0", true);
        let shim = npm.join("codex.cmd");
        std::fs::write(&shim, "").unwrap();
        assert_eq!(
            installed_helper(&shim).unwrap(),
            package.canonicalize().unwrap().join("codex-resources/voice").join(HELPER)
        );
    }

    #[tokio::test]
    #[ignore = "requires a projected runtime in ZEREN_VOICE_MEDIA_DIR"]
    async fn packaged_native_runtime_initializes_without_audio_devices() {
        let path = media_helper(None).unwrap();
        let host = NativeHost::open(&path, Default::default()).await.unwrap();
        host.close();
    }

    #[test]
    fn runtime_rejects_missing_tampered_misplaced_and_incompatible_resources() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("Resources/codex-resources/voice");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(verify_runtime(&dir).is_err());
        let mut hashes = serde_json::Map::new();
        for name in [HELPER, "runtime.json", "NOTICE.md"] {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, name).unwrap();
            hashes.insert(
                name.into(),
                json!(format!("{:x}", Sha256::digest(name.as_bytes()))),
            );
        }
        let mut manifest = json!({"protocol":1,"buildCommit":BUILD_COMMIT,"target":runtime_target().unwrap(),"sha256":hashes});
        let save = |m: &Value| {
            std::fs::write(
                dir.join("zeren-runtime.json"),
                serde_json::to_vec(m).unwrap(),
            )
            .unwrap()
        };
        save(&manifest);
        assert_eq!(verify_runtime(&dir).unwrap(), dir.join(HELPER));
        let elsewhere = temp.path().join("Resources/voice");
        std::fs::rename(temp.path().join("Resources/codex-resources"), &elsewhere).unwrap();
        assert!(verify_runtime(&elsewhere.join("voice")).is_err());
        std::fs::rename(&elsewhere, temp.path().join("Resources/codex-resources")).unwrap();
        std::fs::write(dir.join("runtime.json"), "tampered").unwrap();
        assert!(verify_runtime(&dir).is_err());
        std::fs::write(dir.join("runtime.json"), "runtime.json").unwrap();
        manifest["protocol"] = json!(2);
        save(&manifest);
        assert_eq!(
            verify_runtime(&dir).unwrap_err(),
            VoiceRejection::Unsupported
        );
        manifest["protocol"] = json!(1);
        manifest["target"] = json!("incompatible-platform");
        save(&manifest);
        assert_eq!(
            verify_runtime(&dir).unwrap_err(),
            VoiceRejection::Unsupported
        );
        manifest["target"] = json!(runtime_target().unwrap());
        manifest["sha256"].as_object_mut().unwrap().remove(HELPER);
        save(&manifest);
        assert!(verify_runtime(&dir).is_err());
        manifest["sha256"][HELPER] = json!(format!("{:x}", Sha256::digest(HELPER.as_bytes())));
        manifest["sha256"]["../escape"] = json!("digest");
        save(&manifest);
        assert!(verify_runtime(&dir).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn desktop_media_opens_default_devices_with_old_and_new_helpers() {
        use std::os::unix::fs::PermissionsExt;
        use zeren_voice_session::VoiceMediaEndpoint;

        for version in [None, Some("0.159.0"), Some("0.161.0"), Some("0.179.0")] {
            let dir = tempfile::tempdir().unwrap();
            let codex = codex_package(dir.path(), version.unwrap_or("0.160.0"), true);
            let helper = installed_helper(&codex).unwrap();
            std::fs::write(
                &helper,
                include_bytes!("../../harness/tests/fixtures/fake-codex-voice-host.py"),
            )
            .unwrap();
            std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
            if let Some(version) = version {
                std::fs::write(
                    helper
                        .parent()
                        .unwrap()
                        .parent()
                        .unwrap()
                        .join("manifest.json"),
                    json!({"appVersion":version}).to_string(),
                )
                .unwrap();
            }
            let media = DesktopMedia {
                path: helper,
                host: Default::default(),
                stop: Default::default(),
            };
            media.prepare().await.unwrap();
            media.offer().await.unwrap();
            media
                .apply_answer(
                    zeren_proto::voice::remote::Sdp::new("fixture-answer".into()).unwrap(),
                )
                .await
                .unwrap();
            media.set_muted(true).await.unwrap();
            assert_eq!(media.levels().await.unwrap(), (1024, 0));
            media.stop.cancel();
        }
    }

    #[test]
    fn malformed_helper_metadata_is_not_treated_as_a_legacy_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let codex = codex_package(dir.path(), "0.161.0", true);
        let helper = installed_helper(&codex).unwrap();
        let manifest = helper
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("manifest.json");
        for contents in ["{", "{}", r#"{"appVersion":"invalid"}"#] {
            std::fs::write(&manifest, contents).unwrap();
            assert!(helper_features(&helper).is_err());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn helper_that_cannot_start_its_runtime_is_a_runtime_failure() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("codex-voice-host");
        std::fs::write(
            &helper,
            "#!/usr/bin/env python3\nimport json,struct,sys\n\
             if sys.argv[1:]==['--build-commit']: print('commit'); sys.exit(0)\n\
             n=struct.unpack('>I',sys.stdin.buffer.read(4))[0]; sys.stdin.buffer.read(n)\n\
             b=json.dumps({'type':'ready'}).encode()\n\
             sys.stdout.buffer.write(struct.pack('>I',len(b))+b); sys.stdout.flush()\n\
             sys.stdin.buffer.read(4); sys.exit(23)\n",
        )
        .unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let result = NativeHost::open(&helper, Default::default()).await;
        assert_eq!(result.err(), Some(VoiceRejection::NativeRuntimeUnavailable));
    }
}

pub struct DesktopMedia {
    path: std::path::PathBuf,
    host: tokio::sync::Mutex<Option<NativeHost>>,
    stop: tokio_util::sync::CancellationToken,
}
impl DesktopMedia {
    pub fn for_codex(codex_executable: Option<&Path>) -> Result<Self, VoiceRejection> {
        Ok(Self {
            path: media_helper(codex_executable)?,
            host: Default::default(),
            stop: Default::default(),
        })
    }
}
#[async_trait::async_trait]
impl zeren_voice_session::VoiceMediaEndpoint for DesktopMedia {
    async fn prepare(&self) -> Result<(), VoiceRejection> {
        let host = NativeHost::open(&self.path, self.stop.clone()).await?;
        if self.stop.is_cancelled() {
            return Err(VoiceRejection::InvalidLease);
        }
        *self.host.lock().await = Some(host);
        Ok(())
    }
    async fn offer(&self) -> Result<zeren_proto::voice::remote::Sdp, VoiceRejection> {
        let mut state = self.host.lock().await;
        let host = state.as_mut().ok_or(VoiceRejection::InvalidLease)?;
        let offer = host.start_transport().await?;
        if offer["type"] != "offer" {
            return Err(VoiceRejection::Protocol);
        }
        zeren_proto::voice::remote::Sdp::new(
            offer["sdp"]
                .as_str()
                .ok_or(VoiceRejection::Protocol)?
                .into(),
        )
    }
    async fn apply_answer(
        &self,
        answer: zeren_proto::voice::remote::Sdp,
    ) -> Result<(), VoiceRejection> {
        let mut state = self.host.lock().await;
        let host = state.as_mut().ok_or(VoiceRejection::InvalidLease)?;
        host.expect(
            json!({"type":"applyAnswer","sdp":answer.expose()}),
            "transportReady",
            20,
        )
        .await?;
        host.open_devices(&DeviceSelection::default()).await?;
        host.expect(json!({"type":"setAudioControls","controls":{"microphoneMuted":true,"speakerSuppressed":true}}),"audioControlsApplied",5).await
    }
    async fn set_muted(&self, muted: bool) -> Result<(), VoiceRejection> {
        self.host
            .lock()
            .await
            .as_mut()
            .ok_or(VoiceRejection::InvalidLease)?
            .controls(muted)
            .await
    }
    async fn levels(&self) -> Result<(u16, u16), VoiceRejection> {
        self.host
            .lock()
            .await
            .as_mut()
            .ok_or(VoiceRejection::InvalidLease)?
            .levels()
            .await
    }
    fn close(&self) {
        self.stop.cancel();
    }
}
impl Drop for DesktopMedia {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
