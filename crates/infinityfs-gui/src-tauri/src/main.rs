//! `infinityfs-gui` — interface gráfica do InfinityFS (Tauri + React).
//!
//! O backend expõe comandos (repositórios, arquivos, montagem, manutenção) e
//! o estado do monitor de transferências; o frontend em `../src` consulta o
//! estado periodicamente.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod error;
mod files;
mod state;

use tauri::{Emitter, Manager, WindowEvent};

fn main() {
    // Um runtime Tokio multithread próprio: a camada virtual usa `block_on`
    // a partir das threads do WinFsp/FUSE e de `spawn_blocking`.
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime do Tokio");
    tauri::async_runtime::set(rt.handle().clone());

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state::AppState::default())
        .invoke_handler(tauri::generate_handler![
            commands::list_repos,
            commands::create_repo,
            commands::open_repo,
            commands::close_repo,
            commands::exit_app,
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
        ])
        .on_window_event(|window, event| {
            // Com um repositório aberto, o frontend conduz o fechamento
            // (desmontar, esperar envios, backup) e depois chama `exit_app`.
            if let WindowEvent::CloseRequested { api, .. } = event {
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
