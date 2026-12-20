//! Cliente HTTP compartilhado pelos backends S3 e WebDAV: TLS (rustls + ring),
//! tempos limite e novas tentativas em falhas transitórias.

use std::time::Duration;

use bytes::Bytes;
use infinityfs_core::{Error, Result};
use reqwest::{Client, RequestBuilder, Response, StatusCode};

/// Tentativas por requisição (falhas de rede, 5xx, 429).
const ATTEMPTS: u32 = 4;

pub(crate) fn client() -> Result<Client> {
    make_client(reqwest::redirect::Policy::default())
}

pub(crate) fn make_client(policy: reqwest::redirect::Policy) -> Result<Client> {
    // O reqwest foi compilado sem provedor de criptografia embutido: instala o
    // ring como padrão do processo (se outro já foi instalado, tudo bem). As
    // trocas de chave pós-quânticas só existem no aws-lc, que exigiria cmake
    // e NASM para compilar no Windows.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    Client::builder()
        .redirect(policy)
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(120))
        .user_agent(concat!("infinityfs/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| Error::Backend(format!("não foi possível iniciar o cliente HTTP: {e}")))
}

/// Envia a requisição montada por `build`, tentando de novo em falhas
/// transitórias. `build` é chamada a cada tentativa (o corpo é um [`Bytes`],
/// barato de clonar).
pub(crate) async fn send(what: &str, build: impl Fn() -> Result<RequestBuilder>) -> Result<Response> {
    let mut delay = Duration::from_millis(500);
    let mut attempt = 1;
    loop {
        let result = build()?.send().await;
        let retry = match &result {
            Ok(r) => r.status().is_server_error() || r.status() == StatusCode::TOO_MANY_REQUESTS,
            Err(e) => e.is_timeout() || e.is_connect() || e.is_request() || e.is_body(),
        };
        if !retry || attempt >= ATTEMPTS {
            return result.map_err(|e| Error::Backend(format!("{what}: {}", describe(&e))));
        }
        tokio::time::sleep(delay).await;
        delay *= 2;
        attempt += 1;
    }
}

/// Mensagem de erro com a causa mais útil (o reqwest esconde a causa raiz).
fn describe(e: &reqwest::Error) -> String {
    let mut msg = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        msg = format!("{msg}: {s}");
        src = s.source();
    }
    msg
}

/// Erro para uma resposta HTTP inesperada, com um trecho do corpo (S3 e
/// WebDAV explicam o problema em XML).
pub(crate) async fn status_error(what: &str, resp: Response) -> Error {
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    let detail = xml_tag(&body, "Code")
        .map(|code| match xml_tag(&body, "Message") {
            Some(m) => format!("{code}: {m}"),
            None => code,
        })
        .or_else(|| xml_tag(&body, "s:message"))
        .unwrap_or_else(|| body.chars().take(200).collect::<String>().trim().to_owned());
    let hint = match status {
        StatusCode::UNAUTHORIZED => ": usuário/senha ou chaves de acesso incorretos",
        StatusCode::FORBIDDEN => ": acesso negado (confira as chaves e as permissões do bucket/pasta)",
        _ => "",
    };
    if detail.is_empty() {
        Error::Backend(format!("{what}: HTTP {status}{hint}"))
    } else {
        Error::Backend(format!("{what}: HTTP {status} ({detail}){hint}"))
    }
}

/// Conteúdo de `<tag>…</tag>` (o primeiro), sem um parser XML completo.
fn xml_tag(xml: &str, tag: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = xml[start..].find(&format!("</{tag}>"))? + start;
    Some(xml[start..end].trim().to_owned()).filter(|s| !s.is_empty())
}

/// Corpo de requisição barato de clonar a cada tentativa.
pub(crate) fn body(data: Vec<u8>) -> Bytes {
    Bytes::from(data)
}

/// Chave de um objeto: `prefixo/ab/abcdef…`, o mesmo layout do backend
/// local (os blocos podem ser copiados de um para o outro como estão).
pub(crate) fn object_key(prefix: &str, name: &str) -> Result<String> {
    if name.len() < 3 || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Error::Backend(format!("nome de objeto inválido: {name}")));
    }
    let prefix = prefix.trim_matches('/');
    Ok(if prefix.is_empty() { format!("{}/{name}", &name[..2]) } else { format!("{prefix}/{}/{name}", &name[..2]) })
}

/// Codifica um caminho para URL (RFC 3986), preservando as barras.
pub(crate) fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_encoding() {
        assert_eq!(object_key("", "abcdef").unwrap(), "ab/abcdef");
        assert_eq!(object_key("/infinity/", "ifsmanifest").unwrap(), "infinity/if/ifsmanifest");
        assert!(object_key("", "../x").is_err());
        assert_eq!(encode_path("/a b/ç+x"), "/a%20b/%C3%A7%2Bx");
    }

    #[test]
    fn xml_errors() {
        let xml = "<Error><Code>NoSuchBucket</Code><Message>The bucket does not exist</Message></Error>";
        assert_eq!(xml_tag(xml, "Code").as_deref(), Some("NoSuchBucket"));
        assert_eq!(xml_tag(xml, "Nope"), None);
    }
}
