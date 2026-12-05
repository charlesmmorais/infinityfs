//! Backup cifrado do índice no próprio backend, e reconstrução a partir dele.
//!
//! Sem o `index.db`, os blocos no backend são inúteis: ninguém sabe quais
//! blocos formam quais arquivos. Este módulo guarda cópias do índice no
//! backend, de forma que **o backend + a senha** bastem para recuperar tudo.
//!
//! ## Objetos no backend
//!
//! * `ifsindex<id>p<n>` — partes de um snapshot do SQLite, cifradas como blocos
//!   comuns (AAD = nome da parte). Não entram na tabela `chunks`, então o `gc`
//!   nunca as apaga.
//! * `ifsmanifest` — o único objeto procurado por nome. Formato:
//!
//! ```text
//! IFSM1
//! format_version=1
//! chunk_size=33554432
//! compression_level=3
//! kdf_salt=<hex>            (vazio se o repositório não é cifrado)
//! key_verifier=<hex>
//! <linha em branco>
//! <manifesto cifrado: bloco IFS1 com AAD "ifsmanifest">
//! ```
//!
//! O cabeçalho em texto claro só contém o que é necessário para derivar a
//! chave a partir da senha (o sal não é segredo). Adulterá-lo faz a senha
//! "não conferir"; não expõe nada.
//!
//! O manifesto cifrado lista os [`KEEP_SNAPSHOTS`] snapshots mais recentes
//! (id, data, tamanho, SHA-256 e referências das partes). Se o mais recente
//! estiver corrompido, a restauração tenta o anterior.

use std::path::{Path, PathBuf};

use rand::RngCore;

use crate::backend::{BackendRef, StorageBackend};
use crate::codec::{sha256_hex, ChunkCodec};
use crate::engine::{Engine, META_COMPRESSION, META_FORMAT, META_SALT, META_VERIFIER};
use crate::keys::MasterKey;
use crate::metadata::{now, MetadataStore};
use crate::{Error, Result};

pub const MANIFEST_NAME: &str = "ifsmanifest";
pub const KEEP_SNAPSHOTS: usize = 3;
const MANIFEST_MAGIC: &str = "IFSM1";
const MANIFEST_LIMIT: usize = 16 * 1024 * 1024;

const META_LAST_FP: &str = "backup.last_fingerprint";
const META_LAST_CREATED: &str = "backup.last_created";
const META_MANIFEST_REF: &str = "backup.manifest_ref";
const META_MANIFEST: &str = "backup.manifest";

/// Um snapshot do índice guardado no backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub id: String,
    pub created: i64,
    pub size: u64,
    pub sha256: String,
    pub parts: Vec<BackendRef>,
}

impl Snapshot {
    fn part_name(id: &str, i: usize) -> String {
        format!("ifsindex{id}p{i}")
    }

    fn to_line(&self) -> String {
        format!("snapshot\t{}\t{}\t{}\t{}\t{}", self.id, self.created, self.size, self.sha256, self.parts.join(","))
    }

    fn from_line(line: &str) -> Option<Self> {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 6 || f[0] != "snapshot" {
            return None;
        }
        Some(Self {
            id: f[1].to_owned(),
            created: f[2].parse().ok()?,
            size: f[3].parse().ok()?,
            sha256: f[4].to_owned(),
            parts: if f[5].is_empty() { Vec::new() } else { f[5].split(',').map(str::to_owned).collect() },
        })
    }
}

/// Tudo o que o backup do índice guardou no backend (manifesto e partes dos
/// snapshots), por exemplo para limpar o backend antigo após uma migração.
pub fn backup_refs(meta: &MetadataStore) -> Result<Vec<BackendRef>> {
    let mut refs: Vec<BackendRef> = meta.get_meta_str(META_MANIFEST_REF)?.into_iter().collect();
    for s in parse_manifest(&meta.get_meta_str(META_MANIFEST)?.unwrap_or_default()) {
        refs.extend(s.parts);
    }
    Ok(refs)
}

fn parse_manifest(text: &str) -> Vec<Snapshot> {
    text.lines().filter_map(Snapshot::from_line).collect()
}

fn render_manifest(snaps: &[Snapshot]) -> String {
    let mut s = String::from("infinityfs-manifest v1\n");
    for snap in snaps {
        s.push_str(&snap.to_line());
        s.push('\n');
    }
    s
}

