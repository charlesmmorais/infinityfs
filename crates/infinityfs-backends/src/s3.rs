//! Backend S3: AWS ou qualquer serviço compatível (Backblaze B2, Cloudflare
//! R2, MinIO, Wasabi, iDrive e2…).
//!
//! Cada objeto é guardado em `prefixo/ab/abcdef…` (o mesmo layout do backend
//! local) e a referência devolvida é o próprio nome: gravar de novo com o
//! mesmo nome substitui o objeto.

use async_trait::async_trait;
use infinityfs_core::{BackendRef, Error, Result, StorageBackend};
use reqwest::{Client, Method, StatusCode, Url};

use crate::http::{self, body, encode_path, object_key, status_error};
use crate::sigv4::{self, Credentials, EMPTY_SHA256};

/// Configuração de um bucket S3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Config {
    /// URL do serviço (ex.: `https://s3.us-west-004.backblazeb2.com`).
    /// `None` usa a AWS (`https://s3.<região>.amazonaws.com`).
    pub endpoint: Option<String>,
    pub region: String,
    pub bucket: String,
    /// Pasta dentro do bucket (pode ser vazia).
    pub prefix: String,
    /// Endereça o bucket no caminho (`https://host/bucket/chave`) em vez de no
    /// nome do host (`https://bucket.host/chave`). MinIO e a maioria dos
    /// compatíveis precisam disso.
    pub path_style: bool,
    pub access_key: String,
    pub secret_key: String,
}

impl S3Config {
    /// Região padrão quando nenhuma é informada.
    pub const DEFAULT_REGION: &'static str = "us-east-1";
}

pub struct S3Backend {
    client: Client,
    /// URL base: `https://host[:porta]/bucket` (path-style) ou `https://bucket.host`.
    base: Url,
    prefix: String,
    region: String,
    creds: Credentials,
    label: String,
}

impl S3Backend {
    pub fn new(cfg: S3Config) -> Result<Self> {
        let bad = |m: String| Error::Config(m);
        if cfg.bucket.trim().is_empty() {
            return Err(bad("informe o nome do bucket".into()));
        }
        if cfg.access_key.is_empty() || cfg.secret_key.is_empty() {
            return Err(bad("informe a chave de acesso (access key) e a chave secreta do S3".into()));
        }
        let region = if cfg.region.trim().is_empty() { S3Config::DEFAULT_REGION.to_owned() } else { cfg.region.trim().to_owned() };
        let endpoint = match cfg.endpoint.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) if e.contains("://") => e.trim_end_matches('/').to_owned(),
            Some(e) => format!("https://{}", e.trim_end_matches('/')),
            None => format!("https://s3.{region}.amazonaws.com"),
        };
        let mut base = Url::parse(&endpoint).map_err(|e| bad(format!("endereço do S3 inválido ({endpoint}): {e}")))?;
        let bucket = cfg.bucket.trim();
        if cfg.path_style {
            let path = format!("{}/{}", base.path().trim_end_matches('/'), encode_path(bucket));
            base.set_path(&path);
        } else {
            let host = base.host_str().ok_or_else(|| bad(format!("endereço do S3 sem host: {endpoint}")))?.to_owned();
            base.set_host(Some(&format!("{bucket}.{host}"))).map_err(|e| bad(format!("nome de bucket inválido: {e}")))?;
        }
        let label = format!("s3://{bucket}/{}", cfg.prefix.trim_matches('/'));
        Ok(Self {
            client: http::client()?,
            base,
            prefix: cfg.prefix,
            region,
            creds: Credentials { access_key: cfg.access_key, secret_key: cfg.secret_key },
            label: label.trim_end_matches('/').to_owned(),
        })
    }

    /// `s3://bucket/prefixo`, para mensagens.
    pub fn label(&self) -> &str {
        &self.label
    }

    fn url_for(&self, name: &str) -> Result<Url> {
        let key = object_key(&self.prefix, name)?;
        let mut url = self.base.clone();
        let path = format!("{}/{}", url.path().trim_end_matches('/'), encode_path(&key));
        url.set_path(&path);
        Ok(url)
    }

    async fn request(&self, method: Method, name: &str, data: Option<Vec<u8>>) -> Result<reqwest::Response> {
        let url = self.url_for(name)?;
        let host = match url.port() {
            Some(p) => format!("{}:{p}", url.host_str().unwrap_or_default()),
            None => url.host_str().unwrap_or_default().to_owned(),
        };
        let payload_sha = data.as_deref().map(sigv4::payload_hash).unwrap_or_else(|| EMPTY_SHA256.to_owned());
        let data = data.map(body);
        let what = format!("S3 {method} {}", object_key(&self.prefix, name)?);
        http::send(&what, || {
            // Assina a cada tentativa: a data faz parte da assinatura.
            let amz_date = sigv4::amz_date_now();
            let req = sigv4::Request {
                method: method.as_str(),
                path: url.path(),
                query: &[],
                headers: &[],
                host: &host,
                payload_sha256: &payload_sha,
            };
            let auth = sigv4::authorization(&req, &self.creds, &self.region, "s3", &amz_date);
            let mut rb = self
                .client
                .request(method.clone(), url.clone())
                .header("x-amz-date", &amz_date)
                .header("x-amz-content-sha256", &payload_sha)
                .header("authorization", auth);
            if let Some(d) = &data {
                rb = rb.header("content-type", "application/octet-stream").body(d.clone());
            }
            Ok(rb)
        })
        .await
    }
}

