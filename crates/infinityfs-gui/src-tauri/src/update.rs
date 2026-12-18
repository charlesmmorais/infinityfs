//! Atualizações por usuário. O programa instalado continua sendo o inicializador.
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}, process::Command, time::Duration};

use anyhow::{anyhow, ensure, Context, Result};
use ring::signature::{UnparsedPublicKey, ED25519};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const ROOT: &str = "https://github.com/charlesmmorais/infinityfs/releases";
const MAX: u64 = 256 * 1024 * 1024;
const CHILD: &str = "INFINITYFS_UPDATE_CHILD";
const KEY: Option<&str> = option_env!("INFINITYFS_UPDATE_PUBLIC_KEY");

fn target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64.exe",
        ("linux", "x86_64") => "linux-x64.AppImage",
        ("macos", "aarch64" | "x86_64") => "macos-universal.zip",
        _ => "",
    }
}

fn public_key() -> Result<[u8; 32]> {
    ensure!(!target().is_empty(), "platform");
    hex::decode(KEY.context("key")?)?.try_into().map_err(|_| anyhow!("key"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    product: String,
    version: String,
    target: String,
    bytes: u64,
    sha256: String,
}

fn stable(s: &str) -> Result<Version> {
    let v = Version::parse(s)?;
    ensure!(v.pre.is_empty() && v.build.is_empty() && v.to_string() == s, "version");
    Ok(v)
}

fn signed(bytes: &[u8], key: &[u8], platform: &str) -> Result<Manifest> {
    ensure!(bytes.len() <= 8192, "metadata");
    let e: Envelope = serde_json::from_slice(bytes)?;
    UnparsedPublicKey::new(&ED25519, key).verify(e.payload.as_bytes(), &hex::decode(e.signature)?)
        .map_err(|_| anyhow!("signature"))?;
    let m: Manifest = serde_json::from_str(&e.payload)?;
    ensure!(m.product == "io.github.charlesmmorais.infinityfs/gui/1" && m.target == platform, "target");
    stable(&m.version)?;
    ensure!((1..=MAX).contains(&m.bytes) && m.sha256.len() == 64 && hex::decode(&m.sha256)?.len() == 32, "size/hash");
    Ok(m)
}

fn check_file(path: &Path, m: &Manifest) -> Result<()> {
    let mut f = fs::File::open(path)?;
    ensure!(f.metadata()?.len() == m.bytes, "size");
    let mut h = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        h.update(&buf[..n]);
    }
    ensure!(hex::encode(h.finalize()) == m.sha256, "digest");
    Ok(())
}

fn directory() -> Result<PathBuf> {
    let p = dirs::data_local_dir().context("data")?.join("io.github.charlesmmorais.infinityfs").join("updates-v1");
    fs::create_dir_all(&p)?;
    Ok(p)
}

fn lock(root: &Path) -> Result<fs::File> {
    let file = fs::File::options().create(true).truncate(false).read(true).write(true).open(root.join("lock"))?;
    file.try_lock().map_err(|_| anyhow!("busy"))?;
    Ok(file)
}

#[derive(Default, Serialize, Deserialize, Debug)]
#[serde(default)]
struct State {
    active: Option<String>,
    previous: Option<String>,
    pending: Option<String>,
    trial: bool,
    failed: Option<String>,
    highest: Option<String>,
}

impl State {
    fn load(root: &Path) -> Result<Self> {
        match fs::read(root.join("state.json")) {
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, root: &Path) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(&mut tmp, self)?;
        tmp.as_file().sync_all()?;
        tmp.persist(root.join("state.json"))?;
        Ok(())
    }

    fn eligible(&self, version: &str) -> Result<bool> {
        let v = stable(version)?;
        Ok(v > stable(VERSION)? && v > stable(self.highest.as_deref().unwrap_or(VERSION))?
            && self.failed.as_deref() != Some(version) && self.pending.is_none() && !self.trial)
    }

    fn rollback(&mut self) {
        self.failed = self.active.take();
        self.active = self.previous.take();
        self.trial = false;
        self.pending = None;
    }

    fn start(&mut self) {
        if self.trial {
            self.rollback();
        } else if let Some(v) = self.pending.take() {
            self.previous = self.active.replace(v);
            self.trial = true;
        }
    }

    fn confirm(&mut self) {
        self.highest.clone_from(&self.active);
        self.trial = false;
        self.failed = None;
    }
}

fn client() -> Result<reqwest::Client> {
    // Mesmo provedor TLS dos backends HTTP, inclusive em instalações sem NASM.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(reqwest::Client::builder().https_only(true).connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(300)).user_agent("InfinityFS-Updater").build()?)
}

async fn metadata(client: &reqwest::Client) -> Result<Option<(Vec<u8>, Manifest)>> {
    let url = format!("{ROOT}/latest/download/update-{}.json", target());
    let mut r = client.get(url).send().await?;
    if r.status() == reqwest::StatusCode::NOT_FOUND { return Ok(None); }
    ensure!(r.status().is_success(), "HTTP");
    let mut raw = Vec::new();
    while let Some(b) = r.chunk().await? {
        ensure!(raw.len() + b.len() <= 8192, "metadata");
        raw.extend_from_slice(&b);
    }
    let m = signed(&raw, &public_key()?, target())?;
    Ok(Some((raw, m)))
}

async fn download(requested: String) -> Result<()> {
    let client = client()?;
    let (raw, m) = metadata(&client).await?.context("missing")?;
    let root = directory()?;
    ensure!(requested == m.version && State::load(&root)?.eligible(&requested)?, "version");
    let url = format!("{ROOT}/download/v{}/update-{}", m.version, target());
    let mut r = client.get(url).send().await?.error_for_status()?;
    let tmp = tempfile::tempdir_in(&root)?;
    let path = tmp.path().join(target());
    let mut out = fs::File::create(&path)?;
    let mut remaining = m.bytes;
    while let Some(b) = r.chunk().await? {
        remaining = remaining.checked_sub(b.len() as u64).context("size")?;
        out.write_all(&b)?;
    }
    ensure!(remaining == 0, "truncated");
    out.sync_all()?;
    drop(out);
    check_file(&path, &m)?;
    fs::write(tmp.path().join("manifest.json"), raw)?;
    let _guard = lock(&root)?;
    let mut state = State::load(&root)?;
    ensure!(state.eligible(&requested)?, "version");
    let dest = root.join(&requested);
    if dest.exists() {
        // Interrupção depois do rename e antes da troca do estado.
        ensure!(state.active.as_ref() != Some(&requested) && state.previous.as_ref() != Some(&requested), "active");
        let old = tempfile::tempdir_in(&root)?;
        fs::rename(&dest, old.path().join("interrupted"))?;
    }
    fs::rename(tmp.path(), dest)?;
    state.pending = Some(requested);
    state.save(&root)
}

#[derive(Serialize)]
pub struct Info {
    version: &'static str,
    enabled: bool,
    pending: Option<String>,
    rollback: bool,
    failed: Option<String>,
}

#[tauri::command]
pub fn update_info() -> Result<Info, String> {
    let s = directory().and_then(|p| State::load(&p)).map_err(|_| "state")?;
    Ok(Info { version: VERSION, enabled: public_key().is_ok(), pending: s.pending,
        rollback: s.active.as_deref() == Some(VERSION), failed: s.failed })
}

#[tauri::command]
pub async fn check_update() -> Result<Option<String>, String> {
    let result: Result<Option<String>> = async {
        public_key()?;
        let Some((_, m)) = metadata(&client()?).await? else { return Ok(None) };
        Ok(State::load(&directory()?)?.eligible(&m.version)?.then_some(m.version))
    }.await;
    result.map_err(|_| "check".into())
}

#[tauri::command]
pub async fn stage_update(version: String) -> Result<(), String> {
    download(version).await.map_err(|_| "download".into())
}

#[tauri::command]
pub fn undo_update() -> Result<(), String> {
    let result: Result<()> = (|| {
        let p = directory()?;
        let _guard = lock(&p)?;
        let mut s = State::load(&p)?;
        if s.pending.take().is_none() {
            ensure!(s.active.as_deref() == Some(VERSION), "active");
            s.rollback();
        }
        s.save(&p)
    })();
    result.map_err(|_| "rollback".into())
}

#[cfg(not(target_os = "macos"))]
fn executable(path: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(path.into())
}

#[cfg(target_os = "macos")]
fn executable(path: &Path) -> Result<PathBuf> {
    let temp = tempfile::tempdir_in(path.parent().context("parent")?)?;
    ensure!(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(path).arg(temp.path()).status()?.success(), "ditto");
    let app = temp.path().join("InfinityFS.app");
    ensure!(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&app).status()?.success(), "bundle");
    let dest = path.with_extension("app");
    if dest.exists() {
        fs::rename(&dest, temp.path().join("previous.app"))?;
    }
    fs::rename(app, &dest)?;
    Ok(dest.join("Contents/MacOS/infinityfs-gui"))
}

