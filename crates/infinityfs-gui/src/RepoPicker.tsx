// Tela inicial: escolher, criar ou adicionar um repositório.

import { useCallback, useEffect, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, backendLabel, errorCode, errorMessage, fmtTime, human, RepoInfo } from "./api";
import NewRepoDialog from "./NewRepoDialog";
import LoginDialog from "./LoginDialog";
import MigrateDialog from "./MigrateDialog";
import { Modal, Spinner, useToast } from "./ui";
import logo from "./logo.svg";
import { LanguageSelect } from "./LanguageSelect";
import { t } from "./i18n";

const EXTRA_KEY = "infinityfs.extraRepos";

function loadExtra(): string[] {
  try {
    return JSON.parse(localStorage.getItem(EXTRA_KEY) ?? "[]");
  } catch {
    return [];
  }
}

export default function RepoPicker({ onOpened, updates, opened }: { opened: string[]; onOpened: (id: number) => void; updates: import("react").ReactNode }) {
  const [repos, setRepos] = useState<RepoInfo[] | null>(null);
  const [extra, setExtra] = useState<string[]>(loadExtra);
  const [microsoft, setMicrosoft] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [unlocking, setUnlocking] = useState<RepoInfo | null>(null);
  const [login, setLogin] = useState<{ repo: RepoInfo; apiId?: number } | null>(null);
  const [migrating, setMigrating] = useState<RepoInfo | null>(null);
  const toast = useToast();

  const reload = useCallback(async () => {
    try {
      setRepos(await api.listRepos(extra));
    } catch (e) {
      toast("error", errorMessage(e));
      setRepos([]);
    }
  }, [extra, toast]);

  useEffect(() => {
    reload();
  }, [reload]);

  const addExisting = async () => {
    const dir = await openDialog({ directory: true, title: t("Pasta do repositório (contém index.db)") });
    if (typeof dir !== "string") return;
    const next = Array.from(new Set([...extra, dir]));
    localStorage.setItem(EXTRA_KEY, JSON.stringify(next));
    setExtra(next);
  };

  const forget = (path: string) => {
    const next = extra.filter((p) => p !== path);
    localStorage.setItem(EXTRA_KEY, JSON.stringify(next));
    setExtra(next);
  };

  const openRepo = async (r: RepoInfo, passphrase: string | null) => {
    try {
      const id = await api.openRepo(r.path, passphrase);
      setUnlocking(null);
      onOpened(id);
    } catch (e) {
      const code = errorCode(e);
      if (code === "telegramLogin") {
        setUnlocking(null);
        setLogin({ repo: r });
        toast("info", t("Faça login no Telegram para abrir este repositório."));
      } else if (code === "passphraseRequired") {
        setUnlocking(r);
      } else {
        throw e;
      }
    }
  };

  const available = repos?.filter(r => !opened.includes(r.path)) ?? [];

  return (
    <div className="picker">
      <div className="picker-head">
        <img src={logo} alt="" width={56} height={56} />
        <div>
          <h1>InfinityFS</h1>
          <p className="muted">{t("Sistema de arquivos virtual, criptografado e independente de provedor")}</p>
        </div>
        <span className="grow" />
        {updates}
        <LanguageSelect />
      </div>

      <div className="row between">
        <h2>{t("Repositórios")}</h2>
        <div className="row">
          <button onClick={addExisting}>{t("Adicionar existente…")}</button>
          <button className="primary" onClick={() => setCreating(true)}>
            {t("Novo repositório")}
          </button>
        </div>
      </div>

      {repos === null ? (
        <Spinner />
      ) : available.length === 0 ? (
        <div className="empty">
          <p>{opened.length ? t("Todos os repositórios estão abertos.") : t("Nenhum repositório encontrado.")}</p>
          <p className="muted">{t("Crie um novo ou adicione a pasta de um repositório existente.")}</p>
        </div>
      ) : (
        <div className="cards">
          {available.map((r) => (
            <div key={r.path} className={`card ${r.error ? "bad" : ""}`}>
              <div className="row between">
                <h3>{r.name}</h3>
                <span className={`badge ${r.backend ?? ""}`}>{backendLabel(r.backend)}</span>
              </div>
              <div className="muted small ellipsis" title={r.path}>
                {r.path}
              </div>
              {r.error ? (
                <p className="error small">{r.error}</p>
              ) : !r.initialized ? (
                <p className="warn small">{t("Inicialização incompleta (init ou restore interrompido).")}</p>
              ) : (
                <dl className="facts">
                  <dt>{t("Arquivos")}</dt>
                  <dd>
                    {r.files} ({human(r.logicalBytes)})
                  </dd>
                  <dt>{t("No backend")}</dt>
                  <dd>{human(r.storedBytes)}</dd>
                  <dt>{r.backend === "local" ? t("Blocos") : t("Destino")}</dt>
                  <dd className="ellipsis" title={r.location ?? ""}>
                    {r.location ?? t("não informado")}
                  </dd>
                  <dt>{t("Criptografia")}</dt>
                  <dd>{r.encrypted ? "AES-256-GCM" : t("desativada")}</dd>
                  <dt>{t("Backup do índice")}</dt>
                  <dd>{fmtTime(r.lastBackup)}</dd>
                </dl>
              )}
              <div className="row end">
                {extra.includes(r.path) && (
                  <button className="link" onClick={() => forget(r.path)}>
                    {t("Esquecer")}
                  </button>
                )}
                {r.backend === "onedrive" && (
                  <button disabled={microsoft !== null} onClick={async () => {
                    setMicrosoft("");
                    try {
                      await api.oneDriveLogin(r.path, setMicrosoft);
                      toast("info", t("Sessão Microsoft renovada."));
                    } catch (e) {
                      toast("error", errorMessage(e));
                    } finally {
                      setMicrosoft(null);
                    }
                  }}>{t("Reconectar OneDrive")}</button>
                )}
                {r.backend === "telegram" && r.telegramLoggedIn === false && (
                  <button onClick={() => setLogin({ repo: r })}>{t("Login no Telegram")}</button>
                )}
                <button disabled={!r.initialized || !!r.error} onClick={() => setMigrating(r)} title={t("Mover os blocos para outro chat do Telegram ou outra pasta")}>
                  {t("Mudar destino…")}
                </button>
                <button
                  className="primary"
                  disabled={!r.initialized || !!r.error}
                  onClick={() =>
                    r.encrypted ? setUnlocking(r) : openRepo(r, null).catch((e) => toast("error", errorMessage(e)))
                  }
                >
                  {t("Abrir")}
                </button>
              </div>
            </div>
          ))}
        </div>
      )}

      {microsoft !== null && <Modal title="Microsoft OneDrive" footer={<Spinner />}>
        {microsoft && <p>{t("Abra https://microsoft.com/devicelogin no navegador e informe o código")} <strong>{microsoft}</strong>. {t("Confira o aplicativo e a conta. Não compartilhe este código.")}</p>}
      </Modal>}
      {unlocking && <UnlockDialog repo={unlocking} onCancel={() => setUnlocking(null)} onSubmit={(p) => openRepo(unlocking, p)} />}
      {creating && (
        <NewRepoDialog
          onCancel={() => setCreating(false)}
          onCreated={(r) => {
            setCreating(false);
            reload();
            if (r.backend === "telegram") setLogin({ repo: r });
            else toast("success", t("Repositório {name} criado.", { name: r.name }));
          }}
        />
      )}
      {migrating && (
        <MigrateDialog
          repo={migrating}
          onNeedLogin={(apiId) => setLogin({ repo: migrating, apiId })}
          onClose={(changed) => {
            setMigrating(null);
            if (changed) reload();
          }}
        />
      )}
      {login && (
        <LoginDialog
          repo={login.repo}
          apiId={login.apiId}
          onClose={() => {
            setLogin(null);
            reload();
          }}
        />
      )}
    </div>
  );
}

function UnlockDialog(props: { repo: RepoInfo; onCancel: () => void; onSubmit: (passphrase: string) => Promise<void> }) {
  const [pass, setPass] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      await props.onSubmit(pass);
    } catch (e) {
      setError(errorCode(e) === "wrongPassphrase" ? t("Senha incorreta.") : errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      title={t("Abrir {name}", { name: props.repo.name })}
      onClose={busy ? undefined : props.onCancel}
      footer={
        <>
          <button onClick={props.onCancel} disabled={busy}>
            {t("Cancelar")}
          </button>
          <button className="primary" onClick={submit} disabled={busy || !pass}>
            {busy ? <Spinner /> : t("Abrir")}
          </button>
        </>
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (pass && !busy) submit();
        }}
      >
        <label>
          {t("Senha do repositório")}
          <input type="password" autoFocus value={pass} onChange={(e) => setPass(e.target.value)} />
        </label>
        {error && <p className="error">{error}</p>}
        {busy && <p className="muted small">{t("Conectando ao backend e derivando a chave…")}</p>}
      </form>
    </Modal>
  );
}