/// Parâmetros do repositório gravados em texto claro no manifesto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoHeader {
    pub format_version: String,
    pub chunk_size: usize,
    pub compression_level: Option<i32>,
    pub kdf_salt: Option<Vec<u8>>,
    pub key_verifier: Option<Vec<u8>>,
}

impl RepoHeader {
    fn render(&self) -> String {
        format!(
            "{MANIFEST_MAGIC}\nformat_version={}\nchunk_size={}\ncompression_level={}\nkdf_salt={}\nkey_verifier={}\n\n",
            self.format_version,
            self.chunk_size,
            self.compression_level.map(|l| l.to_string()).unwrap_or_else(|| "off".into()),
            self.kdf_salt.as_deref().map(hex::encode).unwrap_or_default(),
            self.key_verifier.as_deref().map(hex::encode).unwrap_or_default(),
        )
    }

    /// Separa o cabeçalho do restante (manifesto cifrado).
    fn parse(blob: &[u8]) -> Result<(Self, &[u8])> {
        let bad = || Error::Integrity("manifesto do backup inválido".into());
        let end = blob.windows(2).position(|w| w == b"\n\n").ok_or_else(bad)?;
        let text = std::str::from_utf8(&blob[..end]).map_err(|_| bad())?;
        let mut lines = text.lines();
        if lines.next() != Some(MANIFEST_MAGIC) {
            return Err(bad());
        }
        let mut h = RepoHeader {
            format_version: String::new(),
            chunk_size: 0,
            compression_level: None,
            kdf_salt: None,
            key_verifier: None,
        };
        let opt_hex = |v: &str| -> Result<Option<Vec<u8>>> {
            if v.is_empty() {
                Ok(None)
            } else {
                hex::decode(v).map(Some).map_err(|_| bad())
            }
        };
        for line in lines {
            let (k, v) = line.split_once('=').ok_or_else(bad)?;
            match k {
                "format_version" => h.format_version = v.to_owned(),
                "chunk_size" => h.chunk_size = v.parse().map_err(|_| bad())?,
                "compression_level" => h.compression_level = if v == "off" { None } else { Some(v.parse().map_err(|_| bad())?) },
                "kdf_salt" => h.kdf_salt = opt_hex(v)?,
                "key_verifier" => h.key_verifier = opt_hex(v)?,
                _ => {} // campos futuros são ignorados
            }
        }
        if h.chunk_size == 0 {
            return Err(bad());
        }
        Ok((h, &blob[end + 2..]))
    }

    /// Deriva a chave (se o repositório for cifrado) e monta o codec.
    fn codec(&self, passphrase: Option<&str>) -> Result<ChunkCodec> {
        let key = match (&self.kdf_salt, &self.key_verifier) {
            (Some(salt), Some(verifier)) => {
                let p = passphrase.ok_or(Error::WrongPassphrase)?;
                let key = MasterKey::derive(p, salt)?;
                key.check_verifier(verifier)?;
                Some(key)
            }
            _ => None,
        };
        Ok(ChunkCodec::new(key.as_ref(), self.compression_level))
    }
}

/// Resultado de [`Engine::backup_index`].
#[derive(Debug, Clone)]
pub enum BackupOutcome {
    /// Nada mudou desde o último backup.
    Unchanged,
    Uploaded(Snapshot),
}

/// Informações sobre o último backup, guardadas no índice local.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupStatus {
    pub last_created: i64,
    pub snapshots: Vec<Snapshot>,
}

/// Arquivo temporário apagado ao sair do escopo.
struct TempFile(PathBuf);

impl TempFile {
    fn new(tag: &str) -> Self {
        let mut r = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut r);
        Self(std::env::temp_dir().join(format!("infinityfs-{tag}-{}-{}.db", std::process::id(), hex::encode(r))))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        for ext in ["-journal", "-wal", "-shm"] {
            let mut p = self.0.clone().into_os_string();
            p.push(ext);
            let _ = std::fs::remove_file(PathBuf::from(p));
        }
    }
}