fn launch(root: &Path, version: &str, trial: bool, key: &[u8]) -> Result<bool> {
    ensure!(stable(version)? > stable(VERSION)?, "downgrade");
    let dir = root.join(version);
    let m = signed(&fs::read(dir.join("manifest.json"))?, key, target())?;
    ensure!(m.version == version, "version");
    let path = dir.join(target());
    check_file(&path, &m)?;
    let ready = dir.join("ready");
    if trial && ready.exists() { fs::remove_file(&ready)?; }
    let mut cmd = Command::new(executable(&path)?);
    cmd.env(CHILD, version);
    if std::env::args().any(|a| a == crate::startup::AUTOSTART_ARG) {
        cmd.arg(crate::startup::AUTOSTART_ARG);
    }
    // O AppImage precisa montar seu próprio ambiente.
    #[cfg(target_os = "linux")]
    for name in ["APPIMAGE", "APPDIR", "ARGV0", "OWD", "LD_LIBRARY_PATH"] {
        cmd.env_remove(name);
    }
    let mut child = cmd.spawn()?;
    if !trial { return Ok(true); }
    for _ in 0..600 {
        if ready.exists() { return Ok(true); }
        if child.try_wait()?.is_some() { return Ok(false); }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Não encerre à força um processo que possa ter aberto uma unidade.
    Err(anyhow!("timeout"))
}

fn running(root: &Path) -> Result<fs::File> {
    let file = fs::File::options().create(true).truncate(false).read(true).write(true).open(root.join("running"))?;
    file.try_lock().map_err(|_| anyhow!("running"))?;
    Ok(file)
}

pub fn instance_guard() -> Option<fs::File> {
    running(&directory().ok()?).ok()
}

pub fn dispatch() -> Result<bool> {
    if std::env::var(CHILD).as_deref() == Ok(VERSION) || public_key().is_err() {
        return Ok(false);
    }
    let root = directory()?;
    // Um segundo atalho deve só ativar a janela existente. Nunca consome uma atualização.
    if running(&root).is_err() { return Ok(false); }
    dispatch_at(&root, &public_key()?)
}

fn dispatch_at(root: &Path, key: &[u8]) -> Result<bool> {
    let Ok(_guard) = lock(root) else { return Ok(true) };
    let mut s = State::load(root)?;
    s.start();
    s.save(root)?;
    while let Some(v) = s.active.clone() {
        if stable(&v)? <= stable(VERSION)? {
            s.active = None;
            s.previous = None;
            s.trial = false;
            s.save(root)?;
            break;
        }
        match launch(root, &v, s.trial, key) {
            Ok(true) => {
                if s.trial {
                    s.confirm();
                    s.save(root)?;
                }
                return Ok(true);
            }
            Err(e) if e.to_string() == "timeout" => return Ok(true),
            _ => {
                s.rollback();
                s.save(root)?;
            }
        }
    }
    Ok(false)
}

/// O frontend já recebeu a primeira resposta válida do monitor.
pub fn is_child() -> bool {
    std::env::var(CHILD).as_deref() == Ok(VERSION)
}

#[tauri::command]
pub fn update_ready(app: tauri::AppHandle) -> Result<(), String> {
    static START: std::sync::Once = std::sync::Once::new();
    if std::env::var(CHILD).as_deref() == Ok(VERSION) {
        let root = directory().map_err(|_| "directory")?;
        fs::write(root.join(VERSION).join("ready"), b"ok").map_err(|_| "ready")?;
        START.call_once(|| { tauri::async_runtime::spawn(crate::startup::auto_open(app)); });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn openssl_fixture() {
        let Ok(dir) = std::env::var("INFINITYFS_FIXTURE") else { return };
        let pk = hex::decode(std::env::var("INFINITYFS_FIXTURE_PUBLIC").unwrap()).unwrap();
        let path = Path::new(&dir).join(format!("update-{}", target()));
        let bytes = fs::read(format!("{}.json", path.display())).unwrap();
        let m = signed(&bytes, &pk, target()).unwrap();
        check_file(&path, &m).unwrap();
    }

    fn envelope(key: &Ed25519KeyPair, version: &str) -> Vec<u8> {
        package(key, version, b"test")
    }

    fn package(key: &Ed25519KeyPair, version: &str, data: &[u8]) -> Vec<u8> {
        let payload = serde_json::json!({
            "product": "io.github.charlesmmorais.infinityfs/gui/1", "target": target(), "version": version,
            "bytes": data.len(), "sha256": hex::encode(Sha256::digest(data))
        }).to_string();
        let signature = hex::encode(key.sign(payload.as_bytes()).as_ref());
        serde_json::json!({"payload":payload,"signature":signature}).to_string().into_bytes()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn runs_signed_candidate_and_falls_back_after_startup_failure() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let key = Ed25519KeyPair::from_seed_unchecked(&[9; 32]).unwrap();
        let pk = key.public_key().as_ref();
        let good = b"#!/bin/sh\ntouch \"$(dirname \"$0\")/ready\"\n";
        let bad = b"#!/bin/sh\nexit 1\n";
        for (version, bytes) in [("1.5.0", &good[..]), ("1.6.0", &bad[..])] {
            let dir = root.join(version);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(target()), bytes).unwrap();
            fs::write(dir.join("manifest.json"), package(&key, version, bytes)).unwrap();
            let mut state = State::load(root).unwrap();
            state.pending = Some(version.into());
            state.save(root).unwrap();
            assert!(dispatch_at(root, pk).unwrap());
            let state = State::load(root).unwrap();
            assert_eq!(state.active.as_deref(), Some("1.5.0"));
            assert!(!state.trial);
        }
        assert_eq!(State::load(root).unwrap().failed.as_deref(), Some("1.6.0"));
        fs::write(root.join("1.5.0").join(target()), b"invalid").unwrap();
        assert!(!dispatch_at(root, pk).unwrap());
        assert!(State::load(root).unwrap().active.is_none());
    }

    #[test]
    fn rejects_wrong_key_target_payload_and_package() {
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let pk = key.public_key().as_ref();
        let raw = envelope(&key, "1.5.0");
        let m = signed(&raw, pk, target()).unwrap();
        assert!(signed(&raw, &[4; 32], target()).is_err());
        assert!(signed(&raw, pk, "other").is_err());
        let edited = String::from_utf8(raw).unwrap().replace("1.5.0", "2.0.0");
        assert!(signed(edited.as_bytes(), pk, target()).is_err());
        for v in ["../2", "1.4.1-beta", "1.4.1+dev"] {
            assert!(signed(&envelope(&key, v), pk, target()).is_err());
        }
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("file");
        fs::write(&p, b"test").unwrap();
        check_file(&p, &m).unwrap();
        for bytes in ["fake", "cut", "extra"] {
            fs::write(&p, bytes).unwrap();
            assert!(check_file(&p, &m).is_err());
        }
    }

    #[test]
    fn crash_before_ready_returns_to_last_good_version() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = State { active: Some("1.4.1".into()), pending: Some("1.5.0".into()), ..State::default() };
        s.start();
        s.save(dir.path()).unwrap();
        let mut s = State::load(dir.path()).unwrap();
        s.start();
        assert_eq!(s.active.as_deref(), Some("1.4.1"));
        assert!(!s.eligible("1.5.0").unwrap());
        assert!(s.eligible("1.5.1").unwrap());
        assert!(!s.eligible(VERSION).unwrap());
    }

    #[test]
    fn confirmed_update_can_be_undone_without_replay() {
        let mut s = State { pending: Some("1.6.0".into()), ..State::default() };
        s.start();
        s.confirm();
        s.start();
        assert_eq!(s.active.as_deref(), Some("1.6.0"));
        s.rollback();
        assert!(s.active.is_none());
        assert!(!s.eligible("1.5.0").unwrap());
        assert!(!s.eligible("1.6.0").unwrap());
        assert!(s.eligible("1.6.1").unwrap());
    }
}
