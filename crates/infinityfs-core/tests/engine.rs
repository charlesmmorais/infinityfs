use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use infinityfs_core::{BackendRef, Chunker, Engine, EngineOptions, Error, MetadataStore, Result, StorageBackend, VersionPolicy};

/// Backend em memória, compartilhável para inspecionar/adulterar o conteúdo.
#[derive(Clone, Default)]
struct MemBackend {
    objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    puts: Arc<Mutex<u64>>,
    gets: Arc<Mutex<u64>>,
    /// Atraso artificial em `get`, em ms (simula a rede).
    get_delay_ms: Arc<Mutex<u64>>,
}

#[async_trait]
impl StorageBackend for MemBackend {
    fn name(&self) -> &str {
        "memory"
    }
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<BackendRef> {
        *self.puts.lock().unwrap() += 1;
        self.objects.lock().unwrap().insert(name.to_owned(), data);
        Ok(name.to_owned())
    }
    async fn get(&self, r: &BackendRef) -> Result<Vec<u8>> {
        *self.gets.lock().unwrap() += 1;
        let delay = *self.get_delay_ms.lock().unwrap();
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
        self.objects.lock().unwrap().get(r).cloned().ok_or_else(|| Error::Backend("ausente".into()))
    }
    async fn delete(&self, r: &BackendRef) -> Result<()> {
        self.objects.lock().unwrap().remove(r);
        Ok(())
    }
    async fn find_named(&self, name: &str) -> Result<Option<BackendRef>> {
        Ok(self.objects.lock().unwrap().contains_key(name).then(|| name.to_owned()))
    }
}

const PASS: &str = "correct horse battery staple";

fn opts(chunk: usize) -> EngineOptions {
    EngineOptions { chunk_size: chunk, chunker: Chunker::Fixed, compression_level: Some(3) }
}

fn pseudo_random(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

#[tokio::test]
async fn roundtrip_multi_chunk() {
    let be = MemBackend::default();
    let e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(1000)).unwrap();

    for (len, path) in [(0usize, "/empty"), (999, "/a"), (1000, "/b"), (1001, "/c"), (10_500, "/dir/d")] {
        let data = pseudo_random(len, len as u64 + 1);
        let (entry, st) = e.put_bytes(&data, path).await.unwrap();
        assert_eq!(entry.size, len as u64);
        assert_eq!(st.chunks, len.div_ceil(1000) as u64);
        assert_eq!(e.get_bytes(path).await.unwrap(), data, "{path}");
    }
    assert_eq!(e.list("/dir").unwrap().len(), 1);
    assert!(e.verify("/").await.unwrap().ok());
}

#[tokio::test]
async fn fastcdc_reuses_chunks_after_an_edit() {
    let be = MemBackend::default();
    let o = EngineOptions { chunk_size: 64 * 1024, chunker: Chunker::FastCdc, compression_level: None };
    let e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), o).unwrap();
    assert_eq!(e.chunker(), Chunker::FastCdc);

    let original = pseudo_random(2_000_000, 5);
    let (_, first) = e.put_bytes(&original, "/v1").await.unwrap();
    assert!(first.chunks > 20, "{} blocos", first.chunks);

    let mut edited = original.clone();
    edited.insert(0, b'#');
    edited.splice(900_000..900_010, *b"0123456789abcdef");
    let (_, second) = e.put_bytes(&edited, "/v2").await.unwrap();
    assert!(second.deduplicated + 4 >= second.chunks, "{second:?}");

    assert_eq!(e.get_bytes("/v1").await.unwrap(), original);
    assert_eq!(e.get_bytes("/v2").await.unwrap(), edited);
    // Leitura em posições arbitrárias com blocos de tamanhos diferentes.
    let file = e.stat("/v2").unwrap();
    let map = e.chunk_map(&file).unwrap();
    for offset in [0u64, 1, 65_535, 899_999, 1_999_000] {
        let mut buf = vec![0u8; 5000];
        let n = e.read_at(&map, offset, &mut buf).await.unwrap();
        let end = (offset as usize + 5000).min(edited.len());
        assert_eq!(&buf[..n], &edited[offset as usize..end], "offset {offset}");
    }
    assert!(e.verify("/").await.unwrap().ok());
}

