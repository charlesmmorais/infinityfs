//! Cache em disco de blocos, como vieram do backend (cifrados).
//!
//! É o segundo nível depois do [`ChunkCache`](crate::cache::ChunkCache) em
//! memória: maior (GiB), sobrevive a reinícios e evita baixar de novo do
//! backend. Como guarda os blocos **ainda cifrados**, o disco local nunca
//! recebe conteúdo em claro por causa do cache — o preço é decifrar a cada
//! acerto, o que é muito mais barato que a rede.
//!
//! A ordem LRU é mantida em memória e persistida pela data de modificação dos
//! arquivos (atualizada a cada acerto), para sobreviver a reinícios.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::Result;

struct Entry {
    size: u64,
    tick: u64,
}

struct State {
    entries: HashMap<String, Entry>,
    total: u64,
    tick: u64,
}

pub struct DiskCache {
    dir: PathBuf,
    capacity: u64,
    state: Mutex<State>,
}

/// Nomes de blocos são hex; qualquer outra coisa é recusada (evita sair da pasta).
fn valid(name: &str) -> bool {
    name.len() >= 3 && name.len() <= 128 && name.bytes().all(|b| b.is_ascii_alphanumeric())
}

impl DiskCache {
    /// Abre (ou cria) o cache em `dir`, limitado a `capacity` bytes.
    pub fn open(dir: impl Into<PathBuf>, capacity: u64) -> Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        let mut found: Vec<(String, u64, SystemTime)> = Vec::new();
        for sub in std::fs::read_dir(&dir)? {
            let sub = sub?;
            if !sub.file_type()?.is_dir() {
                continue;
            }
            for f in std::fs::read_dir(sub.path())? {
                let f = f?;
                let name = f.file_name().to_string_lossy().into_owned();
                let meta = f.metadata()?;
                if !meta.is_file() {
                    continue;
                }
                if !valid(&name) {
                    // Restos de escrita interrompida (".tmp") ou lixo.
                    let _ = std::fs::remove_file(f.path());
                    continue;
                }
                found.push((name, meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
            }
        }
        found.sort_by_key(|(_, _, m)| *m);
        let mut state = State { entries: HashMap::new(), total: 0, tick: 0 };
        for (name, size, _) in found {
            state.tick += 1;
            state.total += size;
            state.entries.insert(name, Entry { size, tick: state.tick });
        }
        let cache = Self { dir, capacity, state: Mutex::new(state) };
        cache.evict(&mut cache.state.lock().unwrap());
        Ok(cache)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(&name[..2]).join(name)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Bytes ocupados no disco.
    pub fn used(&self) -> u64 {
        self.state.lock().unwrap().total
    }

    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.state.lock().unwrap().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains(&self, name: &str) -> bool {
        self.state.lock().unwrap().entries.contains_key(name)
    }

    /// Lê um bloco do cache, se existir.
    pub async fn get(&self, name: &str) -> Option<Vec<u8>> {
        if !valid(name) || !self.contains(name) {
            return None;
        }
        let path = self.path(name);
        match tokio::fs::read(&path).await {
            Ok(data) => {
                {
                    let mut st = self.state.lock().unwrap();
                    st.tick += 1;
                    let tick = st.tick;
                    if let Some(e) = st.entries.get_mut(name) {
                        e.tick = tick;
                    }
                }
                // Persiste a ordem LRU para o próximo início (falha aqui não importa).
                if let Ok(f) = std::fs::File::options().write(true).open(&path) {
                    let _ = f.set_modified(SystemTime::now());
                }
                Some(data)
            }
            Err(_) => {
                // Arquivo sumiu por fora: esquece a entrada.
                let mut st = self.state.lock().unwrap();
                if let Some(e) = st.entries.remove(name) {
                    st.total -= e.size;
                }
                None
            }
        }
    }

    /// Guarda um bloco. Erros de E/S são ignorados: o cache é só otimização.
    pub async fn put(&self, name: &str, data: &[u8]) {
        if !valid(name) || data.len() as u64 > self.capacity || self.contains(name) {
            return;
        }
        let path = self.path(name);
        let tmp = path.with_extension("tmp");
        let ok = async {
            tokio::fs::create_dir_all(path.parent().unwrap()).await?;
            tokio::fs::write(&tmp, data).await?;
            tokio::fs::rename(&tmp, &path).await
        }
        .await
        .is_ok();
        if !ok {
            let _ = tokio::fs::remove_file(&tmp).await;
            return;
        }
        let mut st = self.state.lock().unwrap();
        st.tick += 1;
        let tick = st.tick;
        if let Some(old) = st.entries.insert(name.to_owned(), Entry { size: data.len() as u64, tick }) {
            st.total -= old.size;
        }
        st.total += data.len() as u64;
        self.evict(&mut st);
    }

    /// Remove os menos usados até caber na capacidade.
    fn evict(&self, st: &mut State) {
        if st.total <= self.capacity {
            return;
        }
        let mut order: Vec<(u64, String)> = st.entries.iter().map(|(k, e)| (e.tick, k.clone())).collect();
        order.sort();
        for (_, name) in order {
            if st.total <= self.capacity {
                break;
            }
            if let Some(e) = st.entries.remove(&name) {
                st.total -= e.size;
                let _ = std::fs::remove_file(self.path(&name));
            }
        }
    }

    /// Remove um bloco (ex.: conteúdo inválido ou apagado pelo `gc`).
    pub fn remove(&self, name: &str) {
        let mut st = self.state.lock().unwrap();
        if let Some(e) = st.entries.remove(name) {
            st.total -= e.size;
            let _ = std::fs::remove_file(self.path(name));
        }
    }

    /// Esvazia o cache.
    pub fn clear(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        for name in st.entries.keys() {
            let _ = std::fs::remove_file(self.path(name));
        }
        st.entries.clear();
        st.total = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lru_eviction_and_persistence() {
        let dir = tempfile::tempdir().unwrap();
        {
            let c = DiskCache::open(dir.path(), 30).unwrap();
            c.put("aaa1", &[1; 10]).await;
            c.put("bbb2", &[2; 10]).await;
            c.put("ccc3", &[3; 10]).await;
            assert_eq!(c.get("aaa1").await.unwrap(), vec![1; 10]); // "aaa1" vira o mais recente
            c.put("ddd4", &[4; 10]).await; // expulsa "bbb2"
            assert!(c.get("bbb2").await.is_none());
            assert_eq!(c.used(), 30);
            c.put("huge", &[0; 31]).await; // maior que o cache: ignorado
            assert!(!c.contains("huge"));
        }
        // Reabrindo: as entradas continuam lá.
        let c = DiskCache::open(dir.path(), 30).unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(c.get("ddd4").await.unwrap(), vec![4; 10]);
        // Reabrir com capacidade menor expulsa os mais antigos.
        drop(c);
        let c = DiskCache::open(dir.path(), 10).unwrap();
        assert_eq!(c.len(), 1);
        assert!(c.contains("ddd4"));
    }

    #[tokio::test]
    async fn rejects_bad_names() {
        let dir = tempfile::tempdir().unwrap();
        let c = DiskCache::open(dir.path(), 100).unwrap();
        c.put("../x", b"no").await;
        c.put("a/bc", b"no").await;
        assert!(c.is_empty());
        assert!(c.get("../x").await.is_none());
    }
}
