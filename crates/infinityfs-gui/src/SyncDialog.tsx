// Sincronizar uma pasta do computador com uma pasta do repositório.

import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useRepoApi, errorMessage, human, SyncActionInfo, SyncMode, SyncResult } from "./api";
import { Modal, Progress, Spinner } from "./ui";
import { t } from "./i18n";



function describe(a: SyncActionInfo): string {
  switch (a.kind) {
    case "upload":
      return "↑ " + t("enviar {path} ({size})", { path: a.rel, size: human(a.size) });
    case "download":
      return "↓ " + t("baixar {path} ({size})", { path: a.rel, size: human(a.size) });
    case "deleteRemote":
      return "✕ " + t("apagar no repositório {path}", { path: a.rel });
    case "deleteLocal":
      return "✕ " + t("apagar no computador {path}", { path: a.rel });
    case "conflict":
      return "⚠ " + t("conflito em {path}: cópia local guardada como {kept}", { path: a.rel, kept: a.keptAs ?? "" });
  }
}

export default function SyncDialog(props: { cwd: string; onClose: (changed: boolean) => void }) {
  const api = useRepoApi();
  const LAST_KEY = "infinityfs.lastSync:" + api.repoPath;
  const last = (() => {
    try {
      return JSON.parse(localStorage.getItem(LAST_KEY) ?? "null") as { local: string; vdir: string; mode: SyncMode } | null;
    } catch {
      return null;
    }
  })();
  const [local, setLocal] = useState(last?.local ?? "");
  const [vdir, setVdir] = useState(last?.vdir ?? props.cwd);
  const [mode, setMode] = useState<SyncMode>(last?.mode ?? "twoWay");
  const [del, setDel] = useState(false);
  const [running, setRunning] = useState<"preview" | "run" | null>(null);
  const [live, setLive] = useState<SyncActionInfo[]>([]);
  const [preview, setPreview] = useState<SyncResult | null>(null);
  const [result, setResult] = useState<SyncResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const un = listen<SyncActionInfo>(`sync-action-${api.sessionId}`, (e) => setLive((l) => [...l, e.payload]));
    return () => {
      un.then((f) => f());
    };
  }, []);

  // Mudou algo no formulário: a simulação anterior não vale mais.
  useEffect(() => {
    setPreview(null);
    setResult(null);
  }, [local, vdir, mode, del]);

  const go = async (dryRun: boolean) => {
    setRunning(dryRun ? "preview" : "run");
    setLive([]);
    setError(null);
    try {
      const r = await api.syncFolder(local, vdir.trim() || "/", mode, del, dryRun);
      if (dryRun) setPreview(r);
      else {
        setResult(r);
        localStorage.setItem(LAST_KEY, JSON.stringify({ local, vdir, mode }));
      }
    } catch (e) {
      setError(errorMessage(e));
    }
    setRunning(null);
  };

  const choose = async () => {
    const d = await openDialog({ directory: true, title: t("Pasta do computador") });
    if (typeof d === "string") {
      setLocal(d);
      // Sugere uma pasta do repositório com o mesmo nome.
      if (!last && vdir === props.cwd) {
        const name = d.split(/[\\/]/).filter(Boolean).pop();
        if (name) setVdir(`${props.cwd.replace(/\/+$/, "")}/${name}`);
      }
    }
  };

  const shown = running === "run" ? live : (result ?? preview)?.actions ?? [];
  const summary = result ?? preview;

  return (
    <Modal
      title={t("Sincronizar pasta")}
      wide
      onClose={running ? undefined : () => props.onClose(!!result)}
      footer={
        <>
          <span className="muted small grow">{!local ? t("Escolha a pasta do computador.") : ""}</span>
          <button onClick={() => props.onClose(!!result)} disabled={!!running}>
            {result ? t("Fechar") : t("Cancelar")}
          </button>
          <button disabled={!!running || !local} onClick={() => go(true)}>
            {running === "preview" ? <Spinner /> : t("Simular")}
          </button>
          <button className="primary" disabled={!!running || !local} onClick={() => go(false)}>
            {running === "run" ? <Spinner /> : t("Sincronizar")}
          </button>
        </>
      }
    >
      <label>
        {t("Pasta do computador")}
        <div className="row">
          <input className="grow" value={local} disabled={!!running} onChange={(e) => setLocal(e.target.value)} />
          <button disabled={!!running} onClick={choose}>
            {t("Escolher…")}
          </button>
        </div>
      </label>
      <label>
        {t("Pasta do repositório")}
        <input value={vdir} disabled={!!running} onChange={(e) => setVdir(e.target.value)} />
      </label>
      <div className="segmented">
        <button className={mode === "twoWay" ? "on" : ""} disabled={!!running} onClick={() => setMode("twoWay")}>
          ⇄ {t("Nos dois sentidos")}
        </button>
        <button className={mode === "push" ? "on" : ""} disabled={!!running} onClick={() => setMode("push")}>
          → {t("Só enviar")}
        </button>
        <button className={mode === "pull" ? "on" : ""} disabled={!!running} onClick={() => setMode("pull")}>
          ← {t("Só baixar")}
        </button>
      </div>
      <p className="muted small">
        {mode === "twoWay" &&
          t(
            "Mudanças dos dois lados vão para o outro, inclusive exclusões. Se o mesmo arquivo mudou dos dois lados, as duas versões são mantidas (a do computador ganha “(conflito …)” no nome).",
          )}
        {mode === "push" && t("O computador manda: o que mudou nele é enviado ao repositório.")}
        {mode === "pull" && t("O repositório manda: o que mudou nele é baixado para o computador.")}
        {" "}
        {t("Arquivos substituídos ou apagados no repositório continuam recuperáveis em Versões e na Lixeira.")}
      </p>
      {mode !== "twoWay" && (
        <label className="check">
          <input type="checkbox" checked={del} disabled={!!running} onChange={(e) => setDel(e.target.checked)} />
          {mode === "push"
            ? t("Apagar no repositório o que não existe mais no computador (espelho)")
            : t("Apagar no computador o que não existe no repositório (espelho)")}
        </label>
      )}

      {running === "run" && <Progress value={0} total={0} indeterminate />}
      {(shown.length > 0 || summary) && (
        <div className="scroll log-list">
          {shown.map((a, i) => (
            <div key={i} className={a.kind === "conflict" ? "warn" : a.kind.startsWith("delete") ? "error" : ""}>
              {describe(a)}
            </div>
          ))}
          {summary && shown.length === 0 && <div className="muted">{t("Nada a fazer: tudo igual dos dois lados.")}</div>}
        </div>
      )}
      {summary && !running && (
        <p className={result ? "success" : "muted"}>
          {result ? t("Concluído:") : t("Simulação:")}{" "}
          {t("{n} ação(ões), {same} arquivo(s) sem mudança", { n: summary.actions.length, same: summary.unchanged })}
          {result &&
            " · " +
              t("{up} enviados, {down} baixados", { up: human(result.uploadedBytes), down: human(result.downloadedBytes) })}
          .{preview && !result && summary.actions.length > 0 && " " + t("Clique em Sincronizar para aplicar.")}
        </p>
      )}
      {summary && summary.failures.length > 0 && (
        <ul className="error small">
          {summary.failures.map(([p, e]) => (
            <li key={p}>
              <strong>{p}</strong>: {e}
            </li>
          ))}
        </ul>
      )}
      {error && <p className="error">{error}</p>}
    </Modal>
  );
}
