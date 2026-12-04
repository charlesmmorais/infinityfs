//! Atividade do motor, para monitores (interface gráfica, CLI).
//!
//! Guarda as transferências em andamento (envios por arquivo, downloads por
//! bloco), contadores acumulados e um registro curto de eventos. Tudo é
//! barato: contadores atômicos e mapas pequenos atrás de `Mutex`.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::metadata::now;

/// Quantos eventos o registro guarda.
const LOG_SIZE: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferKind {
    Upload,
    Download,
}

#[derive(Debug, Clone)]
pub struct Transfer {
    pub id: u64,
    pub kind: TransferKind,
    /// Caminho do arquivo (envios) ou descrição do bloco (downloads).
    pub label: String,
    /// Bytes totais (0 se desconhecido).
    pub total: u64,
    /// Bytes já processados.
    pub done: u64,
    /// Segundos desde a época Unix.
    pub started: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    /// Número sequencial (para a interface saber o que já mostrou).
    pub seq: u64,
    pub time: i64,
    pub level: LogLevel,
    pub message: String,
}

/// Contadores acumulados desde que o motor foi aberto.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    /// Bytes enviados ao backend (já comprimidos e cifrados).
    pub bytes_up: u64,
    /// Bytes baixados do backend.
    pub bytes_down: u64,
    pub chunks_up: u64,
    /// Blocos que não precisaram ser enviados (deduplicação).
    pub chunks_dedup: u64,
    pub chunks_down: u64,
    /// Leituras de bloco atendidas pelo cache em memória.
    pub hits_memory: u64,
    /// Leituras de bloco atendidas pelo cache em disco.
    pub hits_disk: u64,
}

#[derive(Debug, Clone)]
pub struct ActivitySnapshot {
    pub transfers: Vec<Transfer>,
    pub counters: Counters,
    /// Eventos com `seq` maior que o pedido.
    pub log: Vec<LogEntry>,
}

#[derive(Default)]
struct AtomicCounters {
    bytes_up: AtomicU64,
    bytes_down: AtomicU64,
    chunks_up: AtomicU64,
    chunks_dedup: AtomicU64,
    chunks_down: AtomicU64,
    hits_memory: AtomicU64,
    hits_disk: AtomicU64,
}

#[derive(Default)]
pub struct Activity {
    next_id: AtomicU64,
    next_seq: AtomicU64,
    transfers: Mutex<BTreeMap<u64, Transfer>>,
    log: Mutex<VecDeque<LogEntry>>,
    counters: AtomicCounters,
}

fn add(c: &AtomicU64, n: u64) {
    c.fetch_add(n, Ordering::Relaxed);
}

impl Activity {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Registra uma transferência; ela some quando o guard é descartado.
    pub fn start(self: &Arc<Self>, kind: TransferKind, label: impl Into<String>, total: u64) -> TransferGuard {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let t = Transfer { id, kind, label: label.into(), total, done: 0, started: now() };
        self.transfers.lock().unwrap().insert(id, t);
        TransferGuard { activity: Arc::clone(self), id }
    }

    pub fn log(&self, level: LogLevel, message: impl Into<String>) {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let mut log = self.log.lock().unwrap();
        if log.len() == LOG_SIZE {
            log.pop_front();
        }
        log.push_back(LogEntry { seq, time: now(), level, message: message.into() });
    }

    pub fn info(&self, message: impl Into<String>) {
        self.log(LogLevel::Info, message);
    }

    pub fn warn(&self, message: impl Into<String>) {
        self.log(LogLevel::Warning, message);
    }

    pub fn error(&self, message: impl Into<String>) {
        self.log(LogLevel::Error, message);
    }

    pub fn counters(&self) -> Counters {
        let c = &self.counters;
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        Counters {
            bytes_up: get(&c.bytes_up),
            bytes_down: get(&c.bytes_down),
            chunks_up: get(&c.chunks_up),
            chunks_dedup: get(&c.chunks_dedup),
            chunks_down: get(&c.chunks_down),
            hits_memory: get(&c.hits_memory),
            hits_disk: get(&c.hits_disk),
        }
    }

    /// Estado atual; `log_after` filtra eventos já vistos (0 = todos).
    pub fn snapshot(&self, log_after: u64) -> ActivitySnapshot {
        ActivitySnapshot {
            transfers: self.transfers.lock().unwrap().values().cloned().collect(),
            counters: self.counters(),
            log: self.log.lock().unwrap().iter().filter(|e| e.seq > log_after).cloned().collect(),
        }
    }

    pub(crate) fn uploaded_chunk(&self, stored: u64) {
        add(&self.counters.bytes_up, stored);
        add(&self.counters.chunks_up, 1);
    }

    pub(crate) fn deduplicated_chunk(&self) {
        add(&self.counters.chunks_dedup, 1);
    }

    pub(crate) fn downloaded_chunk(&self, stored: u64) {
        add(&self.counters.bytes_down, stored);
        add(&self.counters.chunks_down, 1);
    }

    pub(crate) fn memory_hit(&self) {
        add(&self.counters.hits_memory, 1);
    }

    pub(crate) fn disk_hit(&self) {
        add(&self.counters.hits_disk, 1);
    }
}

/// Transferência em andamento. Ao ser descartado, sai da lista.
pub struct TransferGuard {
    activity: Arc<Activity>,
    id: u64,
}

impl TransferGuard {
    pub fn advance(&self, bytes: u64) {
        if let Some(t) = self.activity.transfers.lock().unwrap().get_mut(&self.id) {
            t.done += bytes;
        }
    }

    pub fn set_total(&self, total: u64) {
        if let Some(t) = self.activity.transfers.lock().unwrap().get_mut(&self.id) {
            t.total = total;
        }
    }

    pub fn set_label(&self, label: impl Into<String>) {
        if let Some(t) = self.activity.transfers.lock().unwrap().get_mut(&self.id) {
            t.label = label.into();
        }
    }
}

impl Drop for TransferGuard {
    fn drop(&mut self) {
        self.activity.transfers.lock().unwrap().remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfers_and_log() {
        let a = Activity::new();
        let g = a.start(TransferKind::Upload, "/x", 100);
        g.advance(40);
        let s = a.snapshot(0);
        assert_eq!(s.transfers.len(), 1);
        assert_eq!(s.transfers[0].done, 40);
        drop(g);
        assert!(a.snapshot(0).transfers.is_empty());

        for i in 0..(LOG_SIZE + 5) {
            a.info(format!("evento {i}"));
        }
        let all = a.snapshot(0).log;
        assert_eq!(all.len(), LOG_SIZE);
        let last = all.last().unwrap().seq;
        assert!(a.snapshot(last).log.is_empty());
        assert_eq!(a.snapshot(last - 2).log.len(), 2);
    }
}