#[tokio::test]
async fn chunker_is_remembered_and_old_repos_stay_fixed() {
    let dir = tempfile::tempdir().unwrap();
    let be = MemBackend::default();
    let db = dir.path().join("cdc.db");
    let o = EngineOptions { chunk_size: 4096, chunker: Chunker::FastCdc, compression_level: None };
    Engine::init(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), None, o).unwrap();
    let e = Engine::open(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), None).unwrap();
    assert_eq!(e.chunker(), Chunker::FastCdc);

    // Repositório de antes do FastCDC: sem a chave "chunker".
    let db = dir.path().join("old.db");
    Engine::init(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), None, opts(4096)).unwrap();
    MetadataStore::open(&db).unwrap().delete_meta("chunker").unwrap();
    let e = Engine::open(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), None).unwrap();
    assert_eq!(e.chunker(), Chunker::Fixed);
    let (_, st) = e.put_bytes(&pseudo_random(10_000, 2), "/x").await.unwrap();
    assert_eq!(st.chunks, 3);

    let small = EngineOptions { chunk_size: 512, chunker: Chunker::FastCdc, compression_level: None };
    assert!(Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be), None, small).is_err());
}

#[tokio::test]
async fn deduplicates_identical_chunks() {
    let be = MemBackend::default();
    let e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(100)).unwrap();
    let block = pseudo_random(100, 42);
    let data = [block.clone(), block.clone(), block.clone()].concat();

    let (_, st) = e.put_bytes(&data, "/x").await.unwrap();
    assert_eq!((st.chunks, st.deduplicated), (3, 2));
    let (_, st) = e.put_bytes(&data, "/copy").await.unwrap();
    assert_eq!(st.deduplicated, 3);
    assert_eq!(*be.puts.lock().unwrap(), 1);
    assert_eq!(e.get_bytes("/copy").await.unwrap(), data);
}

#[tokio::test]
async fn gc_removes_only_unreferenced() {
    let be = MemBackend::default();
    let e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), None, opts(100)).unwrap();
    let shared = pseudo_random(100, 1);
    let only_a = pseudo_random(100, 2);
    e.put_bytes(&[shared.clone(), only_a].concat(), "/a").await.unwrap();
    e.put_bytes(&shared, "/b").await.unwrap();
    assert_eq!(be.objects.lock().unwrap().len(), 2);

    e.delete("/a").unwrap();
    // "/a" continua recuperável (versão): nada sai do backend.
    assert_eq!(e.gc().await.unwrap().0, 0);
    assert_eq!(e.deleted_files("/").unwrap().len(), 1);
    // Sem versionamento, o bloco exclusivo de "/a" é apagado.
    e.set_version_policy(VersionPolicy { keep: 0, max_days: 0 }).unwrap();
    let (n, _) = e.gc().await.unwrap();
    assert_eq!(n, 1);
    assert_eq!(be.objects.lock().unwrap().len(), 1);
    assert_eq!(e.get_bytes("/b").await.unwrap(), shared);
}

#[tokio::test]
async fn overwrite_releases_old_chunks() {
    let be = MemBackend::default();
    let e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(100)).unwrap();
    let v1 = pseudo_random(300, 1);
    e.put_bytes(&v1, "/f").await.unwrap();
    let v2 = pseudo_random(150, 2);
    e.put_bytes(&v2, "/f").await.unwrap();
    assert_eq!(e.get_bytes("/f").await.unwrap(), v2);
    // A versão anterior continua legível e segura os blocos dela.
    let versions = e.versions("/f").unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(e.get_version_bytes(versions[0].id).await.unwrap(), v1);
    assert_eq!(e.gc().await.unwrap().0, 0);
    // Restaurar troca o conteúdo atual e guarda o v2 como versão.
    e.restore_version(versions[0].id, None).unwrap();
    assert_eq!(e.get_bytes("/f").await.unwrap(), v1);
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("v2.bin");
    let newest = e.versions("/f").unwrap()[0].id;
    e.get_version_file(newest, &out).await.unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), v2);
    // Apagadas as versões, os blocos que só elas usavam saem.
    for v in e.versions("/f").unwrap() {
        e.delete_version(v.id).unwrap();
    }
    assert_eq!(e.gc().await.unwrap().0, 2);
    assert_eq!(e.stats().unwrap().files, 1);
    assert_eq!(e.get_bytes("/f").await.unwrap(), v1);
}

#[tokio::test]
async fn backend_never_sees_plaintext_or_hashes() {
    let be = MemBackend::default();
    let e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(4096)).unwrap();
    let secret = b"TOP-SECRET-CONTENT ".repeat(50);
    e.put_bytes(&secret, "/s").await.unwrap();
    let plain_hash = infinityfs_core::codec::sha256_hex(&secret);
    for (name, blob) in be.objects.lock().unwrap().iter() {
        assert_ne!(name, &plain_hash);
        assert!(!blob.windows(10).any(|w| w == b"TOP-SECRET"));
    }
}

