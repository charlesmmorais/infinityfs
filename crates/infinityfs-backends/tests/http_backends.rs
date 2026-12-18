//! S3 e WebDAV contra um servidor HTTP de mentira (em memória), que confere
//! a assinatura SigV4 e as regras do WebDAV (pasta precisa existir, MKCOL).
//!
//! Com as variáveis abaixo, os mesmos testes rodam contra servidores de
//! verdade (a CI usa o rclone):
//! * `INFINITYFS_TEST_S3=endpoint|bucket|access_key|secret_key`
//! * `INFINITYFS_TEST_WEBDAV=url|usuário|senha`
#![cfg(feature = "http")]

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use infinityfs_backends::{sigv4, S3Backend, S3Config, WebDavBackend, WebDavConfig};
use infinityfs_core::StorageBackend;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    S3,
    WebDav,
}

#[derive(Default)]
struct Store {
    objects: HashMap<String, Vec<u8>>,
    dirs: HashSet<String>,
    requests: Vec<String>,
}

struct Req {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

const AK: &str = "AKTEST";
const SK: &str = "segredo/teste";

async fn serve(mode: Mode) -> (String, Arc<Mutex<Store>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let store = Arc::new(Mutex::new(Store::default()));
    store.lock().unwrap().dirs.insert("/".into());
    let st = Arc::clone(&store);
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else { return };
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let (rd, mut wr) = sock.into_split();
                let mut rd = BufReader::new(rd);
                while let Some(req) = read_request(&mut rd).await {
                    let (code, body) = handle(mode, &st, req);
                    let head = format!("HTTP/1.1 {code} X\r\ncontent-length: {}\r\n\r\n", body.len());
                    if wr.write_all(head.as_bytes()).await.is_err() || wr.write_all(&body).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (format!("http://{addr}"), store)
}

async fn read_request<R: tokio::io::AsyncBufRead + Unpin>(rd: &mut R) -> Option<Req> {
    let mut line = String::new();
    if rd.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let mut it = line.split_whitespace();
    let (method, path) = (it.next()?.to_owned(), it.next()?.to_owned());
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        rd.read_line(&mut h).await.ok()?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        let (k, v) = h.split_once(':')?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
    }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = vec![0; len];
    rd.read_exact(&mut body).await.ok()?;
    Some(Req { method, path, headers, body })
}

fn parent(path: &str) -> String {
    let p = path.trim_end_matches('/');
    match p.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => p[..i].to_owned(),
    }
}

fn handle(mode: Mode, st: &Mutex<Store>, req: Req) -> (u16, Vec<u8>) {
    let mut st = st.lock().unwrap();
    st.requests.push(format!("{} {}", req.method, req.path));
    match mode {
        Mode::S3 => {
            // Confere a assinatura recalculando-a com o que chegou no fio.
            let h = |k: &str| req.headers.get(k).cloned().unwrap_or_default();
            if sigv4::payload_hash(&req.body) != h("x-amz-content-sha256") {
                return (400, b"<Error><Code>XAmzContentSHA256Mismatch</Code></Error>".to_vec());
            }
            let creds = sigv4::Credentials { access_key: AK.into(), secret_key: SK.into() };
            let sreq = sigv4::Request {
                method: &req.method,
                path: &req.path,
                query: &[],
                headers: &[],
                host: &h("host"),
                payload_sha256: &h("x-amz-content-sha256"),
            };
            if sigv4::authorization(&sreq, &creds, "us-east-1", "s3", &h("x-amz-date")) != h("authorization") {
                return (403, b"<Error><Code>SignatureDoesNotMatch</Code><Message>bad</Message></Error>".to_vec());
            }
        }
        Mode::WebDav => {
            // "usuario:senha" em base64.
            if req.headers.get("authorization").map(String::as_str) != Some("Basic dXN1YXJpbzpzZW5oYQ==") {
                return (401, Vec::new());
            }
        }
    }
    let path = req.path.clone();
    match req.method.as_str() {
        "PUT" => {
            if mode == Mode::WebDav && !st.dirs.contains(&parent(&path)) {
                return (409, Vec::new());
            }
            st.objects.insert(path, req.body);
            (201, Vec::new())
        }
        "GET" => match st.objects.get(&path) {
            Some(d) => (200, d.clone()),
            None => (404, b"<Error><Code>NoSuchKey</Code></Error>".to_vec()),
        },
        "HEAD" => (if st.objects.contains_key(&path) { 200 } else { 404 }, Vec::new()),
        "DELETE" => (if st.objects.remove(&path).is_some() { 204 } else { 404 }, Vec::new()),
        "MKCOL" => {
            let dir = path.trim_end_matches('/').to_owned();
            if st.dirs.contains(&dir) {
                (405, Vec::new())
            } else if !st.dirs.contains(&parent(&dir)) {
                (409, Vec::new())
            } else {
                st.dirs.insert(dir);
                (201, Vec::new())
            }
        }
        _ => (405, Vec::new()),
    }
}

