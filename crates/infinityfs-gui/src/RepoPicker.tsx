// Tela inicial: escolher, criar ou adicionar um repositório.

import { useCallback, useEffect, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, backendLabel, errorCode, errorMessage, fmtTime, human, RepoInfo } from "./api";
import NewRepoDialog from "./NewRepoDialog";
import LoginDialog from "./LoginDialog";
import { Modal, Spinner, useToast } from "./ui";
import logo from "./logo.svg";

const EXTRA_KEY = "infinityfs.extraRepos";

function loadExtra(): string[] {
  try {
    return JSON.parse(localStorage.getItem(EXTRA_KEY) ?? "[]");
  } catch {
    return [];
  }
}

export default function RepoPicker({ onOpened }: { onOpened: () => void }) {
  const [repos, setRepos] = useState<RepoInfo[] | null>(null);
  const [extra, setExtra] = useState<string[]>(loadExtra);
  const [creating, setCreating] = useState(false);
  const [unlocking, setUnlocking] = useState<RepoInfo | null>(null);
  const [login, setLogin] = useState<RepoInfo | null>(null);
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
    const dir = await openDialog({ directory: true, title: "Pasta do repositório (contém index.db)" });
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
      await api.openRepo(r.path, passphrase);
      setUnlocking(null);
      onOpened();
    } catch (e) {
      const code = errorCode(e);
      if (code === "telegramLogin") {
        setUnlocking(null);
        setLogin(r);
        toast("info", "Faça login no Telegram para abrir este repositório.");
      } else if (code === "passphraseRequired") {
        setUnlocking(r);
      } else {
        throw e;
      }
    }
  };

  return (
    <div className="picker">
      <div className="picker-head">
        <img src={logo} alt="" width={56} height={56} />
        <div>
          <h1>InfinityFS</h1>
          <p className="muted">Sistema de arquivos virtual, criptografado e independente de provedor</p>
        </div>
      </div>

      <div className="row between">
        <h2>Repositórios</h2>
        <div className="row">
          <button onClick={addExisting}>Adicionar existente…</button>
          <button className="primary" onClick={() => setCreating(true)}>
            Novo repositório
          </button>
        </div>
      </div>

      {repos === null ? (
        <Spinner />
      ) : repos.length === 0 ? (
        <div className="empty">
          <p>Nenhum repositório encontrado.</p>
          <p className="muted">Crie um novo ou adicione a pasta de um repositório existente.</p>
        </div>
      ) : (
        <div className="cards">
          {repos.map((r) => (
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
                <p className="warn small">Inicialização incompleta (init ou restore interrompido).</p>
              ) : (
                <dl className="facts">
                  <dt>Arquivos</dt>
                  <dd>
                    {r.files} ({human(r.logicalBytes)})
                  </dd>
                  <dt>No backend</dt>
                  <dd>{human(r.storedBytes)}</dd>
                  <dt>{r.backend === "telegram" ? "Destino" : "Blocos"}</dt>
                  <dd className="ellipsis" title={r.location ?? ""}>
                    {r.location ?? "—"}
                  </dd>
                  <dt>Criptografia</dt>
                  <dd>{r.encrypted ? "AES-256-GCM" : "desativada"}</dd>
                  <dt>Backup do índice</dt>
                  <dd>{fmtTime(r.lastBackup)}</dd>
                </dl>
              )}
              <div className="row end">
                {extra.includes(r.path) && (
                  <button className="link" onClick={() => forget(r.path)}>
                    Esquecer
                  </button>
                )}
                {r.backend === "telegram" && r.telegramLoggedIn === false && (
                  <button onClick={() => setLogin(r)}>Login no Telegram</button>
                )}
                <button
                  className="primary"
                  disabled={!r.initialized || !!r.error}
                  onClick={() =>
                    r.encrypted ? setUnlocking(r) : openRepo(r, null).catch((e) => toast("error", errorMessage(e)))
                  }
                >
                  Abrir
                </button>
              </div>
            </div>
          ))}
        </div>
      )}

      {unlocking && <UnlockDialog repo={unlocking} onCancel={() => setUnlocking(null)} onSubmit={(p) => openRepo(unlocking, p)} />}
      {creating && (
        <NewRepoDialog
          onCancel={() => setCreating(false)}
          onCreated={(r) => {
            setCreating(false);
            reload();
            if (r.backend === "telegram") setLogin(r);
            else toast("success", `Repositório ${r.name} criado.`);
          }}
        />
      )}
      {login && (
        <LoginDialog
          repo={login}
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
      setError(errorCode(e) === "wrongPassphrase" ? "Senha incorreta." : errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      title={`Abrir ${props.repo.name}`}
      onClose={busy ? undefined : props.onCancel}
      footer={
        <>
          <button onClick={props.onCancel} disabled={busy}>
            Cancelar
          </button>
          <button className="primary" onClick={submit} disabled={busy || !pass}>
            {busy ? <Spinner /> : "Abrir"}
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
          Senha do repositório
          <input type="password" autoFocus value={pass} onChange={(e) => setPass(e.target.value)} />
        </label>
        {error && <p className="error">{error}</p>}
        {busy && <p className="muted small">Conectando ao backend e derivando a chave…</p>}
      </form>
    </Modal>
  );
}
