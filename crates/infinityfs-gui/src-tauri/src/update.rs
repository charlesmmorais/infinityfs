//! Atualizações por usuário. O programa instalado continua sendo o inicializador.
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}, process::Command, time::Duration};

use anyhow::{anyhow, ensure, Context, Result};
mod trust;
use trust::{public_key, Policy};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const ROOT: &str = "https://github.com/charlesmmorais/infinityfs/releases";
const MAX: u64 = 256 * 1024 * 1024;
const CHILD: &str = "INFINITYFS_UPDATE_CHILD";

fn target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64.exe",
        ("linux", "x86_64") => "linux-x64.AppImage",
        ("macos", "aarch64" | "x86_64") => "macos-universal.zip",
        _ => "",
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    epoch: u64,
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
    let p = dirs::data_local_dir().context("data")?.join("io.github.charlesmmorais.infinityfs").join("updates-mldsa65-v1");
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

async fn read_metadata(client: &reqwest::Client, url: String) -> Result<Option<Vec<u8>>> {
    let mut r = client.get(url).send().await?;
    if r.status() == reqwest::StatusCode::NOT_FOUND { return Ok(None); }
    ensure!(r.status().is_success(), "HTTP");
    let mut raw = Vec::new();
    while let Some(b) = r.chunk().await? {
        ensure!(raw.len() + b.len() <= trust::LIMIT, "metadata");
        raw.extend_from_slice(&b);
    }
    Ok(Some(raw))
}

async fn metadata(client: &reqwest::Client) -> Result<Option<(Vec<u8>, Vec<u8>, Manifest)>> {
    let key = public_key()?;
    // Independente das releases: a raiz pode revogar uma chave sem publicar um binário.
    let url = "https://raw.githubusercontent.com/charlesmmorais/infinityfs/main/updates/delegation.json";
    let delegation = read_metadata(client, url.into()).await?.context("delegation")?;
    let policy = trust::accept(&directory()?, &key, &delegation)?;
    let url = format!("{ROOT}/latest/download/update-{}.json", target());
    let Some(raw) = read_metadata(client, url).await? else { return Ok(None) };
    let m = policy.manifest(&raw, target())?;
    Ok(Some((delegation, raw, m)))
}

