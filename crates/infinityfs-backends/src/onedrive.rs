//! Microsoft Graph, cliente público. O índice identifica a pasta e nunca guarda tokens.
use crate::http::{encode_path, make_client, object_key};
use async_trait::async_trait;
use infinityfs_core::{BackendRef, Error, Result, StorageBackend};
use reqwest::{Client, Method, Response, StatusCode};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const GRAPH: &str = "https://graph.microsoft.com/v1.0/me/drive";
const AUTH: &str = "https://login.microsoftonline.com/common/oauth2/v2.0";
const LIMIT: u64 = 250_000_000;
fn err(s: impl Into<String>) -> Error {
    Error::Backend(format!("OneDrive: {}", s.into()))
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| err(format!("resposta sem {k}")))
}
fn client() -> Result<Client> {
    make_client(reqwest::redirect::Policy::none())
}
fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!_-".contains(&b))
}
fn validate(client: &str, folder: &str) -> Result<()> {
    if client.len() != 36
        || !client.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err(err("informe o ID de aplicativo (GUID) do Microsoft Entra"));
    }
    if folder.is_empty()
        || folder.len() > 64
        || !folder
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(err("pasta: use de 1 a 64 letras ASCII, números, - ou _"));
    }
    Ok(())
}
async fn json_response(r: Response) -> Result<Value> {
    let b = r.bytes().await.map_err(|_| err("falha de leitura"))?;
    serde_json::from_slice(&b).map_err(|_| err("resposta inválida da Microsoft"))
}
async fn oauth(
    http: &Client,
    authority: &str,
    endpoint: &str,
    params: &[(&str, &str)],
) -> Result<Value> {
    let body = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params.iter().copied())
        .finish();
    let r = http
        .post(format!("{authority}/{endpoint}"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|_| err("não foi possível acessar o login Microsoft"))?;
    let status = r.status();
    let value = json_response(r).await?;
    if !status.is_success() && value["error"].is_null() {
        return Err(err(format!("login HTTP {status}")));
    }
    Ok(value)
}
fn check_oauth(v: &Value) -> Result<()> {
    match v["error"].as_str(){
        None=>Ok(()),
        Some("invalid_client"|"unauthorized_client")=>Err(err("confira o ID do aplicativo, as contas permitidas e os fluxos de cliente público no Entra")),
        Some("invalid_grant"|"interaction_required")=>Err(err("sessão expirada, execute onedrive-login")),
        Some("authorization_declined"|"access_denied")=>Err(err("autorização recusada")),
        _=>Err(err("autorização falhou ou expirou. Confira o consentimento e a política da conta")),
    }
}
fn vault(app: &str, id: &str) -> Result<keyring::Entry> {
    keyring::Entry::new("InfinityFS.OneDrive", &format!("{app}-{id}"))
        .map_err(|_| err("cofre de credenciais indisponível"))
}
fn save(app: &str, id: &str, token: &str) -> Result<()> {
    vault(app, id)?
        .set_secret(token.as_bytes())
        .map_err(|_| err("não foi possível salvar a sessão no cofre do sistema"))
}

/// O callback recebe somente o código curto para o usuário. O device_code fica no Rust.
/// Sem expected, cria uma pasta nova e nunca adota uma pasta preexistente.
/// Some("") resolve uma pasta existente para restore. Na reconexão, verifica seu ID.
pub async fn authorize(
    app: &str,
    folder: &str,
    expected: Option<&str>,
    show: impl FnOnce(&str) -> Result<()>,
) -> Result<String> {
    validate(app, folder)?;
    let http = client()?;
    let tokens = device_tokens(&http, AUTH, app, show).await?;
    let token = field(&tokens, "access_token")?;
    let refresh = field(&tokens, "refresh_token")?;
    let id = repository_folder(&http, GRAPH, token, folder, expected).await?;
    save(app, &id, refresh)?;
    Ok(id)
}

