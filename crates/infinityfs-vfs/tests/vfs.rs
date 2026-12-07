//! Testes da camada portátil. As operações rodam numa thread comum (como as
//! threads do WinFsp), e o motor/enviador num runtime Tokio separado.

use std::sync::Arc;
use std::time::Duration;

use infinityfs_backends::LocalBackend;
use infinityfs_core::{Engine, EngineOptions, Error, MetadataStore};
use infinityfs_vfs::{Vfs, DEFAULT_CAPACITY};
use tempfile::TempDir;
use tokio::runtime::Runtime;

struct Fixture {
    _dir: TempDir,
    rt: Runtime,
    vfs: Arc<Vfs>,
    root: std::path::PathBuf,
}

const PASS: &str = "senha de teste suficientemente longa";

fn engine(root: &std::path::Path, init: bool) -> Arc<Engine> {
    let meta = MetadataStore::open(&root.join("index.db")).unwrap();
    let backend = Box::new(LocalBackend::new(root.join("blocks")).unwrap());
    let e = if init {
        Engine::init(meta, backend, Some(PASS), EngineOptions { chunk_size: 100, chunker: infinityfs_core::Chunker::Fixed, compression_level: Some(1) }).unwrap()
    } else {
        Engine::open(meta, backend, Some(PASS)).unwrap()
    };
    Arc::new(e)
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let rt = Runtime::new().unwrap();
    let vfs = Vfs::new(engine(&root, true), rt.handle().clone(), root.join("staging"), DEFAULT_CAPACITY).unwrap();
    Fixture { _dir: dir, rt, vfs, root }
}

impl Fixture {
    fn settle(&self) {
        assert!(self.vfs.wait_idle(Duration::from_secs(20)), "envios não terminaram");
    }

    fn stored(&self, path: &str) -> Vec<u8> {
        self.rt.block_on(self.vfs.engine().get_bytes(path)).unwrap()
    }

    fn read_all(&self, path: &str) -> Vec<u8> {
        let h = self.vfs.open(path).unwrap();
        let size = self.vfs.attr(&h).unwrap().size as usize;
        let mut buf = vec![0u8; size];
        let n = self.vfs.read(&h, 0, &mut buf).unwrap();
        self.vfs.close(h).unwrap();
        assert_eq!(n, size);
        buf
    }

    fn write_new(&self, path: &str, data: &[u8]) {
        let h = self.vfs.create_file(path).unwrap();
        // Escreve em pedaços, como o Windows faz.
        for (i, part) in data.chunks(37).enumerate() {
            self.vfs.write(&h, (i * 37) as u64, part, false).unwrap();
        }
        self.vfs.close(h).unwrap();
    }

    fn names(&self, dir: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .vfs
            .list(dir)
            .unwrap()
            .into_iter()
            .map(|(n, a)| if a.is_dir { format!("{n}/") } else { n })
            .collect();
        v.sort();
        v
    }
}