impl Engine {
    fn header(&self) -> Result<RepoHeader> {
        let meta = self.meta();
        Ok(RepoHeader {
            format_version: meta.get_meta_str(META_FORMAT)?.unwrap_or_default(),
            chunk_size: self.chunk_size,
            compression_level: match meta.get_meta_str(META_COMPRESSION)?.as_deref() {
                None | Some("off") => None,
                Some(l) => l.parse().ok(),
            },
            kdf_salt: meta.get_meta(META_SALT)?,
            key_verifier: meta.get_meta(META_VERIFIER)?,
        })
    }

    /// Estado do último backup do índice (se houver).
    pub fn backup_status(&self) -> Result<Option<BackupStatus>> {
        let meta = self.meta();
        let Some(created) = meta.get_meta_str(META_LAST_CREATED)? else { return Ok(None) };
        let manifest = meta.get_meta_str(META_MANIFEST)?.unwrap_or_default();
        Ok(Some(BackupStatus { last_created: created.parse().unwrap_or(0), snapshots: parse_manifest(&manifest) }))
    }

    /// Envia um snapshot cifrado do índice ao backend, se ele mudou desde o
    /// último backup (ou sempre, com `force`). Mantém os [`KEEP_SNAPSHOTS`]
    /// mais recentes e apaga os mais antigos.
    pub async fn backup_index(&self, force: bool) -> Result<BackupOutcome> {
        // 1. Snapshot consistente, tirado junto com a impressão digital (mesmo lock).
        let tmp = TempFile::new("snapshot");
        let (fingerprint, old_ref, old_manifest) = {
            let meta = self.meta();
            let fp = meta.fingerprint()?;
            let last = meta.get_meta_str(META_LAST_FP)?;
            if !force && last.as_deref() == Some(fp.as_str()) {
                return Ok(BackupOutcome::Unchanged);
            }
            meta.snapshot_to(&tmp.0)?;
            (fp, meta.get_meta_str(META_MANIFEST_REF)?, meta.get_meta_str(META_MANIFEST)?.unwrap_or_default())
        };
        let data = tokio::fs::read(&tmp.0).await?;
        drop(tmp);
        let sha = sha256_hex(&data);

        // 2. Partes do snapshot, cifradas como blocos comuns.
        let mut r = [0u8; 4];
        rand::thread_rng().fill_bytes(&mut r);
        let created = now();
        let id = format!("{created:x}{}", hex::encode(r));
        let mut parts = Vec::new();
        for (i, part) in data.chunks(self.chunk_size.max(1)).enumerate() {
            let name = Snapshot::part_name(&id, i);
            let blob = self.codec.encode(part, &name)?;
            parts.push(self.backend.put(&name, blob).await?);
        }
        let snap = Snapshot { id, created, size: data.len() as u64, sha256: sha.clone(), parts };

        // 3. Novo manifesto: o snapshot novo + os anteriores que cabem na retenção.
        let old = parse_manifest(&old_manifest);
        let keep = KEEP_SNAPSHOTS.saturating_sub(1).min(old.len());
        let mut snaps = vec![snap.clone()];
        snaps.extend_from_slice(&old[..keep]);
        let evicted = &old[keep..];
        let manifest_text = render_manifest(&snaps);

        let mut blob = self.header()?.render().into_bytes();
        blob.extend_from_slice(&self.codec.encode(manifest_text.as_bytes(), MANIFEST_NAME)?);
        let new_ref = self.backend.put(MANIFEST_NAME, blob).await?;

        // 4. Só depois que o manifesto novo existe, apaga o que ficou para trás.
        {
            let meta = self.meta();
            meta.set_meta(META_MANIFEST_REF, &new_ref)?;
            meta.set_meta(META_MANIFEST, &manifest_text)?;
            meta.set_meta(META_LAST_FP, &fingerprint)?;
            meta.set_meta(META_LAST_CREATED, created.to_string())?;
        }
        if let Some(old_ref) = old_ref.filter(|r| *r != new_ref) {
            let _ = self.backend.delete(&old_ref).await;
        }
        for s in evicted {
            for p in &s.parts {
                // Em backends onde o nome é a referência, uma parte nunca é reutilizada.
                let _ = self.backend.delete(p).await;
            }
        }
        Ok(BackupOutcome::Uploaded(snap))
    }
}

