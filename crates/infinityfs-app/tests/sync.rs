//! Sincronização de pastas contra um repositório com backend local.

use std::path::Path;

use infinityfs_app::sync::{sync, SyncAction, SyncMode, SyncOptions, SyncReport};
use infinityfs_app::{create_repo, BackendConfig};
use infinityfs_core::{Engine, EngineOptions};

async fn repo(dir: &Path) -> Engine {
    create_repo(
        &dir.join("repo"),
        &BackendConfig::Local { path: dir.join("blocks") },
        None,
        EngineOptions { chunk_size: 64, chunker: infinityfs_core::Chunker::Fixed, compression_level: None },
    )
    .await
    .unwrap()
}

async fn run(e: &Engine, dir: &Path, local: &Path, mode: SyncMode, delete: bool, dry_run: bool) -> SyncReport {
    let r = sync(e, &dir.join("repo"), local, "/Docs", SyncOptions { mode, delete, dry_run }, |_| {}).await.unwrap();
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    r
}

fn write(p: &Path, data: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

fn kinds(r: &SyncReport) -> Vec<String> {
    let mut v: Vec<String> = r.actions.iter().map(|a| a.describe()).collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn two_way() {
    let dir = tempfile::tempdir().unwrap();
    let e = repo(dir.path()).await;
    let a = dir.path().join("a");
    write(&a.join("um.txt"), "um");
    write(&a.join("sub/dois.txt"), "dois dois dois");
    std::fs::create_dir_all(a.join("vazia")).unwrap();
    e.put_bytes(b"remoto", "/Docs/tres.txt").await.unwrap();

    // Simulação não muda nada.
    let r = run(&e, dir.path(), &a, SyncMode::TwoWay, false, true).await;
    assert_eq!(kinds(&r), ["baixar tres.txt", "enviar sub/dois.txt", "enviar um.txt"]);
    assert!(!a.join("tres.txt").exists());
    assert!(e.list("/Docs/um.txt").unwrap().is_empty());

    let r = run(&e, dir.path(), &a, SyncMode::TwoWay, false, false).await;
    assert_eq!(r.actions.len(), 3);
    assert_eq!(std::fs::read_to_string(a.join("tres.txt")).unwrap(), "remoto");
    assert_eq!(e.get_bytes("/Docs/sub/dois.txt").await.unwrap(), b"dois dois dois");
    assert!(e.meta().lookup("/Docs/vazia").unwrap().is_some());

    // Nada mudou: nada a fazer.
    let r = run(&e, dir.path(), &a, SyncMode::TwoWay, false, false).await;
    assert!(r.actions.is_empty());
    assert_eq!(r.unchanged, 3);

    // Mudança local, mudança remota, exclusões dos dois lados.
    write(&a.join("um.txt"), "um, editado aqui");
    e.put_bytes(b"remoto v2", "/Docs/tres.txt").await.unwrap();
    std::fs::remove_file(a.join("sub/dois.txt")).unwrap();
    write(&a.join("novo.txt"), "novo");
    let r = run(&e, dir.path(), &a, SyncMode::TwoWay, false, false).await;
    assert_eq!(kinds(&r), ["apagar no repositório sub/dois.txt", "baixar tres.txt", "enviar novo.txt", "enviar um.txt"]);
    assert_eq!(e.get_bytes("/Docs/um.txt").await.unwrap(), b"um, editado aqui");
    assert_eq!(std::fs::read_to_string(a.join("tres.txt")).unwrap(), "remoto v2");
    // O arquivo apagado pela sincronização continua recuperável no repositório.
    assert_eq!(e.deleted_files("/Docs").unwrap()[0].path, "/Docs/sub/dois.txt");

    e.delete("/Docs/novo.txt").unwrap();
    let r = run(&e, dir.path(), &a, SyncMode::TwoWay, false, false).await;
    assert_eq!(kinds(&r), ["apagar localmente novo.txt"]);
    assert!(!a.join("novo.txt").exists());

    // Conflito: os dois lados mudaram o mesmo arquivo. Nada se perde.
    write(&a.join("um.txt"), "versão local");
    e.put_bytes(b"versao remota", "/Docs/um.txt").await.unwrap();
    let r = run(&e, dir.path(), &a, SyncMode::TwoWay, false, false).await;
    let SyncAction::Conflict { kept_as, .. } = &r.actions[0] else { panic!("{:?}", r.actions) };
    assert!(kept_as.starts_with("um (conflito "), "{kept_as}");
    assert_eq!(std::fs::read_to_string(a.join("um.txt")).unwrap(), "versao remota");
    assert_eq!(std::fs::read_to_string(a.join(kept_as)).unwrap(), "versão local");
    assert_eq!(e.get_bytes(&format!("/Docs/{kept_as}")).await.unwrap(), "versão local".as_bytes());
    assert!(run(&e, dir.path(), &a, SyncMode::TwoWay, false, false).await.actions.is_empty());

    // Excluído localmente mas alterado no repositório: a alteração vence.
    std::fs::remove_file(a.join("tres.txt")).unwrap();
    e.put_bytes(b"remoto v3", "/Docs/tres.txt").await.unwrap();
    let r = run(&e, dir.path(), &a, SyncMode::TwoWay, false, false).await;
    assert_eq!(kinds(&r), ["baixar tres.txt"]);

    // Uma segunda pasta local sincroniza com a mesma pasta do repositório.
    let b = dir.path().join("b");
    std::fs::create_dir_all(&b).unwrap();
    run(&e, dir.path(), &b, SyncMode::TwoWay, false, false).await;
    assert_eq!(std::fs::read_to_string(b.join("tres.txt")).unwrap(), "remoto v3");
    assert!(b.join("vazia").is_dir());
}

#[tokio::test(flavor = "multi_thread")]
async fn push_and_pull_mirrors() {
    let dir = tempfile::tempdir().unwrap();
    let e = repo(dir.path()).await;
    let src = dir.path().join("src");
    write(&src.join("a.txt"), "a");
    write(&src.join("b.txt"), "b");
    e.put_bytes(b"so no repo", "/Docs/extra.txt").await.unwrap();

    // Push sem --delete não mexe no que só existe no repositório.
    let r = run(&e, dir.path(), &src, SyncMode::Push, false, false).await;
    assert_eq!(kinds(&r), ["enviar a.txt", "enviar b.txt"]);
    assert_eq!(e.list("/Docs").unwrap().len(), 3);
    // Com --delete, espelha.
    let r = run(&e, dir.path(), &src, SyncMode::Push, true, false).await;
    assert_eq!(kinds(&r), ["apagar no repositório extra.txt"]);

    // Pull para uma pasta nova.
    let dst = dir.path().join("dst");
    let r = run(&e, dir.path(), &dst, SyncMode::Pull, false, false).await;
    assert_eq!(r.actions.len(), 2);
    write(&dst.join("local.txt"), "x");
    write(&dst.join("a.txt"), "alterado localmente");
    let r = run(&e, dir.path(), &dst, SyncMode::Pull, false, false).await;
    assert_eq!(kinds(&r), ["baixar a.txt"]);
    assert_eq!(std::fs::read_to_string(dst.join("a.txt")).unwrap(), "a");
    assert!(dst.join("local.txt").exists());
    let r = run(&e, dir.path(), &dst, SyncMode::Pull, true, false).await;
    assert_eq!(kinds(&r), ["apagar localmente local.txt"]);
}
