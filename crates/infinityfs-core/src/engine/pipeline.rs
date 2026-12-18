//! Leitura e hash em ordem. Codificação e envio independentes do leitor.
use super::*;
use crate::activity::TransferGuard;
use crate::chunker::Splitter;
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinSet;

pub(super) fn configured_limit() -> usize {
    std::env::var("INFINITYFS_UPLOAD_PARALLEL").ok().and_then(|v| v.parse().ok()).unwrap_or(0)
}

pub(super) struct Pipeline {
    pub(super) limit: usize,
    slots: Arc<Semaphore>,
    // Serializa inclusive dois arquivos que tentam criar o mesmo objeto local.
    stripes: Vec<Arc<AsyncMutex<()>>>,
}

impl Pipeline {
    pub(super) fn new(name: &str, chunk: usize, requested: usize) -> Self {
        let default = match name {
            "s3" | "webdav" => 4,
            "local" => 2,
            _ => 1,
        };
        let cap = if name == "telegram" { 1 } else { 8 };
        let requested = if requested == 0 { default } else { requested };
        // Orçamento das cópias de entrada, sem contar buffers do codec e do leitor.
        let limit = requested.min(cap).min((128 * 1024 * 1024 / chunk).max(1));
        Self {
            limit,
            slots: Arc::new(Semaphore::new(limit)),
            stripes: (0..256).map(|_| Arc::new(AsyncMutex::new(()))).collect(),
        }
    }
}

struct Done {
    size: u64,
    stored: Option<u64>,
    latency: Duration,
}

struct Window {
    width: usize,
    limit: usize,
    baseline: Option<Duration>,
    successes: usize,
}

impl Window {
    fn observe(&mut self, latency: Duration) {
        let avg = self.baseline.unwrap_or(latency);
        if latency > avg * 2 && latency > Duration::from_millis(10) {
            self.width = (self.width / 2).max(1);
            self.successes = 0;
        } else {
            self.successes += 1;
            if self.successes >= self.width {
                self.width = (self.width + 1).min(self.limit);
                self.successes = 0;
            }
        }
        self.baseline = Some((avg * 3 + latency) / 4);
    }
}

fn task_error(e: tokio::task::JoinError) -> Error {
    Error::Backend(format!("tarefa de envio interrompida: {e}"))
}

