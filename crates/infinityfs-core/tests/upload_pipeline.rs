//! Testes sem rede. Cada put simula uma espera independente.
use async_trait::async_trait;
use infinityfs_core::{BackendRef, Chunker, Engine, EngineOptions, Error, MetadataStore, Result, StorageBackend};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Probe {
    objects: Mutex<HashMap<String, Vec<u8>>>,
    calls: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
    fail: AtomicUsize,
}

struct Delayed(Arc<Probe>, u64, bool);

#[async_trait]
impl StorageBackend for Delayed {
    fn name(&self) -> &str { "s3" }

    async fn put(&self, name: &str, data: Vec<u8>) -> Result<BackendRef> {
        let p = &self.0;
        let call = p.calls.fetch_add(1, SeqCst) + 1;
        let active = p.active.fetch_add(1, SeqCst) + 1;
        p.peak.fetch_max(active, SeqCst);
        let delay = if self.2 && call == 1 { self.1 * 5 } else { self.1 };
        tokio::time::sleep(Duration::from_millis(delay)).await;
        p.active.fetch_sub(1, SeqCst);
        if p.fail.load(SeqCst) == call {
            return Err(Error::Backend("falha simulada".into()));
        }
        p.objects.lock().unwrap().insert(name.to_owned(), data);
        Ok(name.to_owned())
    }

    async fn get(&self, reference: &BackendRef) -> Result<Vec<u8>> {
        Ok(self.0.objects.lock().unwrap()[reference].clone())
    }

    async fn delete(&self, reference: &BackendRef) -> Result<()> {
        self.0.objects.lock().unwrap().remove(reference);
        Ok(())
    }
}

fn setup(limit: usize, delay: u64, skew: bool, chunk_size: usize) -> (Engine, Arc<Probe>) {
    let probe = Arc::new(Probe::default());
    let opts = EngineOptions { chunk_size, chunker: Chunker::Fixed, compression_level: Some(1) };
    let backend = Box::new(Delayed(probe.clone(), delay, skew));
    let engine = Engine::init(MetadataStore::open_in_memory().unwrap(), backend, None, opts).unwrap();
    (engine.with_upload_parallel(limit), probe)
}

#[tokio::test]
async fn order_duplicates_and_partial_tail() {
    let (engine, p) = setup(3, 8, true, 4);
    let data = b"aaaabbbbaaaaccccdd";
    let (_, stats) = engine.put_bytes(data, "/a").await.unwrap();
    assert_eq!(engine.get_bytes("/a").await.unwrap(), data);
    assert_eq!((stats.chunks, stats.deduplicated), (5, 1));
    assert_eq!(p.calls.load(SeqCst), 4);
    assert!((2..=3).contains(&p.peak.load(SeqCst)));
    let (_, second) = engine.put_bytes(data, "/b").await.unwrap();
    assert_eq!((second.deduplicated, second.uploaded_bytes), (5, 0));
    engine.put_bytes(b"", "/empty").await.unwrap();
    assert!(engine.get_bytes("/empty").await.unwrap().is_empty());
}

#[tokio::test]
async fn concurrent_files_share_slots_and_objects() {
    let (engine, p) = setup(2, 5, false, 4);
    let data = b"aaaabbbbccccdddd";
    let (a, b) = tokio::join!(engine.put_bytes(data, "/a"), engine.put_bytes(data, "/b"));
    assert_eq!(a.unwrap().1.deduplicated + b.unwrap().1.deduplicated, 4);
    assert_eq!(p.calls.load(SeqCst), 4);
    assert!(p.peak.load(SeqCst) <= 2);
    assert_eq!(engine.get_bytes("/b").await.unwrap(), data);
}

#[tokio::test]
async fn failure_drains_workers_and_retry_reuses_successes() {
    let (engine, p) = setup(2, 10, false, 4);
    engine.put_bytes(b"old!", "/a").await.unwrap();
    p.fail.store(3, SeqCst);
    let data = b"aaaabbbbccccdddd";
    assert!(engine.put_bytes(data, "/a").await.is_err());
    assert_eq!(p.active.load(SeqCst), 0);
    assert_eq!(engine.get_bytes("/a").await.unwrap(), b"old!");
    let (_, stats) = engine.put_bytes(data, "/a").await.unwrap();
    assert!(stats.deduplicated >= 1);
    assert_eq!(p.calls.load(SeqCst), 6);
    assert_eq!(engine.get_bytes("/a").await.unwrap(), data);
}

#[tokio::test]
#[ignore = "benchmark com latência sintética"]
async fn benchmark_upload() {
    let chunk = 64 * 1024;
    let data: Vec<u8> = (0..32).flat_map(|i| std::iter::repeat_n(i, chunk)).collect();
    for limit in [1, 2, 4] {
        let mut times = Vec::new();
        for _ in 0..5 {
            let (engine, p) = setup(limit, 20, false, chunk);
            let start = Instant::now();
            let (_, stats) = engine.put_bytes(&data, "/test").await.unwrap();
            times.push(start.elapsed().as_millis());
            assert_eq!(stats.deduplicated, 0);
            assert_eq!(p.calls.load(SeqCst), 32);
            assert!(p.peak.load(SeqCst) <= limit);
            assert_eq!(engine.get_bytes("/test").await.unwrap(), data);
        }
        times.sort_unstable();
        println!("INFINITYFS_BENCH limit={limit} median_ms={} samples={times:?}", times[2]);
    }
}
