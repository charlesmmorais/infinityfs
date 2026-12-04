//! Gera o contexto do Tauri e, no Windows, carrega o WinFsp sob demanda
//! (DELAYLOAD): a interface abre mesmo sem o WinFsp instalado; só montar
//! uma unidade o exige.

fn main() {
    #[cfg(windows)]
    if std::env::var_os("CARGO_FEATURE_MOUNT").is_some() && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winfsp::build::winfsp_link_delayload();
    }
    tauri_build::build();
}
