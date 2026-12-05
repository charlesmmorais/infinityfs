// Mudar o destino dos blocos: outro chat do Telegram (ex.: um canal privado)
// ou outra pasta. Copia tudo e só troca o destino no final.

import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, Chat, errorCode, errorMessage, human, MigrateResult, RepoInfo } from "./api";
import { Modal, Progress, Spinner } from "./ui";

type Kind = "telegram" | "local";

export default function MigrateDialog(props: {
  repo: RepoInfo;
  onClose: (changed: boolean) => void;
  onNeedLogin: (apiId?: number) => void;
}) {
  const { repo } = props;
  const isTelegram = repo.backend === "telegram";
  const [kind, setKind] = useState<Kind>("telegram");
  const [apiId, setApiId] = useState("");
  const [chats, setChats] = useState<Chat[] | null>(null);
  const [loadingChats, setLoadingChats] = useState(false);
  const [target, setTarget] = useState<string>("");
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
    if (kind === "local") return path ? null : "Escolha a nova pasta dos blocos.";
    if (!isTelegram && apiIdNum === undefined) return "Informe o api_id do Telegram.";
    if (!target) return "Escolha o chat de destino.";
    if (isTelegram && target === current) return "O repositório já usa esse chat.";
    if (repo.encrypted && !pass) return "Informe a senha do repositório.";
    return null;
  })();

  const run = async () => {
    setRunning(true);
    setError(null);
    setProgress(null);
    try {
      const r = await api.migrateRepo(
        repo.path,
        kind === "local" ? { backend: "local", path } : { backend: "telegram", target, apiId: apiIdNum },
        repo.encrypted ? pass : null,
        deleteOld,
      );
      setResult(r);
    } catch (e) {
      if (errorCode(e) === "telegramLogin") props.onNeedLogin(apiIdNum);
      setError(errorCode(e) === "wrongPassphrase" ? "Senha incorreta." : errorMessage(e));
    }
    setRunning(false);
  };

  if (result) {
    return (
      <Modal
        title="Destino alterado"
        onClose={() => props.onClose(true)}
        footer={
          <button className="primary" onClick={() => props.onClose(true)}>
            Pronto
          </button>
        }
      >
        <p className="success">
          {result.copied} bloco(s) {result.forwarded ? "encaminhados dentro do Telegram" : "copiados"}. O repositório já usa o
          novo destino, e o backup do índice foi enviado para lá.
        </p>
        {deleteOld ? (
          <p>
            Destino antigo: {result.deletedOld} item(ns) apagado(s)
            {result.deleteFailures > 0 && `, ${result.deleteFailures} falha(s)`}.
          </p>
        ) : (
          <p className="muted">Os dados antigos continuam no destino anterior; apague-os manualmente se quiser.</p>
        )}
      </Modal>
    );
  }

  return (
    <Modal
      title={`Mudar destino — ${repo.name}`}
      wide
      onClose={running ? undefined : () => props.onClose(false)}
      footer={
        <>
          <span className="muted small grow">{running ? "" : problem ?? ""}</span>
          <button onClick={() => props.onClose(false)} disabled={running}>
            Cancelar
          </button>
          <button className="primary" disabled={running || !!problem} onClick={run}>
            {running ? <Spinner /> : "Mudar destino"}
          </button>
        </>
      }
    >
      <p className="muted small">
        Atual: {repo.backend === "telegram" ? "Telegram" : "pasta"} — {current === "me" ? "Mensagens Salvas" : current}
      </p>
      <div className="segmented">
        <button className={kind === "telegram" ? "on" : ""} disabled={running} onClick={() => setKind("telegram")}>
          Chat do Telegram
        </button>
        <button className={kind === "local" ? "on" : ""} disabled={running} onClick={() => setKind("local")}>
          Pasta local / disco externo
        </button>
      </div>

      {kind === "telegram" ? (
        <>
          {!isTelegram && (
            <div className="row">
              <label className="grow">
                api_id (de my.telegram.org)
                <input inputMode="numeric" value={apiId} onChange={(e) => setApiId(e.target.value.trim())} />
              </label>
              <button disabled={apiIdNum === undefined || loadingChats} onClick={loadChats}>
                Carregar chats
              </button>
            </div>
          )}
          <p className="muted small">
            Crie um <strong>canal privado</strong> no app do Telegram (só você como membro) e escolha-o abaixo. Ele não aparece
            na busca e ninguém mais tem acesso; os blocos continuam cifrados.
          </p>
          {loadingChats ? (
            <p>
              <Spinner /> Carregando seus canais e grupos…
            </p>
          ) : (
            chats && (
              <div className="chat-list">
                <label className="check">
                  <input type="radio" name="chat" checked={target === "me"} onChange={() => setTarget("me")} />
                  Mensagens Salvas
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
                      {c.title} <span className="muted small">({c.kind})</span>
                    </span>
                    {c.username && <span className="warn small">público: @{c.username}</span>}
                    {!c.canPost && <span className="muted small">sem permissão para publicar</span>}
                  </label>
                ))}
                {chats.length === 0 && <p className="muted">Nenhum canal ou grupo encontrado.</p>}
                <button className="link" onClick={loadChats}>
                  Atualizar lista
                </button>
              </div>
            )
          )}
        </>
      ) : (
        <label>
          Nova pasta dos blocos
          <div className="row">
            <input className="grow" value={path} onChange={(e) => setPath(e.target.value)} />
            <button
              onClick={async () => {
                const d = await openDialog({ directory: true, title: "Nova pasta dos blocos" });
                if (typeof d === "string") setPath(d);
              }}
            >
              Escolher…
            </button>
          </div>
        </label>
      )}

      {repo.encrypted && (
        <label>
          Senha do repositório
          <input type="password" value={pass} onChange={(e) => setPass(e.target.value)} />
        </label>
      )}
      <label className="check">
        <input type="checkbox" checked={deleteOld} onChange={(e) => setDeleteOld(e.target.checked)} />
        Depois de concluir, apagar os blocos e backups do destino antigo
      </label>
      <p className="muted small">
        Entre chats do Telegram os blocos são encaminhados (rápido, sem baixar nada). Se for interrompida, a migração continua
        de onde parou na próxima vez; até terminar, o repositório segue usando o destino atual.
      </p>

      {running && (
        <div>
          <Progress value={progress?.done ?? 0} total={progress?.total ?? 0} />
          <p className="muted small">
            {progress ? `${progress.done} de ${progress.total} bloco(s) · ${human(progress.bytes)}` : "Conectando…"}
          </p>
        </div>
      )}
      {error && <p className="error">{error}</p>}
    </Modal>
  );
}
