use super::*;
use fips204::{ml_dsa_65::{PublicKey, PK_LEN, SIG_LEN}, traits::{SerDes, Verifier}};
use std::time::{SystemTime, UNIX_EPOCH};

const ROLE: &str = "io.github.charlesmmorais.infinityfs/delegation/ml-dsa-65/1";
const PRODUCT: &str = "io.github.charlesmmorais.infinityfs/gui/ml-dsa-65/2";
const EMBEDDED: &[u8] = include_bytes!("../../../../../updates/delegation.json");
const PIN: &str = include_str!("../../../../../updates/root.hex");
pub(super) const LIMIT: usize = 16384;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    role: String,
    epoch: u64,
    retire_before: u64,
    expires: u64,
    first: String,
    last: String,
    operator: String,
}

fn verify(bytes: &[u8], key: &[u8]) -> Result<String> {
    ensure!(bytes.len() <= LIMIT, "metadata");
    let e: Envelope = serde_json::from_slice(bytes)?;
    let pk = PublicKey::try_from_bytes(key.try_into()?).map_err(|_| anyhow!("public key"))?;
    let sig: [u8; SIG_LEN] = hex::decode(e.signature)?.try_into().map_err(|_| anyhow!("signature size"))?;
    ensure!(pk.verify(e.payload.as_bytes(), &sig, &[]), "ML-DSA-65");
    Ok(e.payload)
}

pub(super) fn public_key() -> Result<[u8; PK_LEN]> {
    ensure!(!target().is_empty(), "platform");
    let key: [u8; PK_LEN] = hex::decode(PIN.trim())?.try_into().map_err(|_| anyhow!("root"))?;
    Policy::parse(EMBEDDED, &key)?;
    Ok(key)
}

impl Policy {
    pub(super) fn parse(raw: &[u8], root_key: &[u8]) -> Result<Self> {
        let p: Self = serde_json::from_str(&verify(raw, root_key)?)?;
        let operator = hex::decode(&p.operator)?;
        ensure!(p.role == ROLE && operator.len() == PK_LEN && operator != root_key, "delegation");
        ensure!(p.retire_before > 0 && p.retire_before <= p.epoch, "epoch");
        ensure!(stable(&p.first)? <= stable(&p.last)?, "range");
        Ok(p)
    }

    fn fresh(&self) -> Result<()> {
        ensure!(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() < self.expires, "expired");
        Ok(())
    }

    pub(super) fn successor(&self, next: &Self) -> Result<()> {
        ensure!(next == self || (next.epoch > self.epoch && next.retire_before >= self.retire_before
            && next.operator != self.operator), "stale or conflicting delegation");
        Ok(())
    }

    pub(super) fn permits(&self, issued: &Self, new_install: bool) -> Result<()> {
        if new_install {
            ensure!(issued == self, "superseded key");
            self.fresh()?;
        } else {
            ensure!(issued == self || (self.retire_before..self.epoch).contains(&issued.epoch), "revoked");
        }
        Ok(())
    }

    pub(super) fn manifest(&self, bytes: &[u8], platform: &str) -> Result<Manifest> {
        let m: Manifest = serde_json::from_str(&verify(bytes, &hex::decode(&self.operator)?)?)?;
        ensure!(m.product == PRODUCT && m.target == platform && m.epoch == self.epoch, "target/epoch");
        let version = stable(&m.version)?;
        ensure!(version >= stable(&self.first)? && version <= stable(&self.last)?, "range");
        ensure!((1..=MAX).contains(&m.bytes) && m.sha256.len() == 64 && hex::decode(&m.sha256)?.len() == 32, "size/hash");
        Ok(m)
    }
}

// A versão instalada fixa um piso de confiança, mesmo num perfil novo.
pub(super) fn current(root: &Path, key: &[u8]) -> Result<Policy> {
    load_policy(root, key, EMBEDDED)
}

pub(super) fn load_policy(root: &Path, key: &[u8], initial: &[u8]) -> Result<Policy> {
    let initial = Policy::parse(initial, key)?;
    match fs::read(root.join("delegation.json")) {
        Ok(raw) => {
            let cached = Policy::parse(&raw, key)?;
            if cached.epoch < initial.epoch {
                cached.successor(&initial)?;
                return Ok(initial);
            }
            initial.successor(&cached)?;
            Ok(cached)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(initial),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn accept(root: &Path, key: &[u8], bytes: &[u8]) -> Result<Policy> {
    persist_policy(root, key, EMBEDDED, bytes)
}

pub(super) fn persist_policy(root: &Path, key: &[u8], initial: &[u8], bytes: &[u8]) -> Result<Policy> {
    let next = Policy::parse(bytes, key)?;
    let _lock = lock(root)?;
    let old = load_policy(root, key, initial)?;
    old.successor(&next)?;
    if old != next {
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(root.join("delegation.json"))?;
    }
    next.fresh()?;
    Ok(next)
}
