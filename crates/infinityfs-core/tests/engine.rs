use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use infinityfs_core::{BackendRef, Engine, EngineOptions, Error, MetadataStore, Result, StorageBackend};

/// Backend em memória, compartilhável para inspecionar/adulterar o conteúdo.
#[derive(Clone, Default)]
struct MemBackend {
    objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    puts: Arc<Mutex<u64>>,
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
        self.objects.lock().unwrap().get(r).cloned().ok_or_else(|| Error::Backend("ausente".into()))
    }
    async fn delete(&self, r: &BackendRef) -> Result<()> {
        self.objects.lock().unwrap().remove(r);
        Ok(())
    }
}

const PASS: &str = "correct horse battery staple";

fn opts(chunk: usize) -> EngineOptions {
    EngineOptions { chunk_size: chunk, compression_level: Some(3) }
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
    let mut e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(1000)).unwrap();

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
async fn deduplicates_identical_chunks() {
    let be = MemBackend::default();
    let mut e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(100)).unwrap();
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
    let mut e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), None, opts(100)).unwrap();
    let shared = pseudo_random(100, 1);
    let only_a = pseudo_random(100, 2);
    e.put_bytes(&[shared.clone(), only_a].concat(), "/a").await.unwrap();
    e.put_bytes(&shared, "/b").await.unwrap();
    assert_eq!(be.objects.lock().unwrap().len(), 2);

    e.delete("/a").unwrap();
    let (n, _) = e.gc().await.unwrap();
    assert_eq!(n, 1);
    assert_eq!(be.objects.lock().unwrap().len(), 1);
    assert_eq!(e.get_bytes("/b").await.unwrap(), shared);
}

#[tokio::test]
async fn overwrite_releases_old_chunks() {
    let be = MemBackend::default();
    let mut e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(100)).unwrap();
    e.put_bytes(&pseudo_random(300, 1), "/f").await.unwrap();
    let v2 = pseudo_random(150, 2);
    e.put_bytes(&v2, "/f").await.unwrap();
    assert_eq!(e.get_bytes("/f").await.unwrap(), v2);
    assert_eq!(e.gc().await.unwrap().0, 3);
    assert_eq!(e.stats().unwrap().files, 1);
}

#[tokio::test]
async fn backend_never_sees_plaintext_or_hashes() {
    let be = MemBackend::default();
    let mut e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(4096)).unwrap();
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
    let mut e = Engine::init(MetadataStore::open_in_memory().unwrap(), Box::new(be.clone()), Some(PASS), opts(100)).unwrap();
    e.put_bytes(&pseudo_random(250, 9), "/t").await.unwrap();
    for blob in be.objects.lock().unwrap().values_mut() {
        let i = blob.len() / 2;
        blob[i] ^= 1;
        break;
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
        let mut e = Engine::init(MetadataStore::open(&db).unwrap(), Box::new(be.clone()), Some(PASS), opts(64)).unwrap();
        e.put_bytes(b"persisted across sessions", "/p").await.unwrap();
    }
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