#[tokio::test]
async fn tampering_is_detected() {
    let be = MemBackend::default();
    let e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(100)).unwrap();
    e.put_bytes(&pseudo_random(250, 9), "/t").await.unwrap();
    if let Some(blob) = be.objects.lock().unwrap().values_mut().next() {
        let i = blob.len() / 2;
        blob[i] ^= 1;
    }
    assert!(matches!(e.get_bytes("/t").await, Err(Error::Integrity(_))));
    let r = e.verify("/").await.unwrap();
    assert_eq!(r.failures.len(), 1);
}

#[tokio::test]
async fn reopen_requires_correct_passphrase() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("index.db");
    let be = MemBackend::default();
    {
        let e = Engine::init(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), Some(PASS), opts(64)).unwrap();
        e.put_bytes(b"persisted across sessions", "/p").await.unwrap();
    }
    // Conferir a senha sem abrir (início automático da interface).
    let meta = MetadataStore::open(&db).unwrap();
    assert!(Engine::check_passphrase(&meta, PASS).is_ok());
    assert!(matches!(Engine::check_passphrase(&meta, "wrong"), Err(Error::WrongPassphrase)));
    drop(meta);
    assert!(matches!(
        Engine::open(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), Some("wrong")),
        Err(Error::WrongPassphrase)
    ));
    assert!(Engine::open(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), None).is_err());
    let e = Engine::open(MetadataStore::open(&db).unwrap(), Box::new(be), Some(PASS)).unwrap();
    assert_eq!(e.get_bytes("/p").await.unwrap(), b"persisted across sessions");
}

#[tokio::test]
async fn init_twice_fails_and_chunk_size_validated() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("index.db");
    Engine::init(MetadataStore::open(&db).unwrap(), Box::new(MemBackend::default()), None, opts(64)).unwrap();
    assert!(Engine::init(MetadataStore::open(&db).unwrap(), Box::new(MemBackend::default()), None, opts(64)).is_err());
    assert!(Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(MemBackend::default()), None, opts(0)).is_err());
}

// ---- backup do índice (v0.3) ---------------------------------------------------

mod backup {
    use super::*;
    use infinityfs_core::{restore_index, BackupOutcome};

    impl MemBackend {
        fn keys(&self) -> Vec<String> {
            self.objects.lock().unwrap().keys().cloned().collect()
        }
    }

    fn init_repo(dir: &std::path::Path, be: &MemBackend, chunk: usize) -> Engine {
        Engine::init(MetadataStore::open(&dir.join("index.db")).unwrap(), Box::new(be.clone()), Some(PASS), opts(chunk)).unwrap()
    }

