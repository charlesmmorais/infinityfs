//! Cache LRU em memória de blocos já decifrados.
//!
//! A unidade virtual lê arquivos em pedaços pequenos (64 KiB a 1 MiB),
//! mas cada bloco remoto tem dezenas de MiB. Sem cache, cada leitura
//! baixaria o bloco inteiro de novo.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

struct Entry {
    data: Arc<Vec<u8>>,
    last_used: u64,
}

struct Inner {
    entries: HashMap<String, Entry>,
    bytes: usize,
    tick: u64,
}

pub struct ChunkCache {
    capacity: usize,
    inner: Mutex<Inner>,
}

impl ChunkCache {
    /// `capacity` em bytes; 0 desativa o cache.
    pub fn new(capacity: usize) -> Self {
        Self { capacity, inner: Mutex::new(Inner { entries: HashMap::new(), bytes: 0, tick: 0 }) }
    }

    pub fn get(&self, hash: &str) -> Option<Arc<Vec<u8>>> {
        let mut inner = self.inner.lock().unwrap();
        inner.tick += 1;
        let tick = inner.tick;
        inner.entries.get_mut(hash).map(|e| {
            e.last_used = tick;
            Arc::clone(&e.data)
        })
    }

    /// Diz se o bloco está no cache, sem mexer na ordem LRU.
    pub fn contains(&self, hash: &str) -> bool {
        self.inner.lock().unwrap().entries.contains_key(hash)
    }

    pub fn insert(&self, hash: &str, data: Arc<Vec<u8>>) {
        if data.len() > self.capacity {
            return;
        }
        let mut inner = self.inner.lock().unwrap();
        inner.tick += 1;
        let tick = inner.tick;
        if let Some(old) = inner.entries.insert(hash.to_owned(), Entry { data: Arc::clone(&data), last_used: tick }) {
            inner.bytes -= old.data.len();
        }
        inner.bytes += data.len();
        // Poucos blocos cabem no cache (são grandes), então a busca linear pelo
        // menos usado é barata.
        while inner.bytes > self.capacity {
            let Some(victim) = inner.entries.iter().min_by_key(|(_, e)| e.last_used).map(|(k, _)| k.clone()) else {
                break;
            };
            if let Some(e) = inner.entries.remove(&victim) {
                inner.bytes -= e.data.len();
            }
        }
    }

    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used() {
        let c = ChunkCache::new(30);
        c.insert("a", Arc::new(vec![0; 10]));
        c.insert("b", Arc::new(vec![0; 10]));
        c.insert("c", Arc::new(vec![0; 10]));
        assert!(c.get("a").is_some()); // "a" passa a ser o mais recente
        c.insert("d", Arc::new(vec![0; 10]));
        assert!(c.get("b").is_none());
        assert!(c.get("a").is_some() && c.get("c").is_some() && c.get("d").is_some());
        c.insert("huge", Arc::new(vec![0; 31]));
        assert!(c.get("huge").is_none());
    }
}
