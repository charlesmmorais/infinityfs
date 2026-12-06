// Mudar o destino dos blocos: outro chat do Telegram (ex.: um canal privado),
// outra pasta, um bucket S3 ou uma pasta WebDAV. Copia tudo e só troca o
// destino no final.

import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, backendLabel, BackendKind, Chat, errorCode, errorMessage, human, MigrateResult, RepoInfo } from "./api";
import { emptyS3, emptyWebDav, S3Fields, s3Problem, WebDavFields, webDavProblem } from "./RemoteFields";
import { Modal, Progress, Spinner } from "./ui";
import { t, tx } from "./i18n";

type Kind = BackendKind;

export default function MigrateDialog(props: {
  repo: RepoInfo;
  onClose: (changed: boolean) => void;
  onNeedLogin: (apiId?: number) => void;
}) {
  const { repo } = props;
  const isTelegram = repo.backend === "telegram";
  const [kind, setKind] = useState<Kind>(isTelegram ? "telegram" : "s3");
  const [s3, setS3] = useState(emptyS3);
  const [webdav, setWebdav] = useState(emptyWebDav);
  const [apiId, setApiId] = useState("");
  const [chats, setChats] = useState<Chat[] | null>(null);
  const [loadingChats, setLoadingChats] = useState(false);
  const [target, setTarget] = useState<string>("");
  const [newChannel, setNewChannel] = useState("InfinityFS");
  const [path, setPath] = useState("");
  const [pass, setPass] = useState("");
  const [deleteOld, setDeleteOld] = useState(false);
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number; bytes: number } | null>(null);
  const [result, setResult] = useState<MigrateResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const apiIdNum = isTelegram ? undefined : /^\d+$/.test(apiId) ? Number(apiId) : undefined;

  useEffect(() => {
    const un = listen<{ done: number; total: number; bytes: number }>("migrate-progress", (e) => setProgress(e.payload));
    return () => {
      un.then((f) => f());
    };
  }, []);

  const loadChats = async () => {
    setLoadingChats(true);
    setError(null);
    try {
      setChats(await api.telegramChats(repo.path, apiIdNum));
    } catch (e) {
      if (errorCode(e) === "telegramLogin") props.onNeedLogin(apiIdNum);
      else setError(errorMessage(e));
    }
    setLoadingChats(false);
  };

  // Repositório já no Telegram: carrega a lista ao abrir.
  useEffect(() => {
    if (isTelegram) loadChats();
  }, []);

  const current = repo.location ?? "";
  const problem = (() => {
    if (kind === "local") return path ? null : t("Escolha a nova pasta dos blocos.");
    if (kind === "s3") return s3Problem(s3) ?? (repo.encrypted && !pass ? t("Informe a senha do repositório.") : null);
    if (kind === "webdav") return webDavProblem(webdav) ?? (repo.encrypted && !pass ? t("Informe a senha do repositório.") : null);
    if (!isTelegram && apiIdNum === undefined) return t("Informe o api_id do Telegram.");
    if (!target) return t("Escolha o chat de destino.");
    if (isTelegram && target === current) return t("O repositório já usa esse chat.");
    if (repo.encrypted && !pass) return t("Informe a senha do repositório.");
    return null;
  })();

  const run = async () => {
    setRunning(true);
    setError(null);
    setProgress(null);
    try {
      const r = await api.migrateRepo(
        repo.path,
        kind === "local"
          ? { backend: "local", path }
          : kind === "s3"
            ? { backend: "s3", s3 }
            : kind === "webdav"
              ? { backend: "webdav", webdav }
              : { backend: "telegram", target, apiId: apiIdNum },
        repo.encrypted ? pass : null,
        deleteOld,
      );
      setResult(r);
    } catch (e) {
      if (errorCode(e) === "telegramLogin") props.onNeedLogin(apiIdNum);
      setError(errorCode(e) === "wrongPassphrase" ? t("Senha incorreta.") : errorMessage(e));
    }
    setRunning(false);
  };

  if (result) {
    return (
      <Modal
        title={t("Destino alterado")}
        onClose={() => props.onClose(true)}
        footer={
          <button className="primary" onClick={() => props.onClose(true)}>
            {t("Pronto")}
          </button>
        }
      >
        <p className="success">
          {(result.forwarded
            ? t("{n} bloco(s) encaminhados dentro do Telegram.", { n: result.copied })
            : t("{n} bloco(s) copiados.", { n: result.copied })) +
            " " +
            t("O repositório já usa o novo destino, e o backup do índice foi enviado para lá.")}
        </p>
        {deleteOld ? (
          <p>
            {t("Destino antigo: {n} item(ns) apagado(s)", { n: result.deletedOld })}
            {result.deleteFailures > 0 && ", " + t("{n} falha(s)", { n: result.deleteFailures })}.
          </p>
        ) : (
          <p className="muted">{t("Os dados antigos continuam no destino anterior; apague-os manualmente se quiser.")}</p>
        )}
      </Modal>
    );
  }

  return (
    <Modal
      title={t("Mudar destino: {name}", { name: repo.name })}
      wide
      onClose={running ? undefined : () => props.onClose(false)}
      footer={
        <>
          <span className="muted small grow">{running ? "" : problem ?? ""}</span>
          <button onClick={() => props.onClose(false)} disabled={running}>
            {t("Cancelar")}
          </button>
          <button className="primary" disabled={running || !!problem} onClick={run}>
            {running ? <Spinner /> : t("Mudar destino")}
          </button>
        </>
      }
    >
      <p className="muted small">
        {t("Atual:")} {backendLabel(repo.backend)}, {current === "me" ? t("Mensagens Salvas") : current}
      </p>
      <div className="segmented">
        <button className={kind === "telegram" ? "on" : ""} disabled={running} onClick={() => setKind("telegram")}>
          {t("Chat do Telegram")}
        </button>
        <button className={kind === "local" ? "on" : ""} disabled={running} onClick={() => setKind("local")}>
          {t("Pasta / disco")}
        </button>
        <button className={kind === "s3" ? "on" : ""} disabled={running} onClick={() => setKind("s3")}>
          S3
        </button>
        <button className={kind === "webdav" ? "on" : ""} disabled={running} onClick={() => setKind("webdav")}>
          WebDAV
        </button>
      </div>

      {kind === "telegram" ? (
        <>
          {!isTelegram && (
            <div className="row">
              <label className="grow">
                {t("api_id (de my.telegram.org)")}
                <input inputMode="numeric" value={apiId} onChange={(e) => setApiId(e.target.value.trim())} />
              </label>
              <button disabled={apiIdNum === undefined || loadingChats} onClick={loadChats}>
                {t("Carregar chats")}
              </button>
            </div>
          )}
          <p className="muted small">
            {tx(
              "Escolha um {private} seu ou crie um novo aqui (só você como membro, sem link público). Ele não aparece na busca e ninguém mais tem acesso; os blocos continuam cifrados.",
              { private: <strong>{t("canal privado")}</strong> },
            )}
          </p>
          {loadingChats ? (
            <p>
              <Spinner /> {t("Carregando seus canais e grupos…")}
            </p>
          ) : (
            chats && (
              <div className="chat-list">
                <label className="check">
                  <input
                    type="radio"
                    name="chat"
                    checked={target.startsWith("new:")}
                    onChange={() => setTarget(`new:${newChannel.trim() || "InfinityFS"}`)}
                  />
                  <span className="grow">{t("Criar canal privado novo")}</span>
                  <input
                    className="inline-name"
                    value={newChannel}
                    maxLength={128}
                    aria-label={t("Nome do canal novo")}
                    onChange={(e) => {
                      setNewChannel(e.target.value);
                      setTarget(`new:${e.target.value.trim() || "InfinityFS"}`);
                    }}
                  />
                </label>
                <label className="check">
                  <input type="radio" name="chat" checked={target === "me"} onChange={() => setTarget("me")} />
                  {t("Mensagens Salvas")}
                </label>
                {chats.map((c) => (
                  <label key={c.id} className={`check ${c.canPost ? "" : "disabled"}`}>
                    <input
                      type="radio"
                      name="chat"
                      disabled={!c.canPost}
                      checked={target === String(c.id)}
                      onChange={() => setTarget(String(c.id))}
                    />
                    <span className="grow">
                      {c.title} <span className="muted small">({t(c.kind)})</span>
                    </span>
                    {c.username && <span className="warn small">{t("público:")} @{c.username}</span>}
                    {!c.canPost && <span className="muted small">{t("sem permissão para publicar")}</span>}
                  </label>
                ))}
                {chats.length === 0 && <p className="muted">{t("Nenhum canal ou grupo encontrado.")}</p>}
                <button className="link" onClick={loadChats}>
                  {t("Atualizar lista")}
                </button>
              </div>
            )
          )}
        </>
      ) : kind === "s3" ? (
        <S3Fields value={s3} onChange={setS3} disabled={running} />
      ) : kind === "webdav" ? (
        <WebDavFields value={webdav} onChange={setWebdav} disabled={running} />
      ) : (
        <label>
          {t("Nova pasta dos blocos")}
          <div className="row">
            <input className="grow" value={path} onChange={(e) => setPath(e.target.value)} />
            <button
              onClick={async () => {
                const d = await openDialog({ directory: true, title: t("Nova pasta dos blocos") });
                if (typeof d === "string") setPath(d);
              }}
            >
              {t("Escolher…")}
            </button>
          </div>
        </label>
      )}

      {repo.encrypted && (
        <label>
          {t("Senha do repositório")}
          <input type="password" value={pass} onChange={(e) => setPass(e.target.value)} />
        </label>
      )}
      <label className="check">
        <input type="checkbox" checked={deleteOld} onChange={(e) => setDeleteOld(e.target.checked)} />
        {t("Depois de concluir, apagar os blocos e backups do destino antigo")}
      </label>
      <p className="muted small">
        {t(
          "Entre chats do Telegram os blocos são encaminhados (rápido, sem baixar nada); nos demais casos cada bloco é baixado e reenviado como está (cifrado). Se for interrompida, a migração continua de onde parou na próxima vez; até terminar, o repositório segue usando o destino atual.",
        )}
      </p>

      {running && (
        <div>
          <Progress value={progress?.done ?? 0} total={progress?.total ?? 0} />
          <p className="muted small">
            {progress
              ? t("{done} de {total} bloco(s)", { done: progress.done, total: progress.total }) + " · " + human(progress.bytes)
              : t("Conectando…")}
          </p>
        </div>
      )}
      {error && <p className="error">{error}</p>}
    </Modal>
  );
}
