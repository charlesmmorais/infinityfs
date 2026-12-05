//! Backend WebDAV: Nextcloud, ownCloud, Synology/QNAP, Apache, nginx,
//! rclone, Box, Koofr, 4shared…
//!
//! Cada objeto é guardado em `<url>/ab/abcdef…` (o mesmo layout do backend
//! local). As pastas são criadas sob demanda (`MKCOL`) quando o servidor diz
//! que não existem.

use std::collections::HashSet;
use std::sync::Mutex;

use async_trait::async_trait;
use infinityfs_core::{BackendRef, Error, Result, StorageBackend};
use reqwest::{Client, Method, StatusCode, Url};

use crate::http::{self, body, encode_path, object_key, status_error};

/// Configuração de uma pasta WebDAV.
#[derive(Clone, PartialEq, Eq)]
pub struct WebDavConfig {
    /// URL da pasta onde os blocos ficarão, ex.:
    /// `https://nuvem.exemplo.com/remote.php/dav/files/usuario/InfinityFS`.
    pub url: String,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for WebDavConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebDavConfig").field("url", &self.url).field("username", &self.username).finish_non_exhaustive()
    }
}

pub struct WebDavBackend {
    client: Client,
    /// Sempre termina em `/`.
    base: Url,
    username: String,
    password: String,
    /// Pastas que já sabemos existir (caminhos relativos à base; "" = a própria base).
    known_dirs: Mutex<HashSet<String>>,
}

impl WebDavBackend {
    pub fn new(cfg: WebDavConfig) -> Result<Self> {
        let raw = cfg.url.trim();
        let mut base = Url::parse(raw).map_err(|e| Error::Config(format!("URL do WebDAV inválida ({raw}): {e}")))?;
        if !matches!(base.scheme(), "http" | "https") {
            return Err(Error::Config(format!("a URL do WebDAV deve começar com https:// (recebido: {raw})")));
        }
        if !base.path().ends_with('/') {
            let p = format!("{}/", base.path());
            base.set_path(&p);
        }
        base.set_query(None);
        base.set_fragment(None);
        Ok(Self {
            client: http::client()?,
            base,
            username: cfg.username,
            password: cfg.password,
            known_dirs: Mutex::new(HashSet::new()),
        })
    }

    /// URL da pasta, para mensagens.
    pub fn url(&self) -> &str {
        self.base.as_str()
    }

    fn url_of(&self, rel: &str) -> Result<Url> {
        self.base.join(&encode_path(rel)).map_err(|e| Error::Backend(format!("caminho WebDAV inválido {rel}: {e}")))
    }

    async fn request(&self, method: Method, rel: &str, data: Option<Vec<u8>>) -> Result<reqwest::Response> {
        let url = self.url_of(rel)?;
        let data = data.map(body);
        http::send(&format!("WebDAV {method} {url}"), || {
            let mut rb = self.client.request(method.clone(), url.clone());
            if !self.username.is_empty() || !self.password.is_empty() {
                rb = rb.basic_auth(&self.username, Some(&self.password));
            }
            if let Some(d) = &data {
                rb = rb.header("content-type", "application/octet-stream").body(d.clone());
            }
            Ok(rb)
        })
        .await
    }

    async fn mkcol(&self, url: Url) -> Result<reqwest::Response> {
        http::send(&format!("WebDAV MKCOL {url}"), || {
            let mut rb = self.client.request(Method::from_bytes(b"MKCOL").expect("método válido"), url.clone());
            if !self.username.is_empty() || !self.password.is_empty() {
                rb = rb.basic_auth(&self.username, Some(&self.password));
            }
            Ok(rb)
        })
        .await
    }

