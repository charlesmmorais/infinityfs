//! Com a feature `mount`, o binário carrega o WinFsp sob demanda (DELAYLOAD):
//! o `infinityfs.exe` abre normalmente mesmo sem o WinFsp instalado, e só o
//! comando `mount` exige o WinFsp.
//!
//! O script roda no sistema que compila; o que importa é o sistema-alvo
//! (`CARGO_CFG_TARGET_OS`), para que a compilação cruzada funcione.

fn main() {
    #[cfg(windows)]
    if std::env::var_os("CARGO_FEATURE_MOUNT").is_some() && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winfsp::build::winfsp_link_delayload();
    }
}