impl Engine {
    pub(super) async fn run_pipeline<R: AsyncRead + Unpin>(
        &self, reader: &mut R, label: &str, total: u64,
    ) -> Result<Upload> {
        let progress = self.activity.start(TransferKind::Upload, label, total);
        let mut file_hash = Sha256::new();
        let mut hashes = Vec::new();
        let mut size = 0;
        let mut stats = PutStats::default();
        let mut splitter = Splitter::new(self.chunker, self.chunk_size);
        let limit = self.pipeline.limit;
        let mut window = Window { width: limit.min(2), limit, baseline: None, successes: 0 };
        let mut jobs = JoinSet::new();

        // Em caso de erro, pare de admitir blocos e aguarde os já iniciados.
        // Os objetos concluídos ficam indexados para reaproveitamento ou gc.
        let result: Result<()> = async {
            loop {
                while jobs.len() >= window.width || (!jobs.is_empty() && self.pipeline.slots.available_permits() == 0) {
                    self.finish_one(&mut jobs, &progress, &mut stats, &mut window).await?;
                }
                let next = splitter.next(reader);
                tokio::pin!(next);
                let chunk = loop {
                    tokio::select! {
                        biased;
                        result = jobs.join_next(), if !jobs.is_empty() => {
                            self.record(result.unwrap().map_err(task_error)??, &progress, &mut stats, &mut window);
                        }
                        read = &mut next => break read?,
                    }
                };
                let Some(chunk) = chunk else { break };
                file_hash.update(chunk);
                let hash = sha256_hex(chunk);
                size += chunk.len() as u64;
                stats.chunks += 1;
                hashes.push(hash.clone());
                if self.meta().get_chunk(&hash)?.is_some() {
                    stats.deduplicated += 1;
                    self.activity.deduplicated_chunk();
                    progress.advance(chunk.len() as u64);
                    continue;
                }
                while jobs.len() >= window.width {
                    self.finish_one(&mut jobs, &progress, &mut stats, &mut window).await?;
                }
                let permit = self.pipeline.slots.clone().acquire_owned().await.expect("semáforo privado");
                let stripe = usize::from_str_radix(&hash[..2], 16).expect("SHA-256 hexadecimal");
                let lock = self.pipeline.stripes[stripe].clone();
                let codec = self.codec.clone();
                let backend = self.backend.clone();
                let meta = self.meta.clone();
                let data = chunk.to_vec();
                jobs.spawn(async move {
                    let _guard = lock.lock().await;
                    let size = data.len() as u64;
                    let db = || meta.lock().unwrap_or_else(|e| e.into_inner());
                    if db().get_chunk(&hash)?.is_some() {
                        return Ok(Done { size, stored: None, latency: Duration::ZERO });
                    }
                    let id = codec.chunk_id(&hash);
                    let name = id.clone();
                    // A tarefa bloqueante pode sobreviver ao cancelamento do leitor.
                    // Mantenha a vaga até ela liberar a cópia de entrada.
                    let (_permit, blob) = tokio::task::spawn_blocking(move || (permit, codec.encode(&data, &name)))
                        .await.map_err(task_error)?;
                    let blob = blob?;
                    let stored = blob.len() as u64;
                    let start = Instant::now();
                    let reference = backend.put(&id, blob).await?;
                    let latency = start.elapsed();
                    let inserted = db().add_chunk(&hash, &id, &reference, size, stored)?;
                    if !inserted && reference != id {
                        let _ = backend.delete(&reference).await;
                    }
                    Ok(Done { size, stored: inserted.then_some(stored), latency })
                });
            }
            Ok(())
        }.await;
        let mut error = result.err();
        while !jobs.is_empty() {
            if let Err(e) = self.finish_one(&mut jobs, &progress, &mut stats, &mut window).await {
                error.get_or_insert(e);
            }
        }
        if let Some(e) = error {
            return Err(e);
        }
        Ok(Upload { size, sha256: hex::encode(file_hash.finalize()), chunk_hashes: hashes, stats })
    }

    async fn finish_one(
        &self, jobs: &mut JoinSet<Result<Done>>, progress: &TransferGuard, stats: &mut PutStats, window: &mut Window,
    ) -> Result<()> {
        let done = jobs.join_next().await.expect("fila não vazia").map_err(task_error)??;
        self.record(done, progress, stats, window);
        Ok(())
    }

    fn record(&self, done: Done, progress: &TransferGuard, stats: &mut PutStats, window: &mut Window) {
        if let Some(bytes) = done.stored {
            stats.uploaded_bytes += bytes;
            self.activity.uploaded_chunk(bytes);
            window.observe(done.latency);
        } else {
            stats.deduplicated += 1;
            self.activity.deduplicated_chunk();
        }
        progress.advance(done.size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_recovers_after_a_latency_spike() {
        let mut w = Window { width: 2, limit: 4, baseline: None, successes: 0 };
        for _ in 0..10 {
            w.observe(Duration::from_millis(20));
        }
        assert_eq!(w.width, 4);
        w.observe(Duration::from_millis(90));
        assert_eq!(w.width, 2);
        for _ in 0..5 {
            w.observe(Duration::from_millis(20));
        }
        assert_eq!(w.width, 4);
    }

    #[test]
    fn profiles_and_input_budget() {
        let mib = 1024 * 1024;
        assert_eq!(Pipeline::new("telegram", mib, 8).limit, 1);
        assert_eq!(Pipeline::new("webdav", 32 * mib, 0).limit, 4);
        assert_eq!(Pipeline::new("local", mib, 0).limit, 2);
        assert_eq!(Pipeline::new("s3", 64 * mib, 8).limit, 2);
        assert_eq!(Pipeline::new("s3", 256 * mib, 8).limit, 1);
    }
}
