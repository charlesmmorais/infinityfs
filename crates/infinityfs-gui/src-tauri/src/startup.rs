//! Início com o sistema, bandeja e abertura automática de um repositório.
//!
//! As preferências ficam em `settings.json` na pasta de configuração do app.
//! A senha do repositório aberto automaticamente fica no cofre do sistema
//! (Gerenciador de Credenciais no Windows, Keychain no macOS, keyring do
//! kernel no Linux — este último só até reiniciar), nunca no arquivo.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_autostart::ManagerExt;

use crate::commands;
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;

/// Argumento passado pelo início automático: começa escondido na bandeja.
pub const AUTOSTART_ARG: &str = "--autostart";
const KEYRING_SERVICE: &str = "InfinityFS";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Fechar a janela deixa o InfinityFS na bandeja (a unidade continua montada).
    pub tray_on_close: bool,
    /// Repositório a abrir (e montar) ao iniciar.
    pub auto_open: Option<AutoOpen>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { tray_on_close: true, auto_open: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoOpen {
    pub repo: String,
    /// Letra ou pasta onde montar; sem ela, só abre.
    pub mount_point: Option<String>,
}

fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("settings.json"))
}

pub fn load(app: &AppHandle) -> Settings {
    settings_path(app)
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &Settings) -> CmdResult<()> {
    let path = settings_path(app).ok_or_else(|| CmdError::new("error", "pasta de configuração indisponível"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(s).map_err(|e| CmdError::new("error", e.to_string()))?;
    std::fs::write(path, json)?;
    Ok(())
}

// ---- senha no cofre do sistema ---------------------------------------------------

fn keyring_entry(repo: &str) -> CmdResult<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, repo).map_err(keyring_err)
}

fn keyring_err(e: keyring::Error) -> CmdError {
    CmdError::new("error", format!("cofre de senhas do sistema: {e}"))
}

fn stored_password(repo: &str) -> Option<String> {
    keyring_entry(repo).ok()?.get_password().ok()
}

fn forget_password(repo: &str) {
    if let Ok(e) = keyring_entry(repo) {
        let _ = e.delete_credential();
    }
}

// ---- comandos --------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupDto {
    tray_on_close: bool,
    /// Inicia com o sistema (registrado no Windows/macOS/Linux).
    autostart: bool,
    auto_open: Option<AutoOpenDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoOpenDto {
    repo: String,
    mount_point: Option<String>,
    /// A senha está guardada (ou o repositório não é cifrado).
    ready: bool,
}

#[tauri::command]
pub fn startup_settings(app: AppHandle) -> CmdResult<StartupDto> {
    let s = load(&app);
    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    let auto_open = s.auto_open.map(|a| {
        let encrypted = infinityfs_app::is_encrypted(Path::new(&a.repo)).unwrap_or(true);
        AutoOpenDto { ready: !encrypted || stored_password(&a.repo).is_some(), repo: a.repo, mount_point: a.mount_point }
    });
    Ok(StartupDto { tray_on_close: s.tray_on_close, autostart, auto_open })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupReq {
    tray_on_close: bool,
    autostart: bool,
    auto_open: Option<AutoOpenReq>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoOpenReq {
    repo: String,
    mount_point: Option<String>,
    /// Senha a guardar no cofre; vazia mantém a já guardada.
    passphrase: Option<String>,
}

#[tauri::command]
pub fn set_startup(app: AppHandle, req: StartupReq) -> CmdResult<()> {
    let mut s = load(&app);
    let previous = s.auto_open.as_ref().map(|a| a.repo.clone());

    if let Some(a) = &req.auto_open {
        let repo = Path::new(&a.repo);
        if infinityfs_app::is_encrypted(repo)? {
            match a.passphrase.as_deref().filter(|p| !p.is_empty()) {
                Some(p) => {
                    infinityfs_app::check_passphrase(repo, p)?;
                    keyring_entry(&a.repo)?.set_password(p).map_err(keyring_err)?;
                }
                None if stored_password(&a.repo).is_some() => {}
                None => return Err(CmdError::new("passphraseRequired", "informe a senha do repositório para abri-lo sozinho")),
            }
        }
    }
    // Outro repositório (ou nenhum): a senha antiga não é mais necessária.
    if let Some(prev) = previous.filter(|p| req.auto_open.as_ref().is_none_or(|a| &a.repo != p)) {
        forget_password(&prev);
    }

    let autolaunch = app.autolaunch();
    if req.autostart != autolaunch.is_enabled().unwrap_or(false) {
        let r = if req.autostart { autolaunch.enable() } else { autolaunch.disable() };
        r.map_err(|e| CmdError::new("error", format!("não foi possível alterar o início automático: {e}")))?;
    }

    s.tray_on_close = req.tray_on_close;
    s.auto_open = req.auto_open.map(|a| AutoOpen { repo: a.repo, mount_point: a.mount_point.filter(|m| !m.is_empty()) });
    save(&app, &s)
}

/// Aviso do início automático (ex.: falha ao montar), mostrado uma vez.
#[tauri::command]
pub fn take_notice(state: State<'_, AppState>) -> Option<String> {
    state.notice.lock().unwrap().take()
}

// ---- ao iniciar --------------------------------------------------------------------

/// Abre (e monta) o repositório configurado. Em caso de erro, mostra a janela
/// com o aviso.
pub async fn auto_open(app: AppHandle) {
    let Some(a) = load(&app).auto_open else { return };
    let state = app.state::<AppState>();
    let r: CmdResult<()> = async {
        let pass = stored_password(&a.repo);
        commands::open_inner(&state, a.repo.clone(), pass, None).await?;
        if let Some(mp) = a.mount_point.clone() {
            commands::mount_inner(&state, mp)?;
        }
        Ok(())
    }
    .await;
    if let Err(e) = r {
        let what = if state.has_session() { "montar" } else { "abrir" };
        *state.notice.lock().unwrap() = Some(format!("Não foi possível {what} {} ao iniciar: {}", a.repo, e.message));
        show_main(&app);
    }
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
