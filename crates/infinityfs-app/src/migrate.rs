//! Migração de um repositório para outro destino (outro chat do Telegram,
//! outra pasta, ou entre backends).
//!
//! Os blocos são copiados exatamente como estão (já comprimidos e cifrados:
//! não é preciso decifrar nada). Entre chats do Telegram eles são
//! *encaminhados* em lotes de 100, sem baixar nem reenviar. O índice só passa
//! a apontar para o novo destino no final; se a migração for interrompida,
//! basta repetir o comando: ela continua de onde parou e, até lá, o
//! repositório segue funcionando no destino antigo.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use infinityfs_core::backup_refs;

use crate::{build_backend, open_engine, open_meta, read_backend_config, write_backend_config, BackendConfig};

/// Progresso, informado a cada bloco copiado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MigrateProgress {
    pub done: u64,
    pub total: u64,
    /// Bytes copiados nesta execução.
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrateReport {
    /// Blocos copiados nesta execução (os de execuções anteriores não contam).
    pub copied: u64,
    /// Total de blocos do repositório.
    pub total: u64,
    /// Cópia por encaminhamento dentro do Telegram.
    pub forwarded: bool,
    /// Itens apagados do destino antigo (com `delete_old`).
    pub deleted_old: u64,
    /// Itens que não puderam ser apagados do destino antigo.
    pub delete_failures: u64,
}

/// Descrição estável de um destino (para comparar e para retomar).
pub fn describe(cfg: &BackendConfig) -> Result<String> {
    Ok(match cfg {
        BackendConfig::Local { path } => format!("local:{}", std::path::absolute(path)?.display()),
        #[cfg(feature = "telegram")]
        BackendConfig::Telegram { target, .. } => {
            format!("telegram:{}", infinityfs_backends::TelegramTarget::parse(target).as_config())
        }
        #[cfg(not(feature = "telegram"))]
        BackendConfig::Telegram { target, .. } => format!("telegram:{target}"),
        BackendConfig::S3(c) => format!(
            "s3:{}/{}/{}",
            c.endpoint.as_deref().unwrap_or("aws").trim().trim_end_matches('/'),
            c.bucket.trim(),
            c.prefix.trim_matches('/')
        ),
        BackendConfig::OneDrive { id, .. } => format!("onedrive:{id}"),
        BackendConfig::WebDav(c) => format!("webdav:{}", c.url.trim().trim_end_matches('/')),
    })
}

/// Destino de uma migração iniciada e não concluída, se houver.
pub fn pending_migration(repo: &Path) -> Result<Option<String>> {
    Ok(open_meta(repo)?.migration_dest()?)
}

