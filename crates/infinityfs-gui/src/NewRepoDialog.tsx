// Criação de repositório (pasta local ou Telegram).

import { useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, errorMessage, RepoInfo } from "./api";
import { Modal, Spinner } from "./ui";

export default function NewRepoDialog(props: { onCancel: () => void; onCreated: (r: RepoInfo) => void }) {
  const [name, setName] = useState("");
  const [backend, setBackend] = useState<"local" | "telegram">("local");
  const [blocksPath, setBlocksPath] = useState("");
  const [apiId, setApiId] = useState("");
  const [target, setTarget] = useState("me");
  const [encrypt, setEncrypt] = useState(true);
  const [pass, setPass] = useState("");
  const [pass2, setPass2] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const problem = (() => {
    if (!name.trim()) return "Dê um nome ao repositório.";
    if (backend === "local" && !blocksPath) return "Escolha a pasta onde os blocos serão guardados.";
    if (backend === "telegram" && !/^\d+$/.test(apiId)) return "Informe o api_id (número) obtido em my.telegram.org.";
    if (encrypt && [...pass].length < 12) return "A senha precisa ter pelo menos 12 caracteres.";
    if (encrypt && pass !== pass2) return "As senhas não conferem.";
    return null;
  })();

  const browse = async () => {
    const dir = await openDialog({ directory: true, title: "Pasta dos blocos" });
    if (typeof dir === "string") setBlocksPath(dir);
  };

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      const r = await api.createRepo({
        name: name.trim(),
        backend,
        blocksPath: backend === "local" ? blocksPath : undefined,
        apiId: backend === "telegram" ? Number(apiId) : undefined,
        target: backend === "telegram" ? target : undefined,
        passphrase: encrypt ? pass : null,
      });
      props.onCreated(r);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      title="Novo repositório"
      onClose={busy ? undefined : props.onCancel}
      wide
      footer={
        <>
          <span className="muted small grow">{problem ?? ""}</span>
          <button onClick={props.onCancel} disabled={busy}>
            Cancelar
          </button>
          <button className="primary" onClick={submit} disabled={busy || !!problem}>
            {busy ? <Spinner /> : "Criar"}
          </button>
        </>
      }
    >
      <label>
        Nome
        <input autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="ex.: fotos" />
      </label>

      <fieldset>
        <legend>Onde guardar os blocos</legend>
        <div className="segmented">
          <button className={backend === "local" ? "on" : ""} onClick={() => setBackend("local")}>
            Pasta local / disco externo / rede
          </button>
          <button className={backend === "telegram" ? "on" : ""} onClick={() => setBackend("telegram")}>
            Telegram
          </button>
        </div>
        {backend === "local" ? (
          <label>
            Pasta dos blocos
            <div className="row">
              <input className="grow" value={blocksPath} onChange={(e) => setBlocksPath(e.target.value)} />
              <button onClick={browse}>Escolher…</button>
            </div>
          </label>
        ) : (
          <>
            <div className="row">
              <label className="grow">
                api_id
                <input inputMode="numeric" value={apiId} onChange={(e) => setApiId(e.target.value.trim())} />
              </label>
              <label className="grow">
                Destino
                <input value={target} onChange={(e) => setTarget(e.target.value)} />
              </label>
            </div>
            <p className="muted small">
              Obtenha o api_id e o api_hash em my.telegram.org → API development tools. Destino "me" = Mensagens
              Salvas; ou um canal privado ("@canal"). O login é feito logo depois de criar.
            </p>
          </>
        )}
      </fieldset>

      <fieldset>
        <legend>Criptografia</legend>
        <label className="check">
          <input type="checkbox" checked={encrypt} onChange={(e) => setEncrypt(e.target.checked)} />
          Cifrar os blocos (AES-256-GCM) — recomendado
        </label>
        {encrypt ? (
          <>
            <div className="row">
              <label className="grow">
                Senha
                <input type="password" value={pass} onChange={(e) => setPass(e.target.value)} />
              </label>
              <label className="grow">
                Repita a senha
                <input type="password" value={pass2} onChange={(e) => setPass2(e.target.value)} />
              </label>
            </div>
            <p className="warn small">Sem a senha não há como recuperar os arquivos. Guarde-a em local seguro.</p>
          </>
        ) : (
          <p className="warn small">Sem criptografia o provedor poderá ler seus arquivos.</p>
        )}
      </fieldset>
      {error && <p className="error">{error}</p>}
    </Modal>
  );
}