/// Resultado de [`restore_index`].
#[derive(Debug, Clone)]
pub struct RestoreOutcome {
    pub snapshot: Snapshot,
    /// Snapshots mais novos que falharam (corrompidos/ausentes), com o motivo.
    pub skipped: Vec<(Snapshot, String)>,
    pub header: RepoHeader,
}

/// Reconstrói o índice a partir do backend: procura o manifesto, confere a
/// senha, baixa o snapshot mais recente íntegro e o grava em `dest`
/// (já com o estado do backup registrado, para que o próximo backup
/// continue a mesma sequência de snapshots).
///
/// A configuração específica da máquina (ex.: `local.path`) vem do snapshot;
/// quem chama deve ajustá-la se o backend estiver em outro lugar agora.
pub async fn restore_index(backend: &dyn StorageBackend, passphrase: Option<&str>, dest: &Path) -> Result<RestoreOutcome> {
    let manifest_ref = backend
        .find_named(MANIFEST_NAME)
        .await?
        .ok_or_else(|| Error::NotFound("nenhum backup do índice encontrado neste backend".into()))?;
    let blob = backend.get(&manifest_ref).await?;
    let (header, sealed) = RepoHeader::parse(&blob)?;
    let codec = header.codec(passphrase)?;
    let manifest = codec.decode(sealed, MANIFEST_NAME, MANIFEST_LIMIT)?;
    let manifest_text = String::from_utf8(manifest).map_err(|_| Error::Integrity("manifesto ilegível".into()))?;
    let snaps = parse_manifest(&manifest_text);
    if snaps.is_empty() {
        return Err(Error::NotFound("o manifesto não lista nenhum snapshot".into()));
    }

    let mut skipped = Vec::new();
    for snap in &snaps {
        match fetch_snapshot(backend, &codec, &header, snap).await {
            Ok(data) => {
                tokio::fs::write(dest, &data).await?;
                let restored = crate::metadata::MetadataStore::open(dest)?;
                restored.set_meta(META_MANIFEST_REF, &manifest_ref)?;
                restored.set_meta(META_MANIFEST, &manifest_text)?;
                restored.set_meta(META_LAST_FP, restored.fingerprint()?)?;
                restored.set_meta(META_LAST_CREATED, snap.created.to_string())?;
                return Ok(RestoreOutcome { snapshot: snap.clone(), skipped, header });
            }
            Err(e) => skipped.push((snap.clone(), e.to_string())),
        }
    }
    let reasons: Vec<String> = skipped.iter().map(|(s, e)| format!("{}: {e}", s.id)).collect();
    Err(Error::Integrity(format!("nenhum snapshot do índice pôde ser recuperado ({})", reasons.join("; "))))
}

async fn fetch_snapshot(backend: &dyn StorageBackend, codec: &ChunkCodec, header: &RepoHeader, snap: &Snapshot) -> Result<Vec<u8>> {
    let mut data = Vec::with_capacity(snap.size as usize);
    for (i, r) in snap.parts.iter().enumerate() {
        let blob = backend.get(r).await?;
        data.extend_from_slice(&codec.decode(&blob, &Snapshot::part_name(&snap.id, i), header.chunk_size)?);
    }
    if data.len() as u64 != snap.size || sha256_hex(&data) != snap.sha256 {
        return Err(Error::Integrity("snapshot corrompido (hash não confere)".into()));
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_roundtrip() {
        let s = vec![
            Snapshot { id: "a1".into(), created: 5, size: 10, sha256: "ff".into(), parts: vec!["1".into(), "2".into()] },
            Snapshot { id: "b2".into(), created: 4, size: 0, sha256: "00".into(), parts: vec![] },
        ];
        assert_eq!(parse_manifest(&render_manifest(&s)), s);
    }

    #[test]
    fn header_roundtrip() {
        let h = RepoHeader {
            format_version: "1".into(),
            chunk_size: 1024,
            compression_level: Some(3),
            kdf_salt: Some(vec![1, 2, 3]),
            key_verifier: Some(vec![9; 40]),
        };
        let mut blob = h.render().into_bytes();
        blob.extend_from_slice(b"\x00binary\n\nrest");
        let (parsed, rest) = RepoHeader::parse(&blob).unwrap();
        assert_eq!(parsed, h);
        assert_eq!(rest, b"\x00binary\n\nrest");
        assert!(RepoHeader::parse(b"garbage\n\n").is_err());
    }
}
