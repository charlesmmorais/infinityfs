// Criação de repositório (pasta local, Telegram, S3 ou WebDAV).

import { useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, BackendKind, errorMessage, RepoInfo } from "./api";
import { emptyS3, emptyWebDav, S3Fields, s3Problem, WebDavFields, webDavProblem } from "./RemoteFields";
import { Modal, Spinner } from "./ui";
import { t } from "./i18n";

export default function NewRepoDialog(props: { onCancel: () => void; onCreated: (r: RepoInfo) => void }) {
  const [clientId, setClientId] = useState("");
  const [folder, setFolder] = useState("");
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const [backend, setBackend] = useState<BackendKind>("local");
  const [s3, setS3] = useState(emptyS3);
  const [webdav, setWebdav] = useState(emptyWebDav);
  const [blocksPath, setBlocksPath] = useState("");
  const [apiId, setApiId] = useState("");
  // Destino no Telegram: canal privado novo (padrão), Mensagens Salvas ou outro chat.
  const [destKind, setDestKind] = useState<"new" | "me" | "other">("new");
  const [channelName, setChannelName] = useState("InfinityFS");
  const [otherTarget, setOtherTarget] = useState("");
  const target =
    destKind === "new" ? `new:${channelName.trim() || "InfinityFS"}` : destKind === "me" ? "me" : otherTarget.trim();
  const [encrypt, setEncrypt] = useState(true);
  const [pass, setPass] = useState("");
  const [pass2, setPass2] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const problem = (() => {
    if (!name.trim()) return t("Dê um nome ao repositório.");
    if (backend === "local" && !blocksPath) return t("Escolha a pasta onde os blocos serão guardados.");
    if (backend === "telegram" && !/^\d+$/.test(apiId)) return t("Informe o api_id (número) obtido em my.telegram.org.");
    if (backend === "telegram" && destKind === "new" && !channelName.trim()) return t("Dê um nome ao canal.");
    if (backend === "telegram" && destKind === "other" && !otherTarget.trim())
      return t("Informe o @nome ou o id do canal ou grupo.");
    if (backend === "onedrive" && !/^[a-zA-Z0-9_-]{1,64}$/.test(folder.trim())) return t("Pasta remota: use letras sem acento, números, - ou _.");
    if (backend === "s3") {
      const p = s3Problem(s3);
      if (p) return p;
    }
    if (backend === "webdav") {
      const p = webDavProblem(webdav);
      if (p) return p;
    }
    if (encrypt && [...pass].length < 12) return t("A senha precisa ter pelo menos 12 caracteres.");
    if (encrypt && pass !== pass2) return t("As senhas não conferem.");
    return null;
  })();

  const browse = async () => {
    const dir = await openDialog({ directory: true, title: t("Pasta dos blocos") });
    if (typeof dir === "string") setBlocksPath(dir);
  };

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      const r = await api.createRepo({
        name: name.trim(),
        backend,
        clientId: backend === "onedrive" ? clientId.trim() : undefined,
        folder: backend === "onedrive" ? folder.trim() : undefined,
        blocksPath: backend === "local" ? blocksPath : undefined,
        apiId: backend === "telegram" ? Number(apiId) : undefined,
        target: backend === "telegram" ? target : undefined,
        s3: backend === "s3" ? s3 : undefined,
        webdav: backend === "webdav" ? webdav : undefined,
        passphrase: encrypt ? pass : null,
      }, setCode);
      props.onCreated(r);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setCode("");
      setBusy(false);
    }
  };

  return (
    <Modal
      title={t("Novo repositório")}
      onClose={busy ? undefined : props.onCancel}
      wide
      footer={
        <>
          <span className="muted small grow">{problem ?? ""}</span>
          <button onClick={props.onCancel} disabled={busy}>
            {t("Cancelar")}
          </button>
          <button className="primary" onClick={submit} disabled={busy || !!problem}>
            {busy ? <Spinner /> : t("Criar")}
          </button>
        </>
      }
    >
      {code && <p role="status">{t("Abra https://microsoft.com/devicelogin no navegador e informe o código")} <strong>{code}</strong>. {t("Confira o aplicativo e a conta. Não compartilhe este código.")}</p>}
      <div inert={busy || undefined}>
      <label>
        {t("Nome")}
        <input autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder={t("ex.: fotos")} />
      </label>

      <fieldset>
        <legend>{t("Onde guardar os blocos")}</legend>
        <div className="segmented" style={{ flexWrap: "wrap" }}>
          <button className={backend === "local" ? "on" : ""} onClick={() => setBackend("local")}>
            {t("Pasta / disco")}
          </button>
          <button className={backend === "telegram" ? "on" : ""} onClick={() => setBackend("telegram")}>
            Telegram
          </button>
          <button className={backend === "onedrive" ? "on" : ""} onClick={() => setBackend("onedrive")}>
            OneDrive
          </button>
          <button className={backend === "s3" ? "on" : ""} onClick={() => setBackend("s3")}>
            S3
          </button>
          <button className={backend === "webdav" ? "on" : ""} onClick={() => setBackend("webdav")}>
            WebDAV
          </button>
        </div>
        <p className="muted small">
          {backend === "local" && t("Uma pasta no computador, num disco externo ou na rede (NAS).")}
          {backend === "telegram" && t("Mensagens Salvas ou um canal privado da sua conta do Telegram.")}
          {backend === "s3" && t("AWS S3 ou compatível: Backblaze B2, Cloudflare R2, Wasabi, MinIO…")}
          {backend === "webdav" && t("Nextcloud, ownCloud, Synology/QNAP, Koofr, Box e outros servidores WebDAV.")}
        </p>
        {backend === "onedrive" && (
          <>
            <details>
              <summary>{t("Avançado · Registro Microsoft Entra")}</summary>
              <label>{t("ID do aplicativo personalizado (opcional)")}
                <input value={clientId} onChange={(e) => setClientId(e.target.value)} placeholder={t("Padrão do InfinityFS")} />
              </label>
            </details>
            <label>{t("Nova pasta dentro da pasta do aplicativo no OneDrive")}
              <input value={folder} onChange={(e) => setFolder(e.target.value)} placeholder="projetos" />
            </label>
            <p className="muted small">{t("Ao criar, use o código exibido para entrar na Microsoft. A senha abaixo é exclusiva do repositório.")}</p>
          </>
        )}
        {backend === "local" && (
          <label>
            {t("Pasta dos blocos")}
            <div className="row">
              <input className="grow" value={blocksPath} onChange={(e) => setBlocksPath(e.target.value)} />
              <button onClick={browse}>{t("Escolher…")}</button>
            </div>
          </label>
        )}
        {backend === "telegram" && (
          <>
            <label>
              api_id
              <input inputMode="numeric" value={apiId} onChange={(e) => setApiId(e.target.value.trim())} />
            </label>
            <div className="row">
              <label className="grow">
                {t("Onde guardar os blocos")}
                <select value={destKind} onChange={(e) => setDestKind(e.target.value as typeof destKind)}>
                  <option value="new">{t("Canal privado novo")}</option>
                  <option value="me">{t("Mensagens Salvas")}</option>
                  <option value="other">{t("Canal ou grupo que já existe")}</option>
                </select>
              </label>
              {destKind === "new" && (
                <label className="grow">
                  {t("Nome do canal")}
                  <input value={channelName} maxLength={128} onChange={(e) => setChannelName(e.target.value)} />
                </label>
              )}
              {destKind === "other" && (
                <label className="grow">
                  {t("@nome ou id (-100…)")}
                  <input value={otherTarget} onChange={(e) => setOtherTarget(e.target.value)} />
                </label>
              )}
            </div>
            <p className="muted small">
              {t("Obtenha o api_id e o api_hash em my.telegram.org → API development tools. O login é feito logo depois de criar.")}
              {destKind === "new" &&
                " " + t("O canal privado (só você como membro, sem link público) é criado na sua conta no primeiro uso.")}
            </p>
          </>
        )}
        {backend === "s3" && <S3Fields value={s3} onChange={setS3} disabled={busy} />}
        {backend === "webdav" && <WebDavFields value={webdav} onChange={setWebdav} disabled={busy} />}
        {(backend === "s3" || backend === "webdav") && (
          <p className="muted small">{t("Ao criar, um objeto de teste é gravado e apagado para conferir o acesso.")}</p>
        )}
      </fieldset>

      <fieldset>
        <legend>{t("Criptografia")}</legend>
        <label className="check">
          <input type="checkbox" checked={encrypt} onChange={(e) => setEncrypt(e.target.checked)} />
          {t("Cifrar os blocos (AES-256-GCM), recomendado")}
        </label>
        {encrypt ? (
          <>
            <div className="row">
              <label className="grow">
                {t("Senha")}
                <input type="password" value={pass} onChange={(e) => setPass(e.target.value)} />
              </label>
              <label className="grow">
                {t("Repita a senha")}
                <input type="password" value={pass2} onChange={(e) => setPass2(e.target.value)} />
              </label>
            </div>
            <p className="warn small">{t("Sem a senha não há como recuperar os arquivos. Guarde-a em local seguro.")}</p>
          </>
        ) : (
          <p className="warn small">{t("Sem criptografia o provedor poderá ler seus arquivos.")}</p>
        )}
      </fieldset>
      </div>
      {error && <p className="error">{error}</p>}
    </Modal>
  );
}