fn data(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

#[test]
fn write_close_upload_and_read_back() {
    let f = fixture();
    let content = data(1234, 7);
    f.write_new("/doc.bin", &content);

    // Antes do envio terminar, o arquivo já aparece e pode ser lido.
    assert_eq!(f.vfs.stat("/doc.bin").unwrap().size, 1234);
    assert_eq!(f.read_all("/doc.bin"), content);

    f.settle();
    assert_eq!(f.stored("/doc.bin"), content);
    assert_eq!(f.read_all("/DOC.BIN"), content); // sem diferenciar caixa
    assert_eq!(f.vfs.engine().meta().list_pending().unwrap().len(), 0);
    assert_eq!(std::fs::read_dir(f.root.join("staging")).unwrap().count(), 0);
}

#[test]
fn random_reads_across_chunks() {
    let f = fixture();
    let content = data(1050, 3); // 11 blocos de 100 bytes
    f.write_new("/r.bin", &content);
    f.settle();

    let h = f.vfs.open("/r.bin").unwrap();
    for (off, len) in [(0, 10), (95, 10), (100, 100), (250, 333), (1040, 50), (999, 1)] {
        let mut buf = vec![0u8; len];
        let n = f.vfs.read(&h, off as u64, &mut buf).unwrap();
        let end = (off + len).min(content.len());
        assert_eq!(&buf[..n], &content[off..end], "offset {off}");
    }
    f.vfs.close(h).unwrap();
}

#[test]
fn partial_overwrite_of_remote_file() {
    let f = fixture();
    let mut content = data(500, 1);
    f.write_new("/p.bin", &content);
    f.settle();

    let h = f.vfs.open("/p.bin").unwrap();
    f.vfs.write(&h, 120, b"HELLO", false).unwrap();
    f.vfs.write(&h, 0, b"END", true).unwrap(); // append
    f.vfs.close(h).unwrap();
    content[120..125].copy_from_slice(b"HELLO");
    content.extend_from_slice(b"END");

    f.settle();
    assert_eq!(f.stored("/p.bin"), content);
}

#[test]
fn truncate_and_extend() {
    let f = fixture();
    f.write_new("/t.bin", &data(300, 2));
    f.settle();

    let h = f.vfs.open("/t.bin").unwrap();
    f.vfs.set_size(&h, 0).unwrap();
    f.vfs.write(&h, 0, b"abc", false).unwrap();
    f.vfs.set_size(&h, 5).unwrap();
    f.vfs.close(h).unwrap();
    f.settle();
    assert_eq!(f.stored("/t.bin"), b"abc\0\0");
}

#[test]
fn directories_and_listing() {
    let f = fixture();
    f.vfs.close(f.vfs.mkdir("/docs").unwrap()).unwrap();
    f.vfs.close(f.vfs.mkdir("/docs/sub").unwrap()).unwrap();
    assert!(matches!(f.vfs.mkdir("/nope/x"), Err(Error::NotFound(_))));
    assert!(matches!(f.vfs.mkdir("/docs"), Err(Error::AlreadyExists(_))));

    // Arquivo ainda aberto (não enviado) já aparece na listagem.
    let h = f.vfs.create_file("/docs/a.txt").unwrap();
    f.vfs.write(&h, 0, b"conteudo", false).unwrap();
    assert_eq!(f.names("/docs"), ["a.txt", "sub/"]);
    assert_eq!(f.vfs.list("/docs").unwrap().iter().find(|(n, _)| n == "a.txt").unwrap().1.size, 8);
    f.vfs.close(h).unwrap();
    f.settle();
    assert_eq!(f.names("/"), ["docs/"]);

    // Pasta com conteúdo não pode ser apagada.
    let d = f.vfs.open("/docs").unwrap();
    assert!(matches!(f.vfs.can_delete(&d), Err(Error::DirectoryNotEmpty(_))));
    f.vfs.close(d).unwrap();

    let sub = f.vfs.open("/docs/sub").unwrap();
    f.vfs.delete(&sub).unwrap();
    f.vfs.close(sub).unwrap();
    assert_eq!(f.names("/docs"), ["a.txt"]);
}

#[test]
fn delete_file() {
    let f = fixture();
    f.write_new("/x.txt", b"bye");
    f.settle();
    let h = f.vfs.open("/x.txt").unwrap();
    f.vfs.delete(&h).unwrap();
    f.vfs.close(h).unwrap();
    assert!(matches!(f.vfs.stat("/x.txt"), Err(Error::NotFound(_))));
    assert!(f.names("/").is_empty());
}

#[test]
fn delete_before_upload_finishes() {
    let f = fixture();
    let h = f.vfs.create_file("/tmp.txt").unwrap();
    f.vfs.write(&h, 0, b"temporario", false).unwrap();
    f.vfs.delete(&h).unwrap();
    f.vfs.close(h).unwrap();
    f.settle();
    assert!(f.vfs.stat("/tmp.txt").is_err());
    assert!(f.vfs.engine().meta().get_file("/tmp.txt").unwrap().is_none());
}

#[test]
fn rename_file_and_directory() {
    let f = fixture();
    f.vfs.close(f.vfs.mkdir("/a").unwrap()).unwrap();
    f.write_new("/a/one.txt", b"1");
    f.settle();

    // Arquivo aberto dentro da pasta acompanha a renomeação da pasta.
    let open = f.vfs.create_file("/a/two.txt").unwrap();
    f.vfs.write(&open, 0, b"22", false).unwrap();
    let dir = f.vfs.open("/a").unwrap();
    f.vfs.rename(&dir, "/b", false).unwrap();
    f.vfs.close(dir).unwrap();
    f.vfs.close(open).unwrap();
    f.settle();
    assert_eq!(f.names("/b"), ["one.txt", "two.txt"]);
    assert_eq!(f.stored("/b/two.txt"), b"22");
    assert!(f.vfs.stat("/a").is_err());

    // Substituição de arquivo existente.
    let h = f.vfs.open("/b/two.txt").unwrap();
    assert!(matches!(f.vfs.rename(&h, "/b/one.txt", false), Err(Error::AlreadyExists(_))));
    f.vfs.rename(&h, "/b/one.txt", true).unwrap();
    f.vfs.close(h).unwrap();
    assert_eq!(f.names("/b"), ["one.txt"]);
    assert_eq!(f.read_all("/b/one.txt"), b"22");
}

#[test]
fn rename_new_file_before_upload() {
    let f = fixture();
    let h = f.vfs.create_file("/draft.tmp").unwrap();
    f.vfs.write(&h, 0, b"final", false).unwrap();
    f.vfs.rename(&h, "/final.txt", false).unwrap();
    f.vfs.close(h).unwrap();
    f.settle();
    assert_eq!(f.names("/"), ["final.txt"]);
    assert_eq!(f.stored("/final.txt"), b"final");
}

#[test]
fn resumes_pending_uploads_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    // Simula uma queda: snapshot no disco e registro pendente, sem envio.
    {
        let e = engine(&root, true);
        std::fs::create_dir_all(root.join("staging")).unwrap();
        let snap = root.join("staging").join("crash.edit");
        std::fs::write(&snap, b"sobreviveu").unwrap();
        e.meta().add_pending(&snap.to_string_lossy(), "/recovered.txt").unwrap();
    }
    let rt = Runtime::new().unwrap();
    let vfs = Vfs::new(engine(&root, false), rt.handle().clone(), root.join("staging"), DEFAULT_CAPACITY).unwrap();
    assert!(vfs.wait_idle(Duration::from_secs(20)));
    assert_eq!(rt.block_on(vfs.engine().get_bytes("/recovered.txt")).unwrap(), b"sobreviveu");
    assert!(vfs.engine().meta().list_pending().unwrap().is_empty());
}

