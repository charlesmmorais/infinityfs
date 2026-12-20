//! `infinityfs`: linha de comando do InfinityFS.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use infinityfs_app::sync::{SyncAction, SyncMode, SyncOptions};
use infinityfs_app::{
    default_repo, fmt_time, human, BackendConfig, S3Settings, TelegramNotAuthorized, WebDavSettings, CACHE_DIR, DB_FILE,
    MACHINE_KEYS,
};
#[cfg(feature = "telegram")]
use infinityfs_app::SESSION_FILE;
use infinityfs_core::engine::DEFAULT_CHUNK_SIZE;
use infinityfs_core::{
    normalize_path, restore_index, BackupOutcome, Chunker, Engine, EngineOptions, Error as CoreError, MetadataStore, RepoLock,
    StorageBackend, VersionPolicy,
};

#[derive(Parser)]
#[command(name = "infinityfs", version, about = "Sistema de arquivos virtual, criptografado e independente de provedor")]
struct Cli {
    /// Pasta do repositório (índice SQLite, sessão do Telegram).
    #[arg(long, global = true, env = "INFINITYFS_REPO")]
    repo: Option<PathBuf>,

    /// Não enviar o backup do índice ao backend após alterações.
    #[arg(long, global = true)]
    no_backup: bool,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum BackendKind {
    Local,
    #[cfg(feature = "telegram")]
    Telegram,
    /// AWS S3 ou compatível (Backblaze B2, Cloudflare R2, MinIO, Wasabi…).
    #[cfg(feature = "http")]
    S3,
    /// WebDAV (Nextcloud, ownCloud, NAS…).
    #[cfg(feature = "http")]
    Webdav,
    #[cfg(feature = "http")]
    Onedrive,
}

/// Onde ficam os blocos. Cada backend usa só as opções marcadas com o nome dele.
#[derive(clap::Args, Default)]
struct BackendArgs {
    /// [onedrive] ID público opcional para substituir o registro padrão do InfinityFS.
    #[cfg(feature = "http")]
    #[arg(long, env = "INFINITYFS_ONEDRIVE_CLIENT_ID")]
    client_id: Option<String>,
    /// [onedrive] Nome da pasta remota dentro de Apps/InfinityFS.
    #[cfg(feature = "http")]
    #[arg(long)]
    folder: Option<String>,
    /// [local] Pasta dos blocos.
    #[arg(long)]
    path: Option<PathBuf>,
    /// [telegram] api_id obtido em https://my.telegram.org.
    #[arg(long, env = "TG_API_ID")]
    api_id: Option<i32>,
    /// [telegram] Destino: "me" (Mensagens Salvas), "@canal", o id de um canal
    /// privado (veja `telegram-chats`) ou "new" / "new:Nome" para criar um canal
    /// privado novo (sem nome, "InfinityFS").
    #[arg(long, allow_hyphen_values = true)]
    target: Option<String>,
    /// [s3] Nome do bucket.
    #[arg(long)]
    bucket: Option<String>,
    /// [s3] URL do serviço compatível (ex.: https://s3.us-west-004.backblazeb2.com,
    /// https://<conta>.r2.cloudflarestorage.com, http://localhost:9000). Omita para a AWS.
    #[arg(long)]
    endpoint: Option<String>,
    /// [s3] Região (padrão us-east-1; no R2 use "auto").
    #[arg(long, env = "AWS_REGION")]
    region: Option<String>,
    /// [s3] Pasta dentro do bucket.
    #[arg(long)]
    prefix: Option<String>,
    /// [s3] Endereça o bucket pelo nome do host (bucket.servidor) em vez do caminho
    /// (servidor/bucket). O padrão é pelo caminho quando há --endpoint.
    #[arg(long)]
    virtual_hosted: bool,
    /// [s3] Chave de acesso (access key id).
    #[arg(long, env = "AWS_ACCESS_KEY_ID", hide_env_values = true)]
    access_key: Option<String>,
    /// [s3] Chave secreta (se omitida, é pedida).
    #[arg(long, env = "AWS_SECRET_ACCESS_KEY", hide_env_values = true)]
    secret_key: Option<String>,
    /// [webdav] URL da pasta, ex.: https://nuvem.exemplo.com/remote.php/dav/files/ana/InfinityFS.
    #[arg(long)]
    url: Option<String>,
    /// [webdav] Usuário.
    #[arg(long, env = "INFINITYFS_WEBDAV_USER")]
    user: Option<String>,
    /// [webdav] Senha ou senha de app (se omitida, é pedida).
    #[arg(long, env = "INFINITYFS_WEBDAV_PASSWORD", hide_env_values = true)]
    password: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum SyncModeArg {
    /// Mudanças dos dois lados vão para o outro (inclusive exclusões).
    TwoWay,
    /// Só envia: a pasta local manda.
    Push,
    /// Só baixa: o repositório manda.
    Pull,
}

#[derive(Subcommand)]
enum VersionsCmd {
    /// Lista as versões anteriores de um arquivo.
    List { vpath: String },
    /// Baixa uma versão anterior para um arquivo local.
    Get { id: i64, local: PathBuf },
    /// Volta o arquivo a uma versão anterior (o conteúdo atual vira uma versão).
    Restore {
        id: i64,
        /// Grava a versão neste caminho em vez de substituir o arquivo.
        #[arg(long)]
        to: Option<String>,
    },
    /// Apaga versões (os blocos saem do backend no próximo `gc`).
    Rm {
        #[arg(required = true)]
        ids: Vec<i64>,
    },
    /// Mostra ou muda quantas versões guardar.
    Policy {
        /// Versões por arquivo (0 desliga o versionamento e apaga o histórico).
        #[arg(long)]
        keep: Option<u32>,
        /// Apaga versões mais velhas que isto, em dias (0 = sem limite).
        #[arg(long)]
        max_days: Option<u32>,
    },
}

#[derive(Subcommand)]
enum Cmd {
    /// Cria um repositório novo.
    Init {
        #[arg(long, value_enum)]
        backend: BackendKind,
        #[command(flatten)]
        at: BackendArgs,
        /// Tamanho máximo dos blocos em MiB (com --fixed-chunks, o tamanho exato).
        #[arg(long, default_value_t = (DEFAULT_CHUNK_SIZE / 1024 / 1024) as u32)]
        chunk_mib: u32,
        /// Blocos de tamanho fixo, em vez do corte pelo conteúdo (FastCDC).
        /// Deduplica bem menos quando um arquivo é editado.
        #[arg(long)]
        fixed_chunks: bool,
        /// Nível de compressão zstd (1–22) ou 0 para desativar.
        #[arg(long, default_value_t = 3)]
        compression: i32,
        /// Não cifrar os blocos (NÃO recomendado para backends remotos).
        #[arg(long)]
        no_encryption: bool,
    },
    /// Renovar o acesso à mesma conta e pasta do OneDrive.
    #[cfg(feature = "http")]
    #[command(name = "onedrive-login")]
    OneDriveLogin,
    /// Faz login no Telegram (uma vez por repositório): por QR Code, ou com --phone pelo código.
    #[cfg(feature = "telegram")]
    Login {
        /// Entra pelo código enviado a este telefone (formato internacional, ex.: +5561999999999)
        /// em vez do QR Code.
        #[arg(long)]
        phone: Option<String>,
        /// api_hash obtido em https://my.telegram.org (não é salvo).
        #[arg(long, env = "TG_API_HASH", hide_env_values = true)]
        api_hash: String,
        /// api_id, se o repositório ainda não usa o Telegram (para migrar para ele depois).
        #[arg(long, env = "TG_API_ID")]
        api_id: Option<i32>,
    },
    /// Envia arquivos ou pastas.
    Put {
        /// Arquivos ou pastas locais.
        #[arg(required = true)]
        sources: Vec<PathBuf>,
        /// Pasta virtual de destino.
        #[arg(long, short, default_value = "/")]
        dest: String,
    },
    /// Baixa um arquivo ou pasta virtual.
    Get {
        vpath: String,
        /// Destino local (padrão: pasta atual).
        local: Option<PathBuf>,
    },
    /// Lista arquivos.
    Ls {
        #[arg(default_value = "/")]
        prefix: String,
        /// Mostra hash e datas.
        #[arg(long, short)]
        long: bool,
    },
    /// Remove arquivos do índice (use `gc` para liberar os blocos no backend).
    Rm {
        #[arg(required = true)]
        vpaths: Vec<String>,
    },
    /// Move/renomeia um arquivo virtual.
    Mv { src: String, dst: String },
    /// Mostra estatísticas do repositório.
    Info,
    /// Baixa e confere a integridade de todos os blocos.
    Verify {
        #[arg(default_value = "/")]
        prefix: String,
    },
    /// Apaga do backend os blocos que não são mais usados.
    Gc,
    /// Cria uma pasta virtual.
    Mkdir { vpath: String },
    /// Envia ao backend um backup cifrado do índice (feito automaticamente após alterações).
    Backup {
        /// Envia mesmo que nada tenha mudado.
        #[arg(long)]
        force: bool,
    },
    /// Reconstrói o índice a partir do backup no backend (só precisa do backend e da senha).
    Restore {
        /// Backend onde estão os dados. Pode ser omitido ao repetir o comando após o `login`.
        #[arg(long, value_enum)]
        backend: Option<BackendKind>,
        #[command(flatten)]
        at: BackendArgs,
        /// Substitui um índice existente (o atual é renomeado para index.db.bak-<data>).
        #[arg(long)]
        force: bool,
    },
    /// Monta o repositório: unidade do Windows (WinFsp) ou pasta no Linux (FUSE) ou no macOS (macFUSE).
    #[cfg(all(any(windows, target_os = "linux", all(target_os = "macos", feature = "macfuse")), feature = "mount"))]
    Mount {
        /// Windows: letra da unidade (padrão T:) ou pasta inexistente.
        /// Linux/macOS: pasta vazia existente (obrigatória).
        mount_point: Option<String>,
        /// Nome exibido no Explorer.
        #[cfg(windows)]
        #[arg(long, default_value = "InfinityFS")]
        label: String,
        /// Permite acesso a outros usuários (no Linux, exige `user_allow_other` em /etc/fuse.conf).
        #[cfg(unix)]
        #[arg(long)]
        allow_other: bool,
        #[command(flatten)]
        cache: CacheArgs,
    },
    /// Lista os canais e grupos da conta do Telegram (para usar um canal privado como destino).
    #[cfg(feature = "telegram")]
    TelegramChats {
        /// api_id, se o repositório ainda não usa o Telegram.
        #[arg(long, env = "TG_API_ID")]
        api_id: Option<i32>,
    },
    /// Muda o destino dos blocos (outro chat do Telegram, outra pasta ou outro
    /// backend), copiando tudo. Pode ser interrompida e retomada.
    Migrate {
        #[arg(long, value_enum)]
        backend: BackendKind,
        #[command(flatten)]
        at: BackendArgs,
        /// Depois de concluir, apaga do destino antigo os blocos e os backups do índice.
        #[arg(long)]
        delete_old: bool,
    },
    /// Sincroniza uma pasta local com uma pasta do repositório.
    Sync {
        /// Pasta local.
        local: PathBuf,
        /// Pasta do repositório (padrão: /<nome da pasta local>).
        vdir: Option<String>,
        #[arg(long, value_enum, default_value = "two-way")]
        mode: SyncModeArg,
        /// [push/pull] Apaga no destino o que não existe na origem.
        #[arg(long)]
        delete: bool,
        /// Só mostra o que seria feito.
        #[arg(long)]
        dry_run: bool,
        /// Repete a cada N segundos, até Ctrl+C.
        #[arg(long, value_name = "SEGUNDOS")]
        every: Option<u64>,
    },
    /// Versões anteriores de arquivos (substituídos ou apagados).
    Versions {
        #[command(subcommand)]
        cmd: VersionsCmd,
    },
    /// Lista os arquivos apagados que ainda podem ser recuperados.
    Trash {
        #[arg(default_value = "/")]
        prefix: String,
        /// Apaga de vez o histórico desses arquivos (os blocos saem no próximo `gc`).
        #[arg(long)]
        empty: bool,
    },
    /// Mostra ou esvazia o cache de blocos em disco.
    Cache {
        /// Apaga todos os blocos guardados no cache.
        #[arg(long)]
        clear: bool,
    },
}

#[derive(clap::Args)]
#[cfg_attr(not(all(any(windows, target_os = "linux", all(target_os = "macos", feature = "macfuse")), feature = "mount")), allow(dead_code))]
struct CacheArgs {
    /// Cache de blocos decifrados em memória, em MiB.
    #[arg(long, default_value_t = 256)]
    cache_mib: usize,
    /// Cache em disco de blocos (cifrados), em MiB; 0 desativa.
    #[arg(long, default_value_t = 4096)]
    disk_cache_mib: u64,
    /// Blocos a baixar adiantado em leituras sequenciais (streaming); 0 desativa.
    #[arg(long, default_value_t = 2)]
    readahead: usize,
}

#[tokio::main]
async fn main() {
    utf8_console();
    if let Err(e) = run(Cli::parse()).await {
        eprintln!("erro: {e:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let repo = cli.repo.unwrap_or_else(default_repo);
    let backup = !cli.no_backup;
    match cli.cmd {
        Cmd::Init { backend, at, chunk_mib, fixed_chunks, compression, no_encryption } => {
            if infinityfs_app::summarize(&repo).is_ok_and(|s| s.initialized) {
                bail!("já existe um repositório em {}", repo.display());
            }
            let cfg = backend_config(backend, at, false).await?;
            let passphrase = if no_encryption {
                eprintln!("aviso: repositório SEM criptografia: o provedor poderá ler seus arquivos.");
                None
            } else {
                Some(new_passphrase()?)
            };
            let opts = EngineOptions {
                chunk_size: chunk_mib as usize * 1024 * 1024,
                chunker: if fixed_chunks { Chunker::Fixed } else { Chunker::FastCdc },
                compression_level: (compression > 0).then_some(compression),
            };
            let engine = infinityfs_app::create_repo(&repo, &cfg, passphrase.as_deref(), opts).await?;
            println!(
                "Repositório criado em {} (backend: {}, criptografia: {}, {})",
                repo.display(),
                engine.backend_name(),
                if engine.encrypted() { "AES-256-GCM" } else { "desativada" },
                chunk_label(engine.chunker(), engine.chunk_size())
            );
            if engine.backend_name() == "telegram" {
                if let Some(loc) = infinityfs_app::summarize(&repo)?.location.filter(|l| l.starts_with("canal novo")) {
                    println!("Destino: {loc}.");
                }
                println!("Próximo passo: {} login", cmd(&repo));
            }
        }

        #[cfg(feature = "http")]
        Cmd::OneDriveLogin => {
            let _lock = RepoLock::acquire(&repo)?;
            let BackendConfig::OneDrive { client, folder, id } = infinityfs_app::read_backend_config(&open_meta(&repo)?)? else {
                bail!("o repositório não usa OneDrive");
            };
            infinityfs_backends::onedrive::authorize(&client, &folder, Some(&id), microsoft_code).await?;
            println!("Sessão Microsoft renovada.");
        }
        #[cfg(feature = "telegram")]
        Cmd::Login { phone, api_hash, api_id } => {
            let tg = infinityfs_app::telegram_for(&repo, api_id).await?;
            if tg.is_authorized().await? {
                println!("Já existe uma sessão ativa neste repositório.");
                return Ok(());
            }
            let ask_password = |hint: Option<&str>| {
                let msg = format!("Senha da verificação em duas etapas{}: ", hint.map(|h| format!(" (dica: {h})")).unwrap_or_default());
                rpassword::prompt_password(msg).unwrap_or_default()
            };
            let who = match phone {
                Some(phone) => {
                    tg.login(&phone, &api_hash, || prompt("Código recebido no Telegram: ").unwrap_or_default(), ask_password)
                        .await?
                }
                None => {
                    let show = |url: &str, expires: i64| {
                        let secs = expires - chrono_now();
                        match infinityfs_app::qr_text(url) {
                            Ok(qr) => println!("
{qr}"),
                            Err(e) => println!("
(não foi possível desenhar o QR Code: {e})
{url}"),
                        }
                        println!(
                            "No celular: Telegram › Configurações › Dispositivos › Conectar dispositivo, e aponte a câmera                              para o código acima (válido por {secs} s; um novo aparece sozinho)."
                        );
                        println!("Sem câmera? Rode com --phone +55... para entrar pelo código.");
                    };
                    tg.login_qr(&api_hash, show, ask_password, || false).await?
                }
            };
            println!("Login feito como {who}. A sessão foi salva em {}", repo.join(SESSION_FILE).display());
            println!("Atenção: esse arquivo dá acesso total à sua conta do Telegram. Proteja-o.");
        }

        Cmd::Put { sources, dest } => {
            let _lock = RepoLock::acquire(&repo)?;
            let engine = open_engine(&repo).await?;
            let dest = normalize_path(&dest)?;
            for src in sources {
                let files = collect_files(&src)?;
                let base = if src.is_dir() { src.clone() } else { src.parent().map(Path::to_path_buf).unwrap_or_default() };
                let prefix = if src.is_dir() {
                    join_vpath(&dest, &src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                } else {
                    dest.clone()
                };
                for file in files {
                    let rel = file.strip_prefix(&base).unwrap_or(&file);
                    let rel = if src.is_dir() { rel.to_path_buf() } else { PathBuf::from(file.file_name().unwrap_or_default()) };
                    let vpath = join_vpath(&prefix, &rel.to_string_lossy());
                    print!("{} -> {} ... ", file.display(), vpath);
                    std::io::stdout().flush().ok();
                    let (entry, st) = engine.put_file(&file, &vpath).await.with_context(|| format!("enviando {}", file.display()))?;
                    println!(
                        "{} ({} blocos, {} reaproveitados, {} enviados)",
                        human(entry.size),
                        st.chunks,
                        st.deduplicated,
                        human(st.uploaded_bytes)
                    );
                }
            }
            auto_backup(&engine, backup).await;
        }

        Cmd::Get { vpath, local } => {
            let engine = open_engine(&repo).await?;
            let vpath = normalize_path(&vpath)?;
            let local = local.unwrap_or_else(|| PathBuf::from("."));
            let entries = engine.list(&vpath)?;
            if entries.is_empty() {
                bail!("nada encontrado em {vpath}");
            }
            let single = entries.len() == 1 && entries[0].path == vpath;
            for e in entries {
                let target = if single {
                    if local.is_dir() { local.join(file_name(&e.path)) } else { local.clone() }
                } else {
                    // Preserva a estrutura relativa à pasta pedida, sob uma pasta com o nome dela.
                    let rel = e.path.strip_prefix(&vpath).unwrap_or(&e.path).trim_start_matches('/');
                    let root = if vpath == "/" { local.clone() } else { local.join(file_name(&vpath)) };
                    safe_join(&root, rel)?
                };
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                print!("{} -> {} ... ", e.path, target.display());
                std::io::stdout().flush().ok();
                engine.get_file(&e.path, &target).await.with_context(|| format!("baixando {}", e.path))?;
                println!("{} ok", human(e.size));
            }
        }

        Cmd::Ls { prefix, long } => {
            let meta = open_meta(&repo)?;
            let files = meta.list_files(&prefix)?;
            for f in &files {
                if long {
                    println!("{:>10}  {}  {}  {}", human(f.size), &f.sha256[..12], fmt_time(f.modified), f.path);
                } else {
                    println!("{:>10}  {}", human(f.size), f.path);
                }
            }
            let total: u64 = files.iter().map(|f| f.size).sum();
            println!("{} arquivo(s), {}", files.len(), human(total));
        }

        Cmd::Rm { vpaths } => {
            let _lock = RepoLock::acquire(&repo)?;
            let engine = open_engine(&repo).await?;
            for v in vpaths {
                if engine.meta().delete_file(&v)? {
                    println!("removido: {}", normalize_path(&v)?);
                } else {
                    eprintln!("não encontrado: {v}");
                }
            }
            if engine.version_policy()?.keep > 0 {
                println!("Os arquivos removidos podem ser recuperados com `infinityfs trash` enquanto a retenção de versões permitir.");
            } else {
                println!("Rode `infinityfs gc` para liberar os blocos no backend.");
            }
            auto_backup(&engine, backup).await;
        }

        Cmd::Mv { src, dst } => {
            let _lock = RepoLock::acquire(&repo)?;
            let engine = open_engine(&repo).await?;
            engine.meta().move_file(&src, &dst)?;
            println!("{} -> {}", normalize_path(&src)?, normalize_path(&dst)?);
            auto_backup(&engine, backup).await;
        }

        Cmd::Info => {
            let meta = open_meta(&repo)?;
            let s = meta.stats()?;
            let backend = meta.get_meta_str("backend")?.unwrap_or_default();
            println!("Repositório:    {}", repo.display());
            println!("Backend:        {backend}");
            match backend.as_str() {
                "local" => println!("  pasta:        {}", meta.get_meta_str("local.path")?.unwrap_or_default()),
                "telegram" => println!("  destino:      {}", meta.get_meta_str("telegram.target")?.unwrap_or_default()),
                "s3" | "webdav" | "onedrive" => {
                    if let Some(loc) = infinityfs_app::summarize(&repo)?.location {
                        println!("  destino:      {loc}");
                    }
                }
                _ => {}
            }
            println!("Criptografia:   {}", if Engine::is_encrypted(&meta)? { "AES-256-GCM" } else { "desativada" });
            println!("Compressão:     zstd {}", meta.get_meta_str("compression_level")?.unwrap_or_default());
            let chunker = match meta.get_meta_str("chunker")? {
                Some(c) => c.parse()?,
                None => Chunker::Fixed,
            };
            let chunk_size = meta.get_meta_str("chunk_size")?.and_then(|c| c.parse().ok()).unwrap_or(DEFAULT_CHUNK_SIZE);
            println!("Blocos:         {}", chunk_label(chunker, chunk_size));
            println!("Arquivos:       {} ({})", s.files, human(s.logical_bytes));
            println!("Blocos únicos:  {} ({})", s.chunks, human(s.unique_bytes));
            println!("No backend:     {}", human(s.stored_bytes));
            if s.logical_bytes > 0 && s.stored_bytes < s.logical_bytes {
                println!("Economia:       {:.1}%", 100.0 * (1.0 - s.stored_bytes as f64 / s.logical_bytes as f64));
            }
            let policy = meta.version_policy()?;
            if policy.keep == 0 {
                println!("Versões:        desativado");
            } else {
                println!(
                    "Versões:        {} guardada(s) ({}); até {} por arquivo{}",
                    s.versions,
                    human(s.version_bytes),
                    policy.keep,
                    if policy.max_days > 0 { format!(", por até {} dia(s)", policy.max_days) } else { String::new() }
                );
            }
            match meta.get_meta_str("backup.last_created")? {
                Some(ts) => {
                    let n = meta.get_meta_str("backup.manifest")?.unwrap_or_default().lines().filter(|l| l.starts_with("snapshot\t")).count();
                    println!("Backup índice:  {} UTC ({n} snapshot(s) guardado(s) no backend)", fmt_time(ts.parse().unwrap_or(0)));
                }
                None => println!("Backup índice:  nenhum (rode `infinityfs backup`)"),
            }
        }

        Cmd::Verify { prefix } => {
            let engine = open_engine(&repo).await?;
            let r = engine.verify(&prefix).await?;
            println!("{} arquivo(s), {} bloco(s), {} conferidos", r.files_checked, r.chunks_checked, human(r.bytes_checked));
            for (path, err) in &r.failures {
                println!("FALHA {path}: {err}");
            }
            if !r.ok() {
                bail!("{} arquivo(s) com problema", r.failures.len());
            }
            println!("Tudo íntegro.");
        }

        Cmd::Gc => {
            let _lock = RepoLock::acquire(&repo)?;
            let engine = open_engine(&repo).await?;
            let (n, bytes) = engine.gc().await?;
            println!("{n} bloco(s) removido(s), {} liberados no backend", human(bytes));
            auto_backup(&engine, backup).await;
        }

        Cmd::Mkdir { vpath } => {
            let _lock = RepoLock::acquire(&repo)?;
            let engine = open_engine(&repo).await?;
            let d = engine.meta().mkdir(&vpath)?;
            println!("pasta criada: {}", d.path);
            auto_backup(&engine, backup).await;
        }

        Cmd::Backup { force } => {
            let _lock = RepoLock::acquire(&repo)?;
            let engine = open_engine(&repo).await?;
            match engine.backup_index(force).await? {
                BackupOutcome::Unchanged => println!("O índice não mudou desde o último backup (use --force para enviar mesmo assim)."),
                BackupOutcome::Uploaded(s) => {
                    println!("Backup do índice enviado: snapshot {} ({}, {} parte(s)).", s.id, human(s.size), s.parts.len())
                }
            }
            if let Some(st) = engine.backup_status()? {
                println!("{} snapshot(s) guardado(s) no backend:", st.snapshots.len());
                for s in &st.snapshots {
                    println!("  {}  {} UTC  {}", s.id, fmt_time(s.created), human(s.size));
                }
            }
        }

        Cmd::Restore { backend, at, force } => {
            restore(&repo, backend, at, force).await?;
        }

        #[cfg(all(windows, feature = "mount"))]
        Cmd::Mount { mount_point, label, cache } => {
            let mut target = infinityfs_app::mount::MountTarget::new(mount_point.unwrap_or_else(|| "T:".into()));
            target.label = label;
            mount(&repo, target, cache, backup).await?;
        }

        #[cfg(all(any(target_os = "linux", all(target_os = "macos", feature = "macfuse")), feature = "mount"))]
        Cmd::Mount { mount_point, allow_other, cache } => {
            let Some(mount_point) = mount_point else {
                bail!("informe a pasta onde montar, ex.: infinityfs mount ~/InfinityFS");
            };
            let mut target = infinityfs_app::mount::MountTarget::new(mount_point);
            target.allow_other = allow_other;
            mount(&repo, target, cache, backup).await?;
        }

        #[cfg(feature = "telegram")]
        Cmd::TelegramChats { api_id } => {
            let tg = infinityfs_app::telegram_for(&repo, api_id).await?;
            if !tg.is_authorized().await? {
                bail!("sessão do Telegram não autorizada: rode `{} login`", cmd(&repo));
            }
            let chats = tg.list_chats().await?;
            if chats.is_empty() {
                println!("Nenhum canal ou grupo. Crie um canal privado no app do Telegram e rode de novo.");
            }
            for c in &chats {
                println!(
                    "{:>16}  {:<5}  {}{}{}",
                    c.id,
                    c.kind,
                    c.title,
                    c.username.as_ref().map(|u| format!("  (@{u}, público)")).unwrap_or_default(),
                    if c.can_post { "" } else { "  [sem permissão para publicar]" }
                );
            }
            if !chats.is_empty() {
                println!("
Para usar um deles: {} migrate --backend telegram --target=<id>", cmd(&repo));
            }
        }

        Cmd::Migrate { backend, mut at, delete_old } => {
            let _lock = RepoLock::acquire(&repo)?;
            let current = infinityfs_app::read_backend_config(&open_meta(&repo)?)?;
            if let BackendConfig::Telegram { api_id, .. } = &current {
                at.api_id = at.api_id.or(Some(*api_id));
            }
            #[cfg(feature = "telegram")]
            if matches!(backend, BackendKind::Telegram) && at.target.is_none() {
                bail!("informe o destino: --target=<id> (veja `{} telegram-chats`) ou --target @canal", cmd(&repo));
            }
            let new = backend_config(backend, at, false).await?;
            if let Some(dest) = infinityfs_app::migrate::pending_migration(&repo)? {
                println!("Retomando a migração para {dest}.");
            }
            let last = std::sync::Mutex::new(std::time::Instant::now());
            let r = infinityfs_app::migrate::migrate(&repo, &new, read_passphrase, delete_old, |p| {
                let mut last = last.lock().unwrap();
                if p.done == p.total || last.elapsed() >= std::time::Duration::from_secs(1) {
                    *last = std::time::Instant::now();
                    print!("
{}/{} bloco(s) copiado(s), {}   ", p.done, p.total, human(p.bytes));
                    std::io::stdout().flush().ok();
                }
            })
            .await
            .map_err(|e| login_hint(&repo, e))?;
            println!();
            println!(
                "Migração concluída: {} bloco(s){}. O repositório agora usa o novo destino e o backup do índice foi enviado para lá.",
                r.copied,
                if r.forwarded { " encaminhados dentro do Telegram" } else { " copiados" }
            );
            if delete_old {
                println!("Destino antigo: {} item(ns) apagado(s), {} falha(s).", r.deleted_old, r.delete_failures);
            } else {
                println!("Os dados antigos continuam no destino anterior (apague-os manualmente se quiser liberar espaço).");
            }
        }

        Cmd::Sync { local, vdir, mode, delete, dry_run, every } => {
            let vdir = match vdir {
                Some(v) => normalize_path(&v)?,
                None => {
                    let abs = std::path::absolute(&local)?;
                    let name = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if name.is_empty() {
                        bail!("informe a pasta do repositório: infinityfs sync <pasta local> /<pasta>");
                    }
                    normalize_path(&name)?
                }
            };
            let mode = match mode {
                SyncModeArg::TwoWay => SyncMode::TwoWay,
                SyncModeArg::Push => SyncMode::Push,
                SyncModeArg::Pull => SyncMode::Pull,
            };
            if delete && mode == SyncMode::TwoWay {
                eprintln!("aviso: --delete só vale para --mode push/pull (no modo two-way exclusões sempre são sincronizadas).");
            }
            let _lock = RepoLock::acquire(&repo)?;
            let engine = open_engine(&repo).await?;
            let opts = SyncOptions { mode, delete, dry_run };
            println!(
                "Sincronizando {} {} {vdir}{}",
                local.display(),
                match mode {
                    SyncMode::TwoWay => "<->",
                    SyncMode::Push => "->",
                    SyncMode::Pull => "<-",
                },
                if dry_run { " (simulação: nada será alterado)" } else { "" }
            );
            loop {
                let r = infinityfs_app::sync::sync(&engine, &repo, &local, &vdir, opts, |a: &SyncAction| {
                    println!("  {}", a.describe());
                })
                .await?;
                for (rel, err) in &r.failures {
                    eprintln!("  FALHA {rel}: {err}");
                }
                println!(
                    "{} ação(ões), {} arquivo(s) sem mudança, {} enviados, {} baixados{}",
                    r.actions.len(),
                    r.unchanged,
                    human(r.uploaded_bytes),
                    human(r.downloaded_bytes),
                    if r.failures.is_empty() { String::new() } else { format!(", {} falha(s)", r.failures.len()) }
                );
                if !dry_run && !r.actions.is_empty() {
                    auto_backup(&engine, backup).await;
                }
                let Some(secs) = every else {
                    if !r.failures.is_empty() {
                        bail!("{} arquivo(s) não sincronizado(s)", r.failures.len());
                    }
                    break;
                };
                tokio::select! {
                    _ = shutdown_signal() => break,
                    _ = tokio::time::sleep(std::time::Duration::from_secs(secs.max(1))) => {}
                }
            }
        }

        Cmd::Versions { cmd: vcmd } => match vcmd {
            VersionsCmd::List { vpath } => {
                let meta = open_meta(&repo)?;
                let vpath = normalize_path(&vpath)?;
                if let Some(f) = meta.get_file(&vpath)? {
                    println!("{:>6}  {:>10}  {}  versão em uso", "atual", human(f.size), fmt_time(f.modified));
                }
                let versions = meta.list_versions(&vpath)?;
                for v in &versions {
                    println!(
                        "{:>6}  {:>10}  {}  {} em {}",
                        v.id,
                        human(v.size),
                        fmt_time(v.modified),
                        if v.deleted { "apagado" } else { "substituído" },
                        fmt_time(v.archived)
                    );
                }
                if versions.is_empty() {
                    println!("Nenhuma versão anterior de {vpath}.");
                } else {
                    println!("Para voltar a uma delas: {} versions restore <id>", cmd(&repo));
                }
            }
            VersionsCmd::Get { id, local } => {
                let engine = open_engine(&repo).await?;
                let v = engine.meta().get_version(id)?.ok_or_else(|| anyhow!("versão {id} não encontrada"))?;
                let dest = if local.is_dir() { local.join(file_name(&v.path)) } else { local };
                engine.get_version_file(id, &dest).await?;
                println!("{} (versão {id}, {}) -> {}", v.path, human(v.size), dest.display());
            }
            VersionsCmd::Restore { id, to } => {
                let _lock = RepoLock::acquire(&repo)?;
                let engine = open_engine(&repo).await?;
                let e = engine.restore_version(id, to.as_deref())?;
                println!("{} restaurado ({}).", e.path, human(e.size));
                auto_backup(&engine, backup).await;
            }
            VersionsCmd::Rm { ids } => {
                let _lock = RepoLock::acquire(&repo)?;
                let engine = open_engine(&repo).await?;
                for id in ids {
                    if engine.delete_version(id)? {
                        println!("versão {id} apagada");
                    } else {
                        eprintln!("versão {id} não encontrada");
                    }
                }
                println!("Rode `infinityfs gc` para liberar os blocos no backend.");
                auto_backup(&engine, backup).await;
            }
            VersionsCmd::Policy { keep, max_days } => {
                let current = open_meta(&repo)?.version_policy()?;
                if keep.is_none() && max_days.is_none() {
                    println!(
                        "Versões guardadas por arquivo: {}{}",
                        current.keep,
                        if current.max_days > 0 { format!(", por até {} dia(s)", current.max_days) } else { String::new() }
                    );
                } else {
                    let _lock = RepoLock::acquire(&repo)?;
                    let engine = open_engine(&repo).await?;
                    let p = VersionPolicy { keep: keep.unwrap_or(current.keep), max_days: max_days.unwrap_or(current.max_days) };
                    let n = engine.set_version_policy(p)?;
                    println!("Retenção: {} versão(ões) por arquivo{}.", p.keep, if p.max_days > 0 { format!(", até {} dia(s)", p.max_days) } else { String::new() });
                    if n > 0 {
                        println!("{n} versão(ões) fora da retenção apagada(s); rode `infinityfs gc` para liberar o espaço.");
                    }
                    auto_backup(&engine, backup).await;
                }
            }
        },

        Cmd::Trash { prefix, empty } => {
            let deleted = open_meta(&repo)?.list_deleted(&prefix)?;
            if empty {
                let _lock = RepoLock::acquire(&repo)?;
                let engine = open_engine(&repo).await?;
                let mut n = 0;
                for v in &deleted {
                    n += engine.meta().delete_versions_of(&v.path)?;
                }
                println!("{} arquivo(s) apagado(s) de vez ({n} versão(ões)). Rode `infinityfs gc` para liberar o espaço.", deleted.len());
                auto_backup(&engine, backup).await;
            } else {
                for v in &deleted {
                    println!("{:>6}  {:>10}  apagado em {}  {}", v.id, human(v.size), fmt_time(v.archived), v.path);
                }
                if deleted.is_empty() {
                    println!("Nenhum arquivo apagado recuperável.");
                } else {
                    println!("Para recuperar: {} versions restore <id>", cmd(&repo));
                }
            }
        }

        Cmd::Cache { clear } => {
            let dir = repo.join(CACHE_DIR);
            if clear {
                let _lock = RepoLock::acquire(&repo)?;
                if dir.exists() {
                    std::fs::remove_dir_all(&dir)?;
                }
                println!("Cache em disco esvaziado ({}).", dir.display());
            } else {
                // Capacidade "infinita" só para contar sem expulsar nada.
                let c = infinityfs_core::DiskCache::open(&dir, u64::MAX)?;
                println!("Cache em disco: {} bloco(s), {} em {}", c.len(), human(c.used()), dir.display());
            }
        }
    }
    Ok(())
}

// ---- unidade virtual ---------------------------------------------------------

#[cfg(all(any(windows, target_os = "linux", all(target_os = "macos", feature = "macfuse")), feature = "mount"))]
async fn mount(repo: &Path, target: infinityfs_app::mount::MountTarget, cache: CacheArgs, backup: bool) -> Result<()> {
    use std::sync::Arc;
    use std::time::Duration;

    let cache = infinityfs_app::CacheSettings {
        memory_mib: cache.cache_mib,
        disk_mib: cache.disk_cache_mib,
        readahead: cache.readahead,
    };
    let _lock = RepoLock::acquire(repo)?;
    let engine = Arc::new(infinityfs_app::apply_cache(open_engine(repo).await?, repo, &cache)?);
    let backend = engine.backend_name().to_owned();
    let vfs = infinityfs_app::start_vfs(engine, repo, &cache, tokio::runtime::Handle::current())?;
    let resumed = vfs.pending_uploads();
    if resumed > 0 {
        println!("Retomando {resumed} envio(s) pendente(s) da última sessão.");
    }

    // O WinFsp/FUSE criam as próprias threads; a montagem em si é síncrona.
    let mounted = tokio::task::block_in_place(|| infinityfs_app::mount::mount(Arc::clone(&vfs), &target))?;
    let mount_point = mounted.mount_point().to_owned();
    println!("InfinityFS montado em {mount_point} (backend: {backend}). Pressione Ctrl+C para desmontar.");
    if cache.disk_mib > 0 {
        println!("Cache em disco: até {} em {}.", human(cache.disk_mib * 1024 * 1024), repo.join(CACHE_DIR).display());
    }
    println!("Arquivos gravados aparecem na hora e são enviados em segundo plano ao serem fechados.");

    // Backup periódico do índice (só envia se algo mudou) e fila de envio.
    let periodic = backup.then(|| infinityfs_app::spawn_periodic_backup(Arc::clone(&vfs)));
    let progress = {
        let vfs = Arc::clone(&vfs);
        tokio::spawn(async move {
            let mut last = usize::MAX;
            loop {
                let n = vfs.pending_uploads();
                if n != last {
                    if n == 0 && last != usize::MAX {
                        println!("Todos os envios concluídos.");
                    } else if n > 0 {
                        println!("{n} arquivo(s) aguardando envio…");
                    }
                    last = n;
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
    };

    shutdown_signal().await?;
    progress.abort();
    if let Some(p) = periodic {
        p.abort();
    }
    println!("Desmontando {mount_point}…");
    tokio::task::block_in_place(|| mounted.unmount());

    // Espera os envios: os dados já estão seguros no disco local (staging) e
    // seriam retomados na próxima montagem, mas é melhor terminar agora.
    loop {
        let n = vfs.pending_uploads();
        if n == 0 {
            break;
        }
        println!("Aguardando {n} envio(s)… (Ctrl+C de novo para sair; eles serão retomados na próxima montagem)");
        tokio::select! {
            _ = shutdown_signal() => break,
            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }
    auto_backup(vfs.engine(), backup).await;
    println!("Desmontado.");
    Ok(())
}

/// Espera Ctrl+C ou, no Linux/Unix, SIGTERM (systemd, `kill`).
#[cfg_attr(not(all(any(windows, target_os = "linux", all(target_os = "macos", feature = "macfuse")), feature = "mount")), allow(dead_code))]
async fn shutdown_signal() -> Result<()> {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r?,
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}

/// No Windows, o console usa a página de código antiga (850/437) por padrão, e
/// o prompt de senha (escrito como bytes UTF-8) aparece com acentos trocados.
#[cfg(windows)]
fn utf8_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleOutputCP(code_page: u32) -> i32;
    }
    // SAFETY: função do Win32 sem pré-condições; falha só é ignorada.
    unsafe {
        SetConsoleOutputCP(65001);
    }
}

#[cfg(not(windows))]
fn utf8_console() {}

// ---- abertura do repositório ------------------------------------------------

/// Como chamar o programa para este repositório nas dicas ao usuário: com
/// `--repo` quando ele não é o padrão (nem vem de `INFINITYFS_REPO`), já que
/// cada repositório tem a própria sessão do Telegram.
fn cmd(repo: &Path) -> String {
    let implicit = std::env::var_os("INFINITYFS_REPO").map(PathBuf::from).unwrap_or_else(default_repo);
    if repo == implicit {
        "infinityfs".into()
    } else {
        format!("infinityfs --repo \"{}\"", repo.display())
    }
}

fn open_meta(repo: &Path) -> Result<MetadataStore> {
    if !repo.join(DB_FILE).exists() {
        bail!("nenhum repositório em {}: rode `{} init` primeiro", repo.display(), cmd(repo));
    }
    infinityfs_app::open_meta(repo)
}

async fn open_engine(repo: &Path) -> Result<Engine> {
    open_meta(repo)?;
    infinityfs_app::open_engine(repo, read_passphrase).await.map_err(|e| login_hint(repo, e))
}

/// Acrescenta a dica de login quando a sessão do Telegram não está autorizada.
fn login_hint(repo: &Path, e: anyhow::Error) -> anyhow::Error {
    if e.is::<TelegramNotAuthorized>() {
        anyhow!("{e}. Rode `{} login`", cmd(repo))
    } else {
        e
    }
}

#[cfg(feature = "http")]
fn microsoft_code(code: &str) -> infinityfs_core::Result<()> {
    eprintln!("Abra https://microsoft.com/devicelogin e informe {code}. Confira o aplicativo e a conta. Não compartilhe o código.");
    Ok(())
}

/// Configuração do backend a partir das opções da linha de comando.
async fn backend_config(kind: BackendKind, at: BackendArgs, _restore: bool) -> Result<BackendConfig> {
    let need = |v: Option<String>, flag: &str| v.filter(|s| !s.trim().is_empty()).ok_or_else(|| anyhow!("{flag} é obrigatório para esse backend"));
    Ok(match kind {
        BackendKind::Local => BackendConfig::Local { path: at.path.ok_or_else(|| anyhow!("--path é obrigatório para o backend local"))? },
        #[cfg(feature = "telegram")]
        BackendKind::Telegram => BackendConfig::Telegram {
            api_id: at.api_id.ok_or_else(|| anyhow!("--api-id (ou TG_API_ID) é obrigatório"))?,
            target: at.target.unwrap_or_else(|| "me".into()),
        },
        #[cfg(feature = "http")]
        BackendKind::S3 => {
            let endpoint = at.endpoint.filter(|e| !e.trim().is_empty());
            let access_key = need(at.access_key, "--access-key (ou AWS_ACCESS_KEY_ID)")?;
            let secret_key = match at.secret_key {
                Some(k) => k,
                None => rpassword::prompt_password("Chave secreta do S3: ")?,
            };
            BackendConfig::S3(S3Settings {
                path_style: endpoint.is_some() && !at.virtual_hosted,
                endpoint,
                region: at.region.unwrap_or_default(),
                bucket: need(at.bucket, "--bucket")?,
                prefix: at.prefix.unwrap_or_default(),
                access_key,
                secret_key,
            })
        }
        #[cfg(feature = "http")]
        BackendKind::Onedrive => {
            let client = infinityfs_app::onedrive_client_id(at.client_id.as_deref());
            let folder = need(at.folder, "--folder")?;
            let id = infinityfs_backends::onedrive::authorize(&client, &folder, _restore.then_some(""), microsoft_code).await?;
            BackendConfig::OneDrive { client, folder, id }
        }
        #[cfg(feature = "http")]
        BackendKind::Webdav => {
            let url = need(at.url, "--url")?;
            let username = at.user.unwrap_or_default();
            let password = match at.password {
                Some(p) => p,
                None if !username.is_empty() => rpassword::prompt_password(format!("Senha do WebDAV para {username}: "))?,
                None => String::new(),
            };
            BackendConfig::WebDav(WebDavSettings { url, username, password })
        }
    })
}

async fn backend_from_meta(repo: &Path, meta: &MetadataStore, connect: bool) -> Result<Box<dyn StorageBackend>> {
    infinityfs_app::backend_from_meta(repo, meta, connect).await.map_err(|e| login_hint(repo, e))
}

/// Backup automático do índice após alterações. Falhas viram aviso: os dados
/// já estão gravados; o backup pode ser refeito depois.
async fn auto_backup(engine: &Engine, enabled: bool) {
    if !enabled {
        return;
    }
    match engine.backup_index(false).await {
        Ok(BackupOutcome::Uploaded(s)) => println!("Backup do índice enviado ao backend ({}).", human(s.size)),
        Ok(BackupOutcome::Unchanged) => {}
        Err(e) => eprintln!("aviso: falha no backup do índice ({e}). Rode `infinityfs backup` mais tarde."),
    }
}

// ---- restauração ------------------------------------------------------------

async fn restore(repo: &Path, kind: Option<BackendKind>, at: BackendArgs, force: bool) -> Result<()> {
    std::fs::create_dir_all(repo)?;
    let _lock = RepoLock::acquire(repo)?;
    let db = repo.join(DB_FILE);

    // Um índice completo existente só é substituído com --force (e é guardado).
    if db.exists() && MetadataStore::open(&db)?.get_meta_str("format_version")?.is_some() {
        if !force {
            bail!("já existe um índice em {}: use --force para substituí-lo (o atual será guardado)", db.display());
        }
        let suffix = format!("bak-{}", infinityfs_core::metadata::now());
        for ext in ["", "-wal", "-shm"] {
            let from = repo.join(format!("{DB_FILE}{ext}"));
            if from.exists() {
                std::fs::rename(&from, repo.join(format!("{DB_FILE}.{suffix}{ext}")))?;
            }
        }
        println!("Índice atual guardado como {DB_FILE}.{suffix}");
    }

    // Índice provisório só com a configuração do backend (permite `login` antes do restore).
    let cfg = MetadataStore::open(&db)?;
    if let Some(kind) = kind {
        infinityfs_app::write_backend_config(&cfg, &backend_config(kind, at, true).await?)?;
    }
    if cfg.get_meta_str("backend")?.is_none() {
        bail!(
            "informe o backend: --backend local --path <pasta>, --backend telegram --api-id <id>, \
             --backend s3 --bucket <nome> ou --backend webdav --url <url>"
        );
    }
    let machine: Vec<(&str, Vec<u8>)> =
        MACHINE_KEYS.iter().filter_map(|k| cfg.get_meta(k).ok().flatten().map(|v| (*k, v))).collect();
    let backend = backend_from_meta(repo, &cfg, true).await.map_err(|e| {
        anyhow!(
            "{e:#}
Depois do login, rode `{} restore` de novo (a configuração do backend já foi salva).",
            cmd(repo)
        )
    })?;
    drop(cfg);

    println!("Procurando o backup do índice no backend {}…", backend.name());
    let tmp = repo.join(format!("{DB_FILE}.restoring"));
    let _ = std::fs::remove_file(&tmp);
    let outcome = match restore_index(backend.as_ref(), None, &tmp).await {
        Err(CoreError::WrongPassphrase) => restore_index(backend.as_ref(), Some(&read_passphrase()?), &tmp).await,
        other => other,
    };
    let outcome = outcome.context("falha na restauração")?;
    drop(backend);

    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(repo.join(format!("{DB_FILE}{ext}")));
    }
    std::fs::rename(&tmp, &db)?;
    let meta = MetadataStore::open(&db)?;
    for (k, v) in &machine {
        meta.set_meta(k, v)?;
    }
    // Snapshots não carregam a fila de envios; sem ela, arquivos que estavam sendo
    // enviados na hora do backup simplesmente não aparecem.
    let st = meta.stats()?;

    for (s, why) in &outcome.skipped {
        eprintln!("aviso: snapshot {} ({} UTC) ignorado: {why}", s.id, fmt_time(s.created));
    }
    println!(
        "Índice restaurado do snapshot de {} UTC: {} arquivo(s), {}.",
        fmt_time(outcome.snapshot.created),
        st.files,
        human(st.logical_bytes)
    );
    println!("Alterações feitas depois desse backup não estão no índice. Confira com `infinityfs verify`.");
    Ok(())
}

// ---- senha -----------------------------------------------------------------

fn read_passphrase() -> Result<String> {
    if let Ok(p) = std::env::var("INFINITYFS_PASSPHRASE") {
        return Ok(p);
    }
    Ok(rpassword::prompt_password("Senha do repositório: ")?)
}

fn new_passphrase() -> Result<String> {
    if let Ok(p) = std::env::var("INFINITYFS_PASSPHRASE") {
        return Ok(p);
    }
    eprintln!("Escolha a senha do repositório. SEM ELA NÃO HÁ COMO RECUPERAR OS ARQUIVOS.");
    let a = rpassword::prompt_password("Nova senha: ")?;
    if a.chars().count() < 12 {
        bail!("use uma senha com pelo menos 12 caracteres");
    }
    let b = rpassword::prompt_password("Repita a senha: ")?;
    if a != b {
        bail!("as senhas não conferem");
    }
    Ok(a)
}

#[cfg_attr(not(feature = "telegram"), allow(dead_code))]
fn chrono_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn prompt(msg: &str) -> Result<String> {
    print!("{msg}");
    std::io::stdout().flush()?;
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    Ok(s.trim().to_owned())
}

// ---- utilidades --------------------------------------------------------------

fn collect_files(src: &Path) -> Result<Vec<PathBuf>> {
    let meta = std::fs::metadata(src).with_context(|| format!("não foi possível ler {}", src.display()))?;
    if meta.is_file() {
        return Ok(vec![src.to_path_buf()]);
    }
    let mut out = Vec::new();
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                out.push(entry.path());
            } // links simbólicos são ignorados de propósito
        }
    }
    out.sort();
    Ok(out)
}

fn join_vpath(base: &str, rel: &str) -> String {
    let rel = rel.replace('\\', "/");
    format!("{}/{}", base.trim_end_matches('/'), rel.trim_start_matches('/'))
}

fn file_name(vpath: &str) -> &str {
    vpath.rsplit('/').next().unwrap_or(vpath)
}

/// Junta um caminho relativo vindo do índice a uma pasta local, recusando
/// qualquer coisa que escape dela.
fn safe_join(root: &Path, rel: &str) -> Result<PathBuf> {
    let mut p = root.to_path_buf();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => bail!("caminho inválido no índice: {rel}"),
            part if part.contains(':') || part.contains('\\') => bail!("caminho inválido no índice: {rel}"),
            part => p.push(part),
        }
    }
    Ok(p)
}

/// Descrição da divisão em blocos, para mensagens.
fn chunk_label(chunker: Chunker, chunk_size: usize) -> String {
    let mib = chunk_size as f64 / (1024.0 * 1024.0);
    match chunker {
        Chunker::FastCdc => format!("blocos de até {mib} MiB, cortados pelo conteúdo (FastCDC)"),
        Chunker::Fixed => format!("blocos fixos de {mib} MiB"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_format() {
        assert_eq!(fmt_time(0), "1970-01-01 00:00");
        assert_eq!(fmt_time(1_796_342_400), "2026-12-04 00:00");
    }

    #[test]
    fn safe_join_blocks_escape() {
        let root = Path::new("out");
        assert!(safe_join(root, "a/../../x").is_err());
        assert!(safe_join(root, "C:/x").is_err());
        assert_eq!(safe_join(root, "a/b.txt").unwrap(), root.join("a").join("b.txt"));
    }

    #[test]
    fn vpath_join() {
        assert_eq!(join_vpath("/", "a/b"), "/a/b");
        assert_eq!(join_vpath("/docs", "x.txt"), "/docs/x.txt");
    }
}