    /// Cria a pasta `dir` (relativa à base, "" = a base) e as que faltarem acima dela.
    async fn ensure_dir(&self, dir: &str) -> Result<()> {
        let mut parts = vec![String::new()];
        for p in dir.split('/').filter(|p| !p.is_empty()) {
            let last = parts.last().expect("nunca vazio");
            parts.push(if last.is_empty() { p.to_owned() } else { format!("{last}/{p}") });
        }
        for d in parts {
            if self.known_dirs.lock().unwrap().contains(&d) {
                continue;
            }
            let rel = if d.is_empty() { String::new() } else { format!("{d}/") };
            let mut resp = self.mkcol(self.url_of(&rel)?).await?;
            if d.is_empty() && resp.status() == StatusCode::CONFLICT {
                // A pasta-base não existe e nem a de cima: cria o caminho todo.
                let segments: Vec<String> =
                    self.base.path_segments().map(|s| s.filter(|p| !p.is_empty()).map(str::to_owned).collect()).unwrap_or_default();
                for i in 1..segments.len() {
                    let mut url = self.base.clone();
                    url.set_path(&format!("/{}/", segments[..i].join("/")));
                    let r = self.mkcol(url).await?;
                    if matches!(r.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                        break; // pastas acima da área do usuário: o servidor decide
                    }
                }
                resp = self.mkcol(self.url_of(&rel)?).await?;
            }
            match resp.status() {
                // 405: já existe. 301: alguns servidores redirecionam para a forma com "/".
                s if s.is_success() || s == StatusCode::METHOD_NOT_ALLOWED || s == StatusCode::MOVED_PERMANENTLY => {}
                _ => {
                    let what = format!("não foi possível criar a pasta {}", self.url_of(&rel)?);
                    return Err(status_error(&what, resp).await);
                }
            }
            self.known_dirs.lock().unwrap().insert(d);
        }
        Ok(())
    }
}

#[async_trait]
impl StorageBackend for WebDavBackend {
    fn name(&self) -> &str {
        "webdav"
    }

    async fn put(&self, name: &str, data: Vec<u8>) -> Result<BackendRef> {
        let key = object_key("", name)?;
        let dir = &key[..2];
        let known = self.known_dirs.lock().unwrap().contains(dir);
        if !known {
            self.ensure_dir(dir).await?;
        }
        let mut resp = self.request(Method::PUT, &key, Some(data.clone())).await?;
        // A pasta sumiu (apagada por fora): cria de novo e tenta outra vez.
        if matches!(resp.status(), StatusCode::CONFLICT | StatusCode::NOT_FOUND) {
            self.known_dirs.lock().unwrap().clear();
            self.ensure_dir(dir).await?;
            resp = self.request(Method::PUT, &key, Some(data)).await?;
        }
        if !resp.status().is_success() {
            return Err(status_error(&format!("falha ao enviar {name} para {}", self.base), resp).await);
        }
        Ok(name.to_owned())
    }

    async fn get(&self, reference: &BackendRef) -> Result<Vec<u8>> {
        let resp = self.request(Method::GET, &object_key("", reference)?, None).await?;
        match resp.status() {
            s if s.is_success() => Ok(resp
                .bytes()
                .await
                .map_err(|e| Error::Backend(format!("falha ao baixar {reference}: {e}")))?
                .to_vec()),
            StatusCode::NOT_FOUND => Err(Error::Backend(format!("bloco ausente no backend: {reference}"))),
            _ => Err(status_error(&format!("falha ao baixar {reference} de {}", self.base), resp).await),
        }
    }

    async fn delete(&self, reference: &BackendRef) -> Result<()> {
        let resp = self.request(Method::DELETE, &object_key("", reference)?, None).await?;
        match resp.status() {
            s if s.is_success() || s == StatusCode::NOT_FOUND => Ok(()),
            _ => Err(status_error(&format!("falha ao apagar {reference} de {}", self.base), resp).await),
        }
    }

    async fn find_named(&self, name: &str) -> Result<Option<BackendRef>> {
        let resp = self.request(Method::HEAD, &object_key("", name)?, None).await?;
        match resp.status() {
            s if s.is_success() => Ok(Some(name.to_owned())),
            StatusCode::NOT_FOUND | StatusCode::CONFLICT => Ok(None),
            _ => Err(status_error(&format!("falha ao procurar {name} em {}", self.base), resp).await),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let b = WebDavBackend::new(WebDavConfig {
            url: "https://nuvem.exemplo.com/remote.php/dav/files/ana/Infinity FS".into(),
            username: "ana".into(),
            password: "x".into(),
        })
        .unwrap();
        assert_eq!(b.url(), "https://nuvem.exemplo.com/remote.php/dav/files/ana/Infinity%20FS/");
        assert_eq!(b.url_of("ab/abcdef").unwrap().as_str(), "https://nuvem.exemplo.com/remote.php/dav/files/ana/Infinity%20FS/ab/abcdef");
        assert!(WebDavBackend::new(WebDavConfig { url: "ftp://x".into(), username: String::new(), password: String::new() }).is_err());
    }
}