async fn device_tokens(
    http: &Client,
    authority: &str,
    app: &str,
    show: impl FnOnce(&str) -> Result<()>,
) -> Result<Value> {
    let challenge = oauth(
        http,
        authority,
        "devicecode",
        &[
            ("client_id", app),
            (
                "scope",
                "offline_access https://graph.microsoft.com/Files.ReadWrite.AppFolder",
            ),
        ],
    )
    .await?;
    check_oauth(&challenge)?;
    let device = field(&challenge, "device_code")?;
    let ttl = challenge["expires_in"].as_u64().unwrap_or(900).min(1800);
    let mut delay = challenge["interval"].as_u64().unwrap_or(5).clamp(1, 60);
    let start = Instant::now();
    show(field(&challenge, "user_code")?)?;
    let tokens = loop {
        tokio::time::sleep(Duration::from_secs(delay)).await;
        if start.elapsed().as_secs() >= ttl {
            return Err(err("código expirado"));
        }
        let v = oauth(
            http,
            authority,
            "token",
            &[
                ("client_id", app),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", device),
            ],
        )
        .await?;
        match v["error"].as_str() {
            Some("authorization_pending") => continue,
            Some("slow_down") => {
                delay += 5;
                continue;
            }
            _ => {
                check_oauth(&v)?;
                break v;
            }
        }
    };
    Ok(tokens)
}

async fn repository_folder(
    http: &Client,
    graph: &str,
    token: &str,
    folder: &str,
    expected: Option<&str>,
) -> Result<String> {
    let root = http
        .get(format!("{graph}/special/approot"))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| err("falha ao abrir pasta do aplicativo"))?;
    let root = json_response(success(root)?).await?;
    let parent = encode_path(field(&root, "id")?);
    let req = if expected.is_none() {
        let body = json!({"name":folder,"folder":{},"@microsoft.graph.conflictBehavior":"fail"});
        http.post(format!("{graph}/items/{parent}/children"))
            .header("Content-Type", "application/json")
            .body(body.to_string())
    } else {
        http.get(format!("{graph}/items/{parent}:/{folder}"))
    };
    let r = req
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| err("falha ao acessar a pasta do repositório"))?;
    if r.status() == StatusCode::CONFLICT {
        return Err(err(
            "pasta já existe. Use outra pasta ou restore para recuperar um índice",
        ));
    }
    let item = json_response(success(r)?).await?;
    let id = field(&item, "id")?;
    if !valid_id(id)
        || !item["folder"].is_object()
        || expected.is_some_and(|old| !old.is_empty() && old != id)
    {
        return Err(err(
            "a pasta não corresponde ao repositório. Confira a conta Microsoft",
        ));
    }
    Ok(id.to_owned())
}