#[async_trait]
impl StorageBackend for S3Backend {
    fn name(&self) -> &str {
        "s3"
    }

    async fn put(&self, name: &str, data: Vec<u8>) -> Result<BackendRef> {
        let resp = self.request(Method::PUT, name, Some(data)).await?;
        if !resp.status().is_success() {
            return Err(status_error(&format!("falha ao enviar {name} para {}", self.label), resp).await);
        }
        Ok(name.to_owned())
    }

    async fn get(&self, reference: &BackendRef) -> Result<Vec<u8>> {
        let resp = self.request(Method::GET, reference, None).await?;
        match resp.status() {
            s if s.is_success() => Ok(resp
                .bytes()
                .await
                .map_err(|e| Error::Backend(format!("falha ao baixar {reference}: {e}")))?
                .to_vec()),
            StatusCode::NOT_FOUND => Err(Error::Backend(format!("bloco ausente no backend: {reference}"))),
            _ => Err(status_error(&format!("falha ao baixar {reference} de {}", self.label), resp).await),
        }
    }

    async fn delete(&self, reference: &BackendRef) -> Result<()> {
        let resp = self.request(Method::DELETE, reference, None).await?;
        match resp.status() {
            s if s.is_success() || s == StatusCode::NOT_FOUND => Ok(()),
            _ => Err(status_error(&format!("falha ao apagar {reference} de {}", self.label), resp).await),
        }
    }

    async fn find_named(&self, name: &str) -> Result<Option<BackendRef>> {
        let resp = self.request(Method::HEAD, name, None).await?;
        match resp.status() {
            s if s.is_success() => Ok(Some(name.to_owned())),
            StatusCode::NOT_FOUND => Ok(None),
            _ => Err(status_error(&format!("falha ao procurar {name} em {}", self.label), resp).await),
        }
    }

    fn max_object_size(&self) -> u64 {
        5 * 1024 * 1024 * 1024 // limite de um PUT simples
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> S3Config {
        S3Config {
            endpoint: None,
            region: "sa-east-1".into(),
            bucket: "meu-bucket".into(),
            prefix: "/infinity/".into(),
            path_style: false,
            access_key: "ak".into(),
            secret_key: "sk".into(),
        }
    }

    #[test]
    fn urls() {
        let b = S3Backend::new(cfg()).unwrap();
        assert_eq!(b.url_for("abcdef").unwrap().as_str(), "https://meu-bucket.s3.sa-east-1.amazonaws.com/infinity/ab/abcdef");
        assert_eq!(b.label(), "s3://meu-bucket/infinity");

        let b = S3Backend::new(S3Config {
            endpoint: Some("http://localhost:9000/".into()),
            path_style: true,
            prefix: String::new(),
            ..cfg()
        })
        .unwrap();
        assert_eq!(b.url_for("ifsmanifest").unwrap().as_str(), "http://localhost:9000/meu-bucket/if/ifsmanifest");

        let b = S3Backend::new(S3Config { endpoint: Some("s3.us-west-004.backblazeb2.com".into()), ..cfg() }).unwrap();
        assert!(b.url_for("abc").unwrap().as_str().starts_with("https://meu-bucket.s3.us-west-004.backblazeb2.com/"));
    }

    #[test]
    fn requires_bucket_and_keys() {
        assert!(S3Backend::new(S3Config { bucket: " ".into(), ..cfg() }).is_err());
        assert!(S3Backend::new(S3Config { secret_key: String::new(), ..cfg() }).is_err());
    }
}