#[test]
fn rewrite_while_uploading_keeps_latest() {
    let f = fixture();
    for i in 0..5u8 {
        let h = if i == 0 { f.vfs.create_file("/v.txt").unwrap() } else { f.vfs.open("/v.txt").unwrap() };
        f.vfs.set_size(&h, 0).unwrap();
        f.vfs.write(&h, 0, &[b'0' + i; 150], false).unwrap();
        f.vfs.close(h).unwrap();
    }
    f.settle();
    assert_eq!(f.stored("/v.txt"), vec![b'4'; 150]);
    assert_eq!(f.read_all("/v.txt"), vec![b'4'; 150]);
}

#[test]
fn sequential_reads_prefetch_next_chunks() {
    let f = fixture();
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 % 251) as u8).collect(); // 10 blocos de 100
    f.rt.block_on(f.vfs.engine().put_bytes(&data, "/video.bin")).unwrap();
    let hashes: Vec<String> = {
        let e = f.vfs.engine();
        let id = e.stat("/video.bin").unwrap().id;
        e.meta().file_chunks(id).unwrap().into_iter().map(|c| c.hash).collect()
    };
    let cached = |i: usize| f.vfs.engine().is_cached(&hashes[i]);
    let wait_for = |i: usize| {
        for _ in 0..200 {
            if cached(i) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    };

    let h = f.vfs.open("/video.bin").unwrap();
    let mut buf = [0u8; 50];
    // Leitura do início: sequencial, pré-busca os blocos 1 e 2.
    f.vfs.read(&h, 0, &mut buf).unwrap();
    assert!(wait_for(1) && wait_for(2));
    assert!(!cached(3));
    // Salto (leitura aleatória): sem pré-busca.
    f.vfs.read(&h, 700, &mut buf).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(!cached(8));
    // Continua de onde parou: agora sim.
    f.vfs.read(&h, 750, &mut buf).unwrap();
    assert!(wait_for(8) && wait_for(9));
    assert_eq!(&buf[..], &data[750..800]);
    f.vfs.close(h).unwrap();
}

#[test]
fn keeps_stored_folder_casing() {
    // O WinFsp manda as pastas do caminho em maiúsculas.
    let f = fixture();
    let d = f.vfs.mkdir("/Docs").unwrap();
    f.vfs.close(d).unwrap();
    let d = f.vfs.mkdir("/DOCS/Sub").unwrap();
    f.vfs.close(d).unwrap();
    f.write_new("/DOCS/a.txt", b"oi");
    f.write_new("/DOCS/SUB/b.txt", b"x");
    let h = f.vfs.open("/DOCS/a.txt").unwrap();
    f.vfs.rename(&h, "/DOCS/SUB/Notas.txt", false).unwrap();
    f.vfs.close(h).unwrap();
    f.settle();
    let paths: Vec<String> = f.vfs.engine().list("/").unwrap().into_iter().map(|e| e.path).collect();
    assert_eq!(paths, ["/Docs/Sub/b.txt", "/Docs/Sub/Notas.txt"]);
}
