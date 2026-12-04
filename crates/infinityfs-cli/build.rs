//! Com a feature `mount`, o binário carrega o WinFsp sob demanda (DELAYLOAD):
//! o `infinityfs.exe` abre normalmente mesmo sem o WinFsp instalado, e só o
//! comando `mount` exige o WinFsp.

fn main() {
    #[cfg(windows)]
    if std::env::var_os("CARGO_FEATURE_MOUNT").is_some() {
        winfsp::build::winfsp_link_delayload();
    }
}