    #[tokio::test]
    async fn backup_skips_when_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let be = MemBackend::default();
        let e = init_repo(dir.path(), &be, 4096);
        e.put_bytes(b"conteudo", "/a.txt").await.unwrap();
        assert!(matches!(e.backup_index(false).await.unwrap(), BackupOutcome::Uploaded(_)));
        assert!(matches!(e.backup_index(false).await.unwrap(), BackupOutcome::Unchanged));
        assert!(matches!(e.backup_index(true).await.unwrap(), BackupOutcome::Uploaded(_)));
        e.put_bytes(b"mais", "/b.txt").await.unwrap();
        assert!(matches!(e.backup_index(false).await.unwrap(), BackupOutcome::Uploaded(_)));
        assert_eq!(e.backup_status().unwrap().unwrap().snapshots.len(), 3);
    }

    #[tokio::test]
    async fn restore_rebuilds_everything() {
        let dir = tempfile::tempdir().unwrap();
        let be = MemBackend::default();
        let big = pseudo_random(10_000, 5);
        {
            let e = init_repo(dir.path(), &be, 1000); // índice em várias partes
            e.put_bytes(&big, "/docs/big.bin").await.unwrap();
            e.meta().mkdir("/vazia").unwrap();
            e.backup_index(false).await.unwrap();
        }
        // "Perde" o computador: só sobra o backend.
        let dest = dir.path().join("restored.db");
        assert!(matches!(restore_index(&be, Some("errada"), &dest).await, Err(Error::WrongPassphrase)));
        let out = restore_index(&be, Some(PASS), &dest).await.unwrap();
        assert!(out.skipped.is_empty());

        let e = Engine::open(MetadataStore::open(&dest).unwrap(), Box::new(be.clone()), Some(PASS)).unwrap();
        assert_eq!(e.get_bytes("/docs/big.bin").await.unwrap(), big);
        assert!(e.meta().lookup("/vazia").unwrap().unwrap().is_dir());
        assert!(e.verify("/").await.unwrap().ok());
        // O backup continua a mesma sequência: nada mudou desde o snapshot restaurado.
        assert!(matches!(e.backup_index(false).await.unwrap(), BackupOutcome::Unchanged));
    }

    #[tokio::test]
    async fn retention_deletes_old_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let be = MemBackend::default();
        let e = init_repo(dir.path(), &be, 4096);
        for i in 0..6u8 {
            e.put_bytes(&[i; 10], &format!("/f{i}")).await.unwrap();
            e.backup_index(false).await.unwrap();
        }
        let snaps = e.backup_status().unwrap().unwrap().snapshots;
        assert_eq!(snaps.len(), 3);
        // Cada snapshot tem várias partes; contamos os ids distintos que restaram.
        let mut ids: Vec<String> = be
            .keys()
            .into_iter()
            .filter_map(|k| k.strip_prefix("ifsindex").and_then(|r| r.rsplit_once('p')).map(|(id, _)| id.to_owned()))
            .collect();
        ids.sort();
        ids.dedup();
        let mut expected: Vec<String> = snaps.iter().map(|s| s.id.clone()).collect();
        expected.sort();
        assert_eq!(ids, expected, "partes de snapshots antigos deveriam ter sido apagadas");
    }

    #[tokio::test]
    async fn restore_falls_back_to_previous_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let be = MemBackend::default();
        let e = init_repo(dir.path(), &be, 4096);
        e.put_bytes(b"v1", "/a").await.unwrap();
        e.backup_index(false).await.unwrap();
        e.put_bytes(b"v2", "/b").await.unwrap();
        let BackupOutcome::Uploaded(latest) = e.backup_index(false).await.unwrap() else { panic!() };
        drop(e);
        // Corrompe o snapshot mais recente.
        be.objects.lock().unwrap().get_mut(&latest.parts[0]).unwrap()[10] ^= 0xff;

        let dest = dir.path().join("restored.db");
        let out = restore_index(&be, Some(PASS), &dest).await.unwrap();
        assert_eq!(out.skipped.len(), 1);
        let e = Engine::open(MetadataStore::open(&dest).unwrap(), Box::new(be), Some(PASS)).unwrap();
        assert_eq!(e.get_bytes("/a").await.unwrap(), b"v1");
        assert!(e.meta().get_file("/b").unwrap().is_none()); // só existia no snapshot corrompido
    }

    #[tokio::test]
    async fn gc_keeps_index_backups_and_missing_backup_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let be = MemBackend::default();
        assert!(matches!(restore_index(&be, Some(PASS), &dir.path().join("x.db")).await, Err(Error::NotFound(_))));

        let e = init_repo(dir.path(), &be, 4096);
        e.put_bytes(b"temp", "/t").await.unwrap();
        e.backup_index(false).await.unwrap();
        e.delete("/t").unwrap();
        e.gc().await.unwrap();
        let keys = be.keys();
        assert!(keys.iter().any(|k| k.starts_with("ifsindex")));
        assert!(keys.iter().any(|k| k == "ifsmanifest"));
    }

    #[tokio::test]
    async fn backend_sees_no_file_names() {
        let dir = tempfile::tempdir().unwrap();
        let be = MemBackend::default();
        let e = init_repo(dir.path(), &be, 4096);
        e.put_bytes(b"x", "/Relatorio-Secreto-2026.pdf").await.unwrap();
        e.backup_index(false).await.unwrap();
        for blob in be.objects.lock().unwrap().values() {
            assert!(!blob.windows(16).any(|w| w == b"Relatorio-Secret"));
        }
    }
}

mod caching {
    use super::*;
    use infinityfs_core::DiskCache;