/// Copia todos os blocos para `new_cfg`, passa o repositório a usar o novo
/// destino e envia lá um backup novo do índice. Com `delete_old`, apaga do
/// destino antigo os blocos e os backups do índice depois que tudo deu certo.
///
/// Quem chama deve segurar o [`RepoLock`](infinityfs_core::RepoLock).
pub async fn migrate(
    repo: &Path,
    new_cfg: &BackendConfig,
    passphrase: impl FnOnce() -> Result<String>,
    delete_old: bool,
    progress: impl Fn(MigrateProgress) + Send + Sync,
) -> Result<MigrateReport> {
    // A senha só é usada no final (backup do índice no novo destino), mas é
    // conferida antes de copiar qualquer coisa.
    let mut pass: Option<String> = None;
    drop(
        open_engine(repo, || {
            let p = passphrase()?;
            pass = Some(p.clone());
            Ok(p)
        })
        .await?,
    );

    if let BackendConfig::Local { path } = new_cfg {
        std::fs::create_dir_all(path).map_err(|e| anyhow!("não foi possível criar {}: {e}", path.display()))?;
    }

    // Destino `new`: cria o canal agora e migra para o id dele (assim uma
    // migração interrompida e retomada não cria um segundo canal).
    #[cfg(feature = "telegram")]
    let created;
    #[cfg(feature = "telegram")]
    let new_cfg = match new_cfg {
        BackendConfig::Telegram { api_id, target } => match infinityfs_backends::TelegramTarget::parse(target) {
            infinityfs_backends::TelegramTarget::New(name) => {
                // Uma migração para um chat do Telegram interrompida: retoma
                // nele (é o canal criado da vez anterior).
                let pending = open_meta(repo)?
                    .migration_dest()?
                    .and_then(|d| d.strip_prefix("telegram:").and_then(|id| id.parse::<i64>().ok()));
                let id = match pending {
                    Some(id) => id,
                    None => crate::create_telegram_channel(repo, Some(*api_id), &name).await?,
                };
                created = BackendConfig::Telegram { api_id: *api_id, target: id.to_string() };
                &created
            }
            _ => new_cfg,
        },
        _ => new_cfg,
    };

    let mut meta = open_meta(repo)?;
    let old_cfg = read_backend_config(&meta)?;
    let dest = describe(new_cfg)?;
    if describe(&old_cfg)? == dest {
        bail!("o repositório já usa esse destino");
    }
    meta.migration_begin(&dest)?;
    let pending = meta.migration_pending()?;
    let (mut done, total) = meta.migration_progress()?;
    let mut report = MigrateReport { total, ..Default::default() };
    let mut bytes = 0u64;
    progress(MigrateProgress { done, total, bytes });

    match (&old_cfg, new_cfg) {
        #[cfg(feature = "telegram")]
        (BackendConfig::Telegram { api_id, target }, BackendConfig::Telegram { target: new_target, .. }) => {
            use infinityfs_backends::TelegramTarget;
            report.forwarded = true;
            let mut src = crate::telegram_backend(repo, *api_id, target).await?;
            if !src.is_authorized().await? {
                return Err(crate::TelegramNotAuthorized.into());
            }
            src.resolve_target().await?;
            let dest_chat = src.resolve_chat(&TelegramTarget::parse(new_target)).await?;
            for batch in pending.chunks(100) {
                let refs: Vec<String> = batch.iter().map(|c| c.backend_ref.clone()).collect();
                let new_refs = src.forward_to(&dest_chat, &refs).await?;
                for (c, r) in batch.iter().zip(new_refs) {
                    let r = r.ok_or_else(|| {
                        anyhow!(
                            "o bloco {} não pôde ser encaminhado (a mensagem {} foi apagada?)",
                            &c.hash[..12],
                            c.backend_ref
                        )
                    })?;
                    meta.migration_record(&c.hash, &r)?;
                    done += 1;
                    bytes += c.stored_size;
                    report.copied += 1;
                    progress(MigrateProgress { done, total, bytes });
                }
            }
        }
        _ => {
            let src = build_backend(repo, &old_cfg, true).await?;
            let dst = build_backend(repo, new_cfg, true).await?;
            crate::probe_backend(new_cfg, dst.as_ref()).await?;
            for c in &pending {
                let blob = src.get(&c.backend_ref).await?;
                let size = blob.len() as u64;
                let r = dst.put(&c.remote_id, blob).await?;
                meta.migration_record(&c.hash, &r)?;
                done += 1;
                bytes += size;
                report.copied += 1;
                progress(MigrateProgress { done, total, bytes });
            }
        }
    }

    // Troca de destino (atômica no índice).
    let old_backup = backup_refs(&meta)?;
    let old_chunks = meta.migration_finish()?;
    write_backend_config(&meta, new_cfg)?;
    drop(meta);

    // Backup novo do índice no novo destino (o antigo continua lá até ser apagado).
    let engine = open_engine(repo, || Ok(pass.clone().unwrap_or_default())).await?;
    engine.backup_index(true).await?;
    drop(engine);

    if delete_old {
        let old = build_backend(repo, &old_cfg, true).await?;
        for r in old_chunks.iter().chain(&old_backup) {
            match old.delete(r).await {
                Ok(()) => report.deleted_old += 1,
                Err(_) => report.delete_failures += 1,
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{create_repo, summarize};
    use infinityfs_core::EngineOptions;

    #[tokio::test(flavor = "multi_thread")]
    async fn migrate_between_local_folders() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let pass = "senha de teste longa";
        let e = create_repo(&repo, &BackendConfig::Local { path: a.clone() }, Some(pass), EngineOptions {
            chunk_size: 1000,
            chunker: infinityfs_core::Chunker::Fixed,
            compression_level: None,
        })
        .await
        .unwrap();
        let data: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8).collect();
        e.put_bytes(&data, "/x.bin").await.unwrap();
        e.put_bytes(b"oi", "/y.txt").await.unwrap();
        e.backup_index(true).await.unwrap();
        drop(e);

        // Senha errada: nada é copiado.
        let new = BackendConfig::Local { path: b.clone() };
        assert!(migrate(&repo, &new, || Ok("errada".into()), false, |_| {}).await.is_err());
        assert!(pending_migration(&repo).unwrap().is_none());

        let seen = std::sync::Mutex::new(Vec::new());
        let r = migrate(&repo, &new, || Ok(pass.into()), true, |p| seen.lock().unwrap().push(p.done)).await.unwrap();
        assert_eq!(r.copied, r.total);
        assert!(r.total >= 6);
        assert_eq!(r.delete_failures, 0);
        assert_eq!(seen.lock().unwrap().last().copied(), Some(r.total));
        assert!(pending_migration(&repo).unwrap().is_none());

        // O repositório agora usa a pasta nova; a antiga ficou vazia.
        let s = summarize(&repo).unwrap();
        assert_eq!(s.location.as_deref().map(Path::new), Some(std::path::absolute(&b).unwrap().as_path()));
        assert!(s.last_backup.is_some());
        let left = walk(&a);
        assert!(left.is_empty(), "sobrou no destino antigo: {left:?}");
        let e = open_engine(&repo, || Ok(pass.into())).await.unwrap();
        assert_eq!(e.get_bytes("/x.bin").await.unwrap(), data);
        assert!(e.verify("/").await.unwrap().ok());

        // O backup no destino novo permite restaurar.
        let restored = dir.path().join("restored.db");
        let backend = infinityfs_backends::LocalBackend::new(&b).unwrap();
        infinityfs_core::restore_index(&backend, Some(pass), &restored).await.unwrap();

        // Migrar de novo para o mesmo destino é recusado.
        drop(e);
        assert!(migrate(&repo, &new, || Ok(pass.into()), false, |_| {}).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn interrupted_migration_resumes() {
        use infinityfs_core::StorageBackend;
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        let opts = EngineOptions { chunk_size: 1000, chunker: infinityfs_core::Chunker::Fixed, compression_level: None };
        let e = create_repo(&repo, &BackendConfig::Local { path: a.clone() }, None, opts).await.unwrap();
        let data: Vec<u8> = (0..4000u32).map(|i| (i % 253) as u8).collect();
        e.put_bytes(&data, "/x.bin").await.unwrap();
        drop(e);

        // Simula uma execução interrompida depois do primeiro bloco.
        let new = BackendConfig::Local { path: b.clone() };
        std::fs::create_dir_all(&b).unwrap();
        {
            let meta = open_meta(&repo).unwrap();
            meta.migration_begin(&describe(&new).unwrap()).unwrap();
            let first = meta.migration_pending().unwrap().remove(0);
            let src = infinityfs_backends::LocalBackend::new(&a).unwrap();
            let dst = infinityfs_backends::LocalBackend::new(&b).unwrap();
            let r = dst.put(&first.remote_id, src.get(&first.backend_ref).await.unwrap()).await.unwrap();
            meta.migration_record(&first.hash, &r).unwrap();
        }
        assert!(pending_migration(&repo).unwrap().is_some());

        let r = migrate(&repo, &new, || Ok(String::new()), false, |_| {}).await.unwrap();
        assert_eq!(r.copied, r.total - 1);
        let e = open_engine(&repo, || Ok(String::new())).await.unwrap();
        assert_eq!(e.get_bytes("/x.bin").await.unwrap(), data);
        // Sem `delete_old`, o destino antigo continua intacto.
        assert!(!walk(&a).is_empty());
    }

    fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if e.path().is_dir() {
                    out.extend(walk(&e.path()));
                } else {
                    out.push(e.path());
                }
            }
        }
        out
    }

    #[test]
    fn migrate_future_is_send() {
        fn send<T: Send>(_: T) {}
        let repo = std::path::PathBuf::from("x");
        send(migrate(&repo, &BackendConfig::Local { path: "y".into() }, || Ok(String::new()), false, |_| {}));
    }
}