async fn download(requested: String) -> Result<()> {
    let client = client()?;
    let (delegation, raw, m) = metadata(&client).await?.context("missing")?;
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
    let key = public_key()?;
    trust::current(&root, &key)?.permits(&Policy::parse(&delegation, &key)?, true)?;
    fs::write(tmp.path().join("delegation.json"), delegation)?;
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
        let Some((_, _, m)) = metadata(&client()?).await? else { return Ok(None) };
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

fn launch(root: &Path, version: &str, trial: bool, key: &[u8], current: &Policy) -> Result<bool> {
    ensure!(stable(version)? > stable(VERSION)?, "downgrade");
    let dir = root.join(version);
    let issued = Policy::parse(&fs::read(dir.join("delegation.json"))?, key)?;
    current.permits(&issued, trial)?;
    let m = issued.manifest(&fs::read(dir.join("manifest.json"))?, target())?;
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
    let key = public_key()?;
    let Ok(_guard) = lock(&root) else { return Ok(true) };
    dispatch_at(&root, &key, &trust::current(&root, &key)?)
}

fn dispatch_at(root: &Path, key: &[u8], current: &Policy) -> Result<bool> {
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
        match launch(root, &v, s.trial, key, current) {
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
    use fips204::{ml_dsa_65::KG, traits::{KeyGen, SerDes, Signer}};

    fn pk(seed: u8) -> Vec<u8> {
        KG::keygen_from_seed(&[seed; 32]).0.into_bytes().to_vec()
    }

    fn sign(seed: u8, body: serde_json::Value) -> Vec<u8> {
        let sk = KG::keygen_from_seed(&[seed; 32]).1;
        let payload = body.to_string();
        let sig = sk.try_sign_with_seed(&[0; 32], payload.as_bytes(), &[]).unwrap();
        serde_json::json!({"payload":payload,"signature":hex::encode(sig)}).to_string().into_bytes()
    }

    fn delegation(epoch: u64, floor: u64, operator: u8, expires: u64) -> Vec<u8> {
        sign(1, serde_json::json!({
            "role":"io.github.charlesmmorais.infinityfs/delegation/ml-dsa-65/1",
            "epoch":epoch,"retire_before":floor,"operator":hex::encode(pk(operator)),
            "expires":expires,"first":"1.4.0","last":"1.9.9"
        }))
    }

    fn package(seed: u8, version: &str, data: &[u8]) -> Vec<u8> {
        sign(seed, serde_json::json!({
            "product":"io.github.charlesmmorais.infinityfs/gui/ml-dsa-65/2",
            "epoch":1, "target":target(), "version":version,
            "bytes":data.len(), "sha256":hex::encode(Sha256::digest(data))
        }))
    }

    #[test]
    fn openssl_fixture() {
        let Ok(dir) = std::env::var("INFINITYFS_FIXTURE") else { return };
        let dir = Path::new(&dir);
        let key = hex::decode(fs::read_to_string(dir.join("root.hex")).unwrap().trim()).unwrap();
        let p = Policy::parse(&fs::read(dir.join("delegation.json")).unwrap(), &key).unwrap();
        p.permits(&p, true).unwrap();
        for name in ["windows-x64.exe", "linux-x64.AppImage", "macos-universal.zip"] {
            let path = dir.join(format!("update-{name}"));
            let bytes = fs::read(format!("{}.json", path.display())).unwrap();
            check_file(&path, &p.manifest(&bytes, name).unwrap()).unwrap();
        }
    }

    #[test]
    fn rotation_revocation_and_rollback_floor() {
        let root = pk(1);
        let make = |epoch, floor, seed, expiry| Policy::parse(&delegation(epoch, floor, seed, expiry), &root).unwrap();
        let a = make(1, 1, 2, 4102444800);
        let b = make(2, 1, 3, 4102444800);
        let c = make(3, 3, 4, 4102444800);
        a.successor(&b).unwrap();
        b.successor(&c).unwrap();
        b.permits(&a, false).unwrap();
        assert!(b.permits(&a, true).is_err());
        assert!(c.permits(&a, false).is_err());
        assert!(c.permits(&b, false).is_err());
        assert!(c.successor(&a).is_err());
        assert!(c.successor(&make(4, 1, 5, 4102444800)).is_err());
        assert!(a.successor(&make(1, 1, 3, 4102444800)).is_err());
        assert!(a.successor(&make(2, 1, 2, 4102444800)).is_err());
        let expired = make(1, 1, 2, 1);
        assert!(expired.permits(&expired, true).is_err());
        assert!(Policy::parse(&delegation(1,1,1,4102444800), &root).is_err());
        assert!(Policy::parse(&delegation(1,1,2,4102444800), &pk(2)).is_err());
        assert!(b.manifest(&package(2, "1.5.0", b"test"), target()).is_err());
        assert!(a.manifest(&package(1, "1.5.0", b"test"), target()).is_err());
    }

    #[test]
    fn signed_revocation_survives_restart_and_blocks_old_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let key = pk(1);
        let initial = delegation(1, 1, 2, 4102444800);
        let rotated = delegation(2, 1, 3, 4102444800);
        let recovery = delegation(3, 3, 4, 4102444800);
        let old = Policy::parse(&initial, &key).unwrap();
        trust::persist_policy(root, &key, &initial, &rotated).unwrap();
        let policy = trust::load_policy(root, &key, &initial).unwrap();
        policy.permits(&old, false).unwrap();
        assert!(policy.permits(&old, true).is_err());
        trust::persist_policy(root, &key, &initial, &recovery).unwrap();
        for replay in [&initial, &rotated, &delegation(3, 1, 5, 4102444800)] {
            assert!(trust::persist_policy(root, &key, &initial, replay).is_err());
        }
        let policy = trust::load_policy(root, &key, &initial).unwrap();
        assert!(policy.permits(&old, false).is_err());
        policy.permits(&Policy::parse(&recovery, &key).unwrap(), true).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn runs_signed_candidate_and_falls_back_after_startup_failure() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let root_key = pk(1);
        let auth = delegation(1, 1, 2, 4102444800);
        let policy = Policy::parse(&auth, &root_key).unwrap();
        let good = b"#!/bin/sh\ntouch \"$(dirname \"$0\")/ready\"\n";
        let bad = b"#!/bin/sh\nexit 1\n";
        for (version, bytes) in [("1.6.0", &good[..]), ("1.7.0", &bad[..])] {
            let dir = root.join(version);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(target()), bytes).unwrap();
            fs::write(dir.join("delegation.json"), &auth).unwrap();
            fs::write(dir.join("manifest.json"), package(2, version, bytes)).unwrap();
            let mut state = State::load(root).unwrap();
            state.pending = Some(version.into());
            state.save(root).unwrap();
            assert!(dispatch_at(root, &root_key, &policy).unwrap());
            let state = State::load(root).unwrap();
            assert_eq!(state.active.as_deref(), Some("1.6.0"));
            assert!(!state.trial);
        }
        assert_eq!(State::load(root).unwrap().failed.as_deref(), Some("1.7.0"));
        fs::write(root.join("1.6.0").join(target()), b"invalid").unwrap();
        assert!(!dispatch_at(root, &root_key, &policy).unwrap());
        assert!(State::load(root).unwrap().active.is_none());
    }

    #[test]
    fn rejects_wrong_key_target_payload_and_package() {
        let root_key = pk(1);
        let auth = delegation(1, 1, 2, 4102444800);
        let policy = Policy::parse(&auth, &root_key).unwrap();
        let raw = package(2, "1.5.0", b"test");
        let m = policy.manifest(&raw, target()).unwrap();
        assert!(policy.manifest(&raw, "other").is_err());
        let edited = String::from_utf8(raw).unwrap().replace("1.5.0", "1.5.1");
        assert!(policy.manifest(edited.as_bytes(), target()).is_err());
        for v in ["../2", "1.4.1-beta", "1.4.1+dev", "1.3.9", "2.0.0"] {
            assert!(policy.manifest(&package(2, v, b"test"), target()).is_err());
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