    #[tokio::test]
    async fn disk_cache_survives_restart_and_stays_encrypted() {
        let be = MemBackend::default();
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("index.db");
        let secret = b"segredo-em-claro-que-nao-pode-ir-para-o-disco".repeat(40);
        {
            let e = Engine::init(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), Some(PASS), opts(500))
                .unwrap()
                .with_disk_cache(DiskCache::open(dir.path().join("cache"), 1 << 20).unwrap());
            e.put_bytes(&secret, "/s").await.unwrap();
            assert_eq!(e.get_bytes("/s").await.unwrap(), secret);
            assert_eq!(e.disk_cache().unwrap().len(), 4);
        }
        // Nada em claro nos arquivos do cache.
        for sub in std::fs::read_dir(dir.path().join("cache")).unwrap() {
            for f in std::fs::read_dir(sub.unwrap().path()).unwrap() {
                let bytes = std::fs::read(f.unwrap().path()).unwrap();
                assert!(!bytes.windows(16).any(|w| w == &secret[..16]));
            }
        }
        // Reabre sem cache em memória: o backend não é consultado.
        let gets_before = *be.gets.lock().unwrap();
        let e = Engine::open(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), Some(PASS))
            .unwrap()
            .with_cache_bytes(0)
            .with_disk_cache(DiskCache::open(dir.path().join("cache"), 1 << 20).unwrap());
        assert_eq!(e.get_bytes("/s").await.unwrap(), secret);
        assert_eq!(*be.gets.lock().unwrap(), gets_before);
    }

    #[tokio::test]
    async fn corrupted_disk_copy_is_refetched() {
        let be = MemBackend::default();
        let dir = tempfile::tempdir().unwrap();
        let e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(500))
            .unwrap()
            .with_cache_bytes(0)
            .with_disk_cache(DiskCache::open(dir.path(), 1 << 20).unwrap());
        let data = pseudo_random(400, 9);
        e.put_bytes(&data, "/f").await.unwrap();
        e.get_bytes("/f").await.unwrap();
        // Estraga a cópia local.
        for sub in std::fs::read_dir(dir.path()).unwrap() {
            for f in std::fs::read_dir(sub.unwrap().path()).unwrap() {
                let path = f.unwrap().path();
                let mut b = std::fs::read(&path).unwrap();
                let last = b.len() - 1;
                b[last] ^= 1;
                std::fs::write(&path, b).unwrap();
            }
        }
        let gets = *be.gets.lock().unwrap();
        assert_eq!(e.get_bytes("/f").await.unwrap(), data);
        assert_eq!(*be.gets.lock().unwrap(), gets + 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_reads_download_once() {
        let be = MemBackend::default();
        let e = Arc::new(
            Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), None, opts(1000)).unwrap(),
        );
        e.put_bytes(&pseudo_random(1000, 3), "/one").await.unwrap();
        *be.get_delay_ms.lock().unwrap() = 100;
        let map = Arc::new(e.chunk_map(&e.stat("/one").unwrap()).unwrap());
        let tasks: Vec<_> = (0..8)
            .map(|i| {
                let (e, map) = (Arc::clone(&e), Arc::clone(&map));
                tokio::spawn(async move {
                    let mut buf = [0u8; 10];
                    e.read_at(&map, i * 100, &mut buf).await.unwrap()
                })
            })
            .collect();
        for t in tasks {
            assert_eq!(t.await.unwrap(), 10);
        }
        assert_eq!(*be.gets.lock().unwrap(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn prefetch_loads_following_chunks() {
        let be = MemBackend::default();
        let e = Arc::new(
            Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), None, opts(100)).unwrap(),
        );
        let data = pseudo_random(1000, 4); // 10 blocos
        e.put_bytes(&data, "/v").await.unwrap();
        let map = Arc::new(e.chunk_map(&e.stat("/v").unwrap()).unwrap());
        let rt = tokio::runtime::Handle::current();
        assert_eq!(e.prefetch(&rt, &map, 150, 3), 3); // blocos 2, 3 e 4
        for _ in 0..100 {
            if *be.gets.lock().unwrap() == 3 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let id = e.stat("/v").unwrap().id;
        let chunks = e.meta().file_chunks(id).unwrap();
        let cached: Vec<bool> = chunks.iter().map(|c| e.is_cached(&c.hash)).collect();
        assert_eq!(cached, [false, false, true, true, true, false, false, false, false, false]);
        // Já em cache: nada novo a agendar; o fim do arquivo limita a janela.
        assert_eq!(e.prefetch(&rt, &map, 150, 3), 0);
        assert_eq!(e.prefetch(&rt, &map, 850, 5), 1);
        // Ler os blocos pré-buscados não vai ao backend.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let gets = *be.gets.lock().unwrap();
        let mut buf = vec![0u8; 300];
        e.read_at(&map, 200, &mut buf).await.unwrap();
        assert_eq!(buf, data[200..500]);
        assert_eq!(*be.gets.lock().unwrap(), gets);
    }
}
