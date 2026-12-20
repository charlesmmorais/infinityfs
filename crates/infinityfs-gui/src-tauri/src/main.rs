//! `infinityfs-gui`: interface gráfica do InfinityFS (Tauri + React).
//!
//! O backend expõe comandos (repositórios, arquivos, montagem, manutenção) e
//! o estado do monitor de transferências; o frontend em `../src` consulta o
//! estado periodicamente.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod error;
mod files;
mod startup;
mod state;
mod update;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

/// Ícone na bandeja: clique abre a janela; o menu abre ou sai.
fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = tray_menu(app, "Abrir o InfinityFS", "Sair")?;
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("InfinityFS")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => startup::show_main(app),
            "quit" => quit_app(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                startup::show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn tray_menu(app: &AppHandle, open: &str, quit: &str) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(app, "open", open, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit, true, None::<&str>)?;
    Menu::with_items(app, &[&open, &PredefinedMenuItem::separator(app)?, &quit])
}

/// Textos do menu da bandeja no idioma escolhido na interface.
#[tauri::command]
fn set_tray_labels(app: AppHandle, open: String, quit: String) -> Result<(), String> {
    let menu = tray_menu(&app, &open, &quit).map_err(|e| e.to_string())?;
    if let Some(tray) = app.tray_by_id("main") {
        tray.set_menu(Some(menu)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Sair: com um repositório aberto, a interface desmonta, espera os envios e
/// faz o backup antes (e depois chama `exit_app`).
fn quit_app(app: &AppHandle) {
    if app.state::<state::AppState>().has_session() {
        startup::show_main(app);
        let _ = app.emit("close-requested", ());
    } else {
        app.exit(0);
    }
}

fn main() {
    if update::dispatch().unwrap_or(false) { return; }
    let _instance = update::instance_guard();
    // Um runtime Tokio multithread próprio: a camada virtual usa `block_on`
    // a partir das threads do WinFsp/FUSE e de `spawn_blocking`.
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime do Tokio");
    tauri::async_runtime::set(rt.handle().clone());

    tauri::Builder::default()
        // Uma segunda execução (atalho, menu Iniciar) só traz a janela da primeira.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| startup::show_main(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![startup::AUTOSTART_ARG]),
        ))
        .manage(state::AppState::default())
        .invoke_handler(tauri::generate_handler![
            commands::list_repos,
            commands::create_repo,
            commands::onedrive_login,
            commands::open_repo,
            commands::close_repo,
            commands::sessions,
            commands::close_all,
            commands::telegram_login_start,
            commands::telegram_login_answer,
            commands::telegram_login_cancel,
            commands::telegram_chats,
            commands::migrate_repo,
            commands::status,
            commands::list_dir,
            commands::mkdir,
            commands::rename,
            commands::delete,
            commands::upload,
            commands::download,
            commands::mount_points,
            commands::mount,
            commands::unmount,
            commands::backup_now,
            commands::verify,
            commands::gc,
            commands::clear_cache,
            commands::file_versions,
            commands::deleted_files,
            commands::restore_version,
            commands::delete_version,
            commands::purge_deleted,
            commands::download_version,
            commands::version_policy,
            commands::set_version_policy,
            commands::sync_folder,
            startup::startup_settings,
            startup::set_startup,
            startup::take_notice,
            update::update_info,
            update::update_ready,
            update::check_update,
            update::stage_update,
            update::undo_update,
            set_tray_labels,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            build_tray(&handle)?;
            // Pelo início automático, começa só na bandeja.
            if !std::env::args().any(|a| a == startup::AUTOSTART_ARG) {
                startup::show_main(&handle);
            }
            if !update::is_child() {
                tauri::async_runtime::spawn(startup::auto_open(handle));
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Fechar a janela: vai para a bandeja (a unidade continua montada)
            // ou, se o usuário preferir, sai. Com um repositório aberto, o
            // frontend conduz a saída (desmontar, esperar envios, backup) e
            // depois chama `exit_app`.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if startup::load(window.app_handle()).tray_on_close {
                    api.prevent_close();
                    let _ = window.hide();
                    return;
                }
                let state = window.state::<state::AppState>();
                if state.has_session() {
                    api.prevent_close();
                    let _ = window.emit("close-requested", ());
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("erro ao iniciar a interface do InfinityFS");
}
