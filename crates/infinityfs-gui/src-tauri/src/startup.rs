//! Início com o sistema, bandeja e abertura automática de um repositório.
//!
//! As preferências ficam em `settings.json` na pasta de configuração do app.
//! A senha do repositório aberto automaticamente fica no cofre do sistema
//! (Gerenciador de Credenciais no Windows, Keychain no macOS, keyring do
//! kernel no Linux, este último só até reiniciar), nunca no arquivo.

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
    pub additional: Vec<AutoOpen>,
}

impl Settings {
    // Conserva autoOpen da versão anterior como primeira entrada.
    fn entries(&self) -> impl Iterator<Item = &AutoOpen> {
        self.auto_open.iter().chain(&self.additional)
    }

    fn update(&mut self, path: &str, next: Option<AutoOpen>) -> CmdResult<()> {
        let mut entries: Vec<_> = self.entries().filter(|a| a.repo != path).cloned().collect();
        if let Some(a) = next {
            if a.repo != path {
                return Err(CmdError::new("error", "repositório de início incorreto"));
            }
            if let Some(point) = &a.mount_point {
                if entries.iter().any(|other| other.mount_point.as_ref().is_some_and(|p| p.eq_ignore_ascii_case(point))) {
                    return Err(CmdError::new("busy", "ponto já reservado para outro repositório na inicialização"));
                }
            }
            entries.push(a);
        }
        let mut entries = entries.into_iter();
        self.auto_open = entries.next();
        self.additional = entries.collect();
        Ok(())
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self { tray_on_close: true, auto_open: None, additional: Vec::new() }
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
pub fn startup_settings(app: AppHandle, path: String) -> CmdResult<StartupDto> {
    let s = load(&app);
    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    let auto_open = s.entries().find(|a| a.repo == path).cloned().map(|a| {
        let encrypted = infinityfs_app::is_encrypted(Path::new(&a.repo)).unwrap_or(true);
        AutoOpenDto { ready: !encrypted || stored_password(&a.repo).is_some(), repo: a.repo, mount_point: a.mount_point }
    });
    Ok(StartupDto { tray_on_close: s.tray_on_close, autostart, auto_open })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupReq {
    path: String,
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
    let remove = req.auto_open.is_none() && s.entries().any(|a| a.repo == req.path);
    s.update(&req.path, req.auto_open.as_ref().map(|a| AutoOpen {
        repo: a.repo.clone(),
        mount_point: a.mount_point.clone().filter(|m| !m.is_empty()),
    }))?;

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
    let autolaunch = app.autolaunch();
    if req.autostart != autolaunch.is_enabled().unwrap_or(false) {
        let r = if req.autostart { autolaunch.enable() } else { autolaunch.disable() };
        r.map_err(|e| CmdError::new("error", format!("não foi possível alterar o início automático: {e}")))?;
    }

    s.tray_on_close = req.tray_on_close;
    save(&app, &s)?;
    if remove { forget_password(&req.path); }
    Ok(())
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
    let prefs = load(&app);
    let state = app.state::<AppState>();
    let mut errors = Vec::new();
    for a in prefs.entries() {
        let r: CmdResult<()> = async {
            let pass = stored_password(&a.repo);
            let id = commands::open_inner(&state, a.repo.clone(), pass, None).await?;
            if let Some(mp) = a.mount_point.clone() {
                commands::mount_inner(&state, id, mp)?;
            }
            Ok(())
        }.await;
        if let Err(e) = r {
            errors.push(format!("{}: {}", a.repo, e.message));
        }
    }
    if !errors.is_empty() {
        *state.notice.lock().unwrap() = Some(errors.join("\n"));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_preserves_legacy_and_rejects_conflicting_drives() {
        let mut prefs: Settings = serde_json::from_str(r#"{"autoOpen":{"repo":"telegram","mountPoint":"T:"}}"#).unwrap();
        let other = |point: &str| Some(AutoOpen {repo:"cloud".into(),mount_point:Some(point.into())});
        assert!(prefs.update("cloud",other("t:")).is_err());
        prefs.update("cloud",other("O:")).unwrap();
        let mut prefs: Settings = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(prefs.entries().count(),2);
        prefs.update("telegram",None).unwrap();
        assert_eq!(prefs.entries().next().unwrap().mount_point.as_deref(),Some("O:"));
    }
}