/// O que todo backend precisa fazer direito.
async fn exercise(b: &dyn StorageBackend) {
    let name = format!("ifstest{}", std::process::id());
    assert_eq!(b.find_named(&name).await.unwrap(), None);
    let r = b.put(&name, b"primeira".to_vec()).await.unwrap();
    assert_eq!(b.get(&r).await.unwrap(), b"primeira");
    assert_eq!(b.find_named(&name).await.unwrap().as_deref(), Some(r.as_str()));
    // Gravar de novo com o mesmo nome substitui.
    let r2 = b.put(&name, b"segunda".to_vec()).await.unwrap();
    assert_eq!(b.get(&r2).await.unwrap(), b"segunda");
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    let hash = "ab".repeat(32);
    let rb = b.put(&hash, big.clone()).await.unwrap();
    assert_eq!(b.get(&rb).await.unwrap(), big);
    b.delete(&r2).await.unwrap();
    b.delete(&rb).await.unwrap();
    b.delete(&r2).await.unwrap(); // apagar o que não existe não é erro
    assert_eq!(b.find_named(&name).await.unwrap(), None);
    let err = b.get(&r2).await.unwrap_err().to_string();
    assert!(err.contains("ausente"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_against_fake_server() {
    let (url, store) = serve(Mode::S3).await;
    let cfg = S3Config {
        endpoint: Some(url),
        region: String::new(),
        bucket: "balde".into(),
        prefix: "repo/um".into(),
        path_style: true,
        access_key: AK.into(),
        secret_key: SK.into(),
    };
    exercise(&S3Backend::new(cfg.clone()).unwrap()).await;
    assert!(store.lock().unwrap().requests.iter().any(|r| r.starts_with("PUT /balde/repo/um/ab/abab")));

    // Chave errada: erro claro, sem novas tentativas inúteis.
    let bad = S3Backend::new(S3Config { secret_key: "outra".into(), ..cfg }).unwrap();
    let err = bad.put("abcdef", b"x".to_vec()).await.unwrap_err().to_string();
    assert!(err.contains("403") && err.contains("SignatureDoesNotMatch"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn webdav_against_fake_server() {
    let (url, store) = serve(Mode::WebDav).await;
    let cfg = WebDavConfig { url: format!("{url}/dav/Meus Blocos"), username: "usuario".into(), password: "senha".into() };
    exercise(&WebDavBackend::new(cfg.clone()).unwrap()).await;
    {
        let st = store.lock().unwrap();
        assert!(st.dirs.contains("/dav/Meus%20Blocos/ab"), "{:?}", st.dirs);
        // A base e as pastas intermediárias são criadas uma vez só.
        let mkcols = st.requests.iter().filter(|r| r.starts_with("MKCOL /dav/Meus%20Blocos/ab")).count();
        assert_eq!(mkcols, 1, "{:?}", st.requests);
    }

    // Pasta apagada por fora depois de criada: é recriada no próximo envio.
    let b = WebDavBackend::new(cfg.clone()).unwrap();
    b.put("abcdef", b"x".to_vec()).await.unwrap();
    store.lock().unwrap().dirs.retain(|d| !d.ends_with("/ab"));
    b.put("abcdeg", b"z".to_vec()).await.unwrap();
    assert_eq!(b.get(&"abcdeg".to_owned()).await.unwrap(), b"z");

    let bad = WebDavBackend::new(WebDavConfig { password: "errada".into(), ..cfg }).unwrap();
    let err = bad.put("abcdef", b"x".to_vec()).await.unwrap_err().to_string();
    assert!(err.contains("401"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn real_s3_from_env() {
    let Ok(spec) = std::env::var("INFINITYFS_TEST_S3") else { return };
    let f: Vec<&str> = spec.split('|').collect();
    let b = S3Backend::new(S3Config {
        endpoint: Some(f[0].into()),
        region: String::new(),
        bucket: f[1].into(),
        prefix: "infinityfs-test".into(),
        path_style: true,
        access_key: f[2].into(),
        secret_key: f[3].into(),
    })
    .unwrap();
    exercise(&b).await;
    parallel_roundtrip(Box::new(b)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn real_webdav_from_env() {
    let Ok(spec) = std::env::var("INFINITYFS_TEST_WEBDAV") else { return };
    let f: Vec<&str> = spec.split('|').collect();
    let b = WebDavBackend::new(WebDavConfig { url: f[0].into(), username: f[1].into(), password: f[2].into() }).unwrap();
    exercise(&b).await;
    parallel_roundtrip(Box::new(b)).await;
}

async fn parallel_roundtrip(backend: Box<dyn StorageBackend>) {
    use infinityfs_core::{Chunker, Engine, EngineOptions, MetadataStore, VersionPolicy};

    let options = EngineOptions { chunk_size: 8192, chunker: Chunker::FastCdc, compression_level: Some(1) };
    let engine = Engine::init(MetadataStore::open_in_memory().unwrap(), backend, Some("test-only"), options)
        .unwrap()
        .with_upload_parallel(4);
    engine.set_version_policy(VersionPolicy { keep: 0, max_days: 0 }).unwrap();
    let data: Vec<u8> = (0..12).flat_map(|i| std::iter::repeat_n(i, 8192)).collect();
    let (_, first) = engine.put_bytes(&data, "/original").await.unwrap();
    assert!(first.chunks - first.deduplicated >= 4);
    assert_eq!(engine.get_bytes("/original").await.unwrap(), data);
    let (_, second) = engine.put_bytes(&data, "/copy").await.unwrap();
    assert_eq!(second.uploaded_bytes, 0);
    engine.delete("/original").unwrap();
    assert_eq!(engine.gc().await.unwrap().0, 0);
    engine.delete("/copy").unwrap();
    assert_eq!(engine.gc().await.unwrap().0, first.chunks - first.deduplicated);
}