fn success(r: Response) -> Result<Response> {
    if r.status().is_success() {
        return Ok(r);
    }
    Err(err(match r.status().as_u16() {
        401 => "sessão inválida. Execute onedrive-login".into(),
        403 => "acesso negado à pasta do aplicativo".into(),
        507 => "espaço insuficiente no OneDrive".into(),
        code => format!("Microsoft Graph HTTP {code}"),
    }))
}
pub struct OneDriveBackend {
    http: Client,
    app: String,
    id: String,
    base: String,
    access: Mutex<Option<(String, Instant)>>,
}
impl OneDriveBackend {
    pub fn new(app: &str, folder: &str, id: &str) -> Result<Self> {
        validate(app, folder)?;
        if !valid_id(id) {
            return Err(err("identificador de pasta inválido"));
        }
        Ok(Self {
            http: client()?,
            app: app.into(),
            id: id.into(),
            base: format!("{GRAPH}/items/{}", encode_path(id)),
            access: Mutex::new(None),
        })
    }
    async fn token(&self, rejected: Option<&str>) -> Result<String> {
        let mut cache = self.access.lock().await;
        if let Some((token, until)) = cache.as_ref() {
            if Instant::now() < *until && Some(token.as_str()) != rejected {
                return Ok(token.clone());
            }
        }
        let raw = vault(&self.app, &self.id)?
            .get_secret()
            .map_err(|_| err("sessão ausente. Execute onedrive-login"))?;
        let refresh = std::str::from_utf8(&raw).map_err(|_| err("sessão ilegível"))?;
        let v = oauth(
            &self.http,
            AUTH,
            "token",
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &self.app),
                ("refresh_token", refresh),
            ],
        )
        .await?;
        check_oauth(&v)?;
        let token = field(&v, "access_token")?.to_owned();
        if let Some(next) = v["refresh_token"].as_str().filter(|s| !s.is_empty()) {
            save(&self.app, &self.id, next)?
        }
        let ttl = v["expires_in"]
            .as_u64()
            .unwrap_or(300)
            .min(86400)
            .saturating_sub(90);
        *cache = Some((token.clone(), Instant::now() + Duration::from_secs(ttl)));
        Ok(token)
    }
    async fn request(
        &self,
        method: Method,
        name: &str,
        content: bool,
        data: Option<Vec<u8>>,
    ) -> Result<Response> {
        object_key("", name)?;
        let url = format!(
            "{}:/{}{}",
            self.base,
            name,
            if content { ":/content" } else { "" }
        );
        let body = data.map(bytes::Bytes::from);
        let mut token = self.token(None).await?;
        let mut renewed = false;
        for attempt in 0..5 {
            let mut req = self.http.request(method.clone(), &url).bearer_auth(&token);
            if let Some(b) = &body {
                req = req
                    .header("Content-Type", "application/octet-stream")
                    .body(b.clone())
            }
            let delay = match req.send().await {
                Ok(r) if r.status() == StatusCode::UNAUTHORIZED && !renewed => {
                    token = self.token(Some(&token)).await?;
                    renewed = true;
                    continue;
                }
                Ok(r)
                    if r.status().is_server_error()
                        || r.status() == StatusCode::TOO_MANY_REQUESTS =>
                {
                    if attempt == 4 || r.status().as_u16() == 507 {
                        return Ok(r);
                    }
                    r.headers()
                        .get("Retry-After")
                        .and_then(|s| s.to_str().ok()?.parse::<u64>().ok())
                        .unwrap_or(1 << attempt)
                }
                Ok(r) => return Ok(r),
                Err(_) if attempt < 4 => 1 << attempt,
                Err(_) => return Err(err("falha de rede no Microsoft Graph")),
            };
            if delay > 120 {
                return Err(err(format!(
                    "limite de requisições. Aguarde {delay} segundos"
                )));
            }
            tokio::time::sleep(Duration::from_secs(delay)).await;
        }
        Err(err("limite de tentativas"))
    }
}
#[async_trait]
impl StorageBackend for OneDriveBackend {
    fn name(&self) -> &str {
        "onedrive"
    }
    fn max_object_size(&self) -> u64 {
        LIMIT
    }
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<BackendRef> {
        if data.len() as u64 > LIMIT {
            return Err(err("objeto excede 250 MB"));
        }
        success(self.request(Method::PUT, name, true, Some(data)).await?)?;
        Ok(name.to_owned())
    }
    async fn get(&self, name: &BackendRef) -> Result<Vec<u8>> {
        let mut r = self.request(Method::GET, name, true, None).await?;
        // Graph retorna uma URL pré-autorizada. Nunca encaminhar o bearer ou registrar essa URL.
        if r.status() == StatusCode::FOUND {
            let url = r
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| reqwest::Url::parse(v).ok())
                .filter(|u| {
                    u.scheme() == "https" && u.username().is_empty() && u.password().is_none()
                })
                .ok_or_else(|| err("redirecionamento inválido"))?;
            r = self
                .http
                .get(url)
                .send()
                .await
                .map_err(|_| err("falha no download"))?;
        }
        let mut r = success(r)?;
        let mut out = Vec::new();
        while let Some(chunk) = r.chunk().await.map_err(|_| err("download interrompido"))? {
            if (chunk.len() + out.len()) as u64 > LIMIT {
                return Err(err("objeto excede 250 MB"));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
    async fn delete(&self, name: &BackendRef) -> Result<()> {
        let r = self.request(Method::DELETE, name, false, None).await?;
        if r.status() != StatusCode::NOT_FOUND {
            success(r)?;
        }
        Ok(())
    }
    async fn find_named(&self, name: &str) -> Result<Option<BackendRef>> {
        let r = self.request(Method::GET, name, false, None).await?;
        if r.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        success(r)?;
        Ok(Some(name.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    const APP: &str = "11111111-2222-3333-4444-555555555555";

    #[test]
    fn rejects_ambiguous_paths_and_redacts_provider_errors() {
        for bad in ["", "../repo", "x/y", "a:b", "p%2F", "folder?"] {
            assert!(validate(APP, bad).is_err());
        }
        assert!(OneDriveBackend::new(APP, "repo", "../target").is_err());
        assert!(validate("client secret", "repo").is_err());
        let v = json!({"error":"invalid_grant","error_description":"PRIVATE"});
        let msg = check_oauth(&v).unwrap_err().to_string();
        assert!(msg.contains("onedrive-login") && !msg.contains("PRIVATE"));
    }

    #[tokio::test]
    async fn login_waits_for_consent_and_checks_folder_identity() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for (path, status, payload) in [
                (
                    "POST /devicecode ",
                    200,
                    json!({"user_code":"SHORT","device_code":"internal","interval":1}),
                ),
                (
                    "POST /token ",
                    400,
                    json!({"error":"authorization_pending"}),
                ),
                (
                    "POST /token ",
                    200,
                    json!({"access_token":"access","refresh_token":"refresh"}),
                ),
                ("GET /special/approot ", 200, json!({"id":"root"})),
                (
                    "GET /items/root:/dev ",
                    200,
                    json!({"folder":{},"id":"wrong"}),
                ),
            ] {
                let (mut sock, _) = listener.accept().unwrap();
                let mut rd = BufReader::new(&sock);
                let mut line = String::new();
                rd.read_line(&mut line).unwrap();
                assert!(line.starts_with(path), "{line}");
                let mut length = 0;
                loop {
                    line.clear();
                    assert_ne!(rd.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
                        length = n.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                rd.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                if path.starts_with("POST /token") {
                    assert!(body.contains("device_code=internal"))
                }
                if path.starts_with("POST /devicecode") {
                    assert!(
                        body.contains("Files.ReadWrite.AppFolder")
                            && body.contains("offline_access")
                    )
                }
                write!(sock,"HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.to_string().len()).unwrap();
            }
        });
        let http = client().unwrap();
        let v = device_tokens(&http, &url, APP, |code| {
            assert_eq!(code, "SHORT");
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(v["refresh_token"], "refresh");
        let e = repository_folder(&http, &url, "access", "dev", Some("expected"))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("não corresponde"));
        server.join().unwrap();
    }

    #[tokio::test]
    async fn graph_round_trip_and_throttling() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut b = OneDriveBackend::new(APP, "repo", "ABC!123").unwrap();
        b.base = format!("http://{}/items/ABC!123", listener.local_addr().unwrap());
        *b.access.lock().await = Some((
            "local-test".to_owned(),
            Instant::now() + Duration::from_secs(60),
        ));
        let worker = std::thread::spawn(move || {
            for (method, status, extra, payload) in [
                ("PUT", 429, "Retry-After: 0\r\n", ""),
                ("PUT", 201, "", "{}"),
                ("GET", 200, "", "{}"),
                ("GET", 200, "", "blob"),
                ("DELETE", 204, "", ""),
                ("DELETE", 404, "", ""),
                ("GET", 404, "", ""),
                (
                    "GET",
                    302,
                    "Location: http://example.invalid/private\r\n",
                    "",
                ),
                ("GET", 403, "", "PRIVATE"),
            ] {
                let (mut sock, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&sock);
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let suffix =
                    if method == "PUT" || payload == "blob" || status == 302 || status == 403 {
                        ":/content"
                    } else {
                        ""
                    };
                assert_eq!(
                    first,
                    format!("{method} /items/ABC!123:/ifsmanifest{suffix} HTTP/1.1\r\n")
                );
                let mut auth = false;
                loop {
                    let mut line = String::new();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    auth |= line.eq_ignore_ascii_case("authorization: Bearer local-test\r\n");
                }
                assert!(auth);
                if method == "PUT" {
                    let mut chunk = [0; 4];
                    reader.read_exact(&mut chunk).unwrap();
                    assert_eq!(&chunk, b"blob");
                }
                write!(sock,"HTTP/1.1 {status} Test\r\n{extra}Connection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
            }
        });
        let id = b.put("ifsmanifest", b"blob".to_vec()).await.unwrap();
        assert_eq!(b.find_named(&id).await.unwrap().as_ref(), Some(&id));
        assert_eq!(b.get(&id).await.unwrap(), b"blob");
        b.delete(&id).await.unwrap();
        b.delete(&id).await.unwrap();
        assert!(b.find_named(&id).await.unwrap().is_none());
        assert!(b
            .get(&id)
            .await
            .unwrap_err()
            .to_string()
            .contains("redirecionamento"));
        assert!(!b
            .get(&id)
            .await
            .unwrap_err()
            .to_string()
            .contains("PRIVATE"));
        worker.join().unwrap();
    }
}
