// Navegador de arquivos do repositório: listar, enviar (botões ou arrastar),
// baixar, criar pasta, renomear, apagar, versões, lixeira e sincronização.

import { useCallback, useEffect, useMemo, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { ask, open as openDialog } from "@tauri-apps/plugin-dialog";
import { useRepoApi, Entry, errorMessage, fmtTime, human, joinPath, parentPath, Status } from "./api";
import SyncDialog from "./SyncDialog";
import TrashDialog from "./TrashDialog";
import { Modal, Spinner, useToast } from "./ui";
import VersionsDialog from "./VersionsDialog";
import { t } from "./i18n";

export default function FileBrowser({ status }: { status: Status }) {
  const api = useRepoApi();
  const [cwd, setCwd] = useState("/");
  const [entries, setEntries] = useState<Entry[] | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [anchor, setAnchor] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [dragging, setDragging] = useState(false);
  const [naming, setNaming] = useState<{ kind: "mkdir" | "rename"; entry?: Entry } | null>(null);
  const [dialog, setDialog] = useState<{ kind: "versions"; entry: Entry } | { kind: "trash" } | { kind: "sync" } | null>(null);
  const toast = useToast();

  const load = useCallback(
    async (dir: string) => {
      try {
        setEntries(await api.listDir(dir));
      } catch (e) {
        toast("error", errorMessage(e));
        if (dir !== "/") setCwd("/");
      }
    },
    [toast],
  );

  useEffect(() => {
    setEntries(null);
    setSelected(new Set());
    load(cwd);
  }, [cwd, load]);

  // Atualiza a lista quando envios terminam ou arquivos mudam (ex.: pela unidade montada).
  const fingerprint = `${status.repo?.files}:${status.repo?.logicalBytes}:${status.queue.length}:${status.transfers.length}`;
  useEffect(() => {
    load(cwd);
  }, [fingerprint]);

  const upload = useCallback(
    async (paths: string[]) => {
      if (!paths.length) return;
      try {
        await api.upload(paths, cwd);
        toast("info", t("{n} item(ns) adicionado(s) à fila de envio.", { n: paths.length }));
        setTimeout(() => load(cwd), 400);
      } catch (e) {
        toast("error", errorMessage(e));
      }
    },
    [cwd, load, toast],
  );

  // Arrastar arquivos do Explorer para a janela.
  useEffect(() => {
    const un = getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") setDragging(true);
      else if (p.type === "leave") setDragging(false);
      else if (p.type === "drop") {
        setDragging(false);
        upload(p.paths);
      }
    });
    return () => {
      un.then((f) => f());
    };
  }, [upload]);

  const visible = useMemo(() => {
    const f = filter.trim().toLowerCase();
    return (entries ?? []).filter((e) => !f || e.name.toLowerCase().includes(f));
  }, [entries, filter]);

  const chosen = visible.filter((e) => selected.has(e.path));

  const click = (e: Entry, ev: React.MouseEvent) => {
    const next = new Set(ev.ctrlKey || ev.metaKey ? selected : []);
    if (ev.shiftKey && anchor) {
      const a = visible.findIndex((x) => x.path === anchor);
      const b = visible.findIndex((x) => x.path === e.path);
      const [from, to] = a < b ? [a, b] : [b, a];
      visible.slice(from, to + 1).forEach((x) => next.add(x.path));
    } else if ((ev.ctrlKey || ev.metaKey) && selected.has(e.path)) {
      next.delete(e.path);
    } else {
      next.add(e.path);
      setAnchor(e.path);
    }
    setSelected(next);
  };

  const pickFiles = async (directory: boolean) => {
    const r = await openDialog({ multiple: true, directory, title: directory ? t("Pastas a enviar") : t("Arquivos a enviar") });
    if (r) upload(Array.isArray(r) ? r : [r]);
  };

  const download = async () => {
    const dest = await openDialog({ directory: true, title: t("Baixar para…") });
    if (typeof dest !== "string") return;
    try {
      await api.download(
        chosen.map((e) => e.path),
        dest,
      );
      toast("info", t("Download iniciado. Acompanhe em Transferências."));
    } catch (e) {
      toast("error", errorMessage(e));
    }
  };

  const remove = async () => {
    const names = chosen.length === 1 ? `"${chosen[0].name}"` : t("{n} itens", { n: chosen.length });
    const dirs = chosen.some((e) => e.isDir) ? " " + t("Pastas são apagadas com todo o conteúdo.") : "";
    const back = " " + t("Os arquivos podem ser recuperados na Lixeira enquanto a retenção de versões permitir.");
    const question = t("Apagar {names}?", { names }) + dirs + back;
    if (!(await ask(question, { title: t("Apagar"), kind: "warning", okLabel: t("Apagar"), cancelLabel: t("Cancelar") })))
      return;
    try {
      await api.remove(chosen.map((e) => e.path));
      setSelected(new Set());
      load(cwd);
    } catch (e) {
      toast("error", errorMessage(e));
      load(cwd);
    }
  };

  const crumbs = cwd === "/" ? [] : cwd.split("/").slice(1);

  return (
    <div className={`browser ${dragging ? "dragging" : ""}`}>
      <div className="toolbar">
        <div className="crumbs">
          <button className="link" onClick={() => setCwd("/")}>
            {t("Raiz")}
          </button>
          {crumbs.map((c, i) => (
            <span key={i}>
              <span className="sep">›</span>
              <button className="link" onClick={() => setCwd("/" + crumbs.slice(0, i + 1).join("/"))}>
                {c}
              </button>
            </span>
          ))}
        </div>
        <input className="filter" placeholder={t("Filtrar…")} value={filter} onChange={(e) => setFilter(e.target.value)} />
      </div>
      <div className="toolbar">
        <button className="primary" onClick={() => pickFiles(false)}>
          {t("Enviar arquivos")}
        </button>
        <button onClick={() => pickFiles(true)}>{t("Enviar pasta")}</button>
        <button onClick={() => setNaming({ kind: "mkdir" })}>{t("Nova pasta")}</button>
        <span className="divider" />
        <button disabled={!chosen.length} onClick={download}>
          {t("Baixar")}
        </button>
        <button disabled={chosen.length !== 1} onClick={() => setNaming({ kind: "rename", entry: chosen[0] })}>
          {t("Renomear")}
        </button>
        <button className="danger" disabled={!chosen.length} onClick={remove}>
          {t("Apagar")}
        </button>
        <span className="divider" />
        <button
          disabled={chosen.length !== 1 || chosen[0].isDir}
          title={t("Versões anteriores do arquivo selecionado")}
          onClick={() => setDialog({ kind: "versions", entry: chosen[0] })}
        >
          {t("Versões")}
        </button>
        <button title={t("Arquivos apagados que ainda podem ser recuperados")} onClick={() => setDialog({ kind: "trash" })}>
          {t("Lixeira")}
        </button>
        <button title={t("Sincronizar uma pasta do computador com uma pasta do repositório")} onClick={() => setDialog({ kind: "sync" })}>
          {t("Sincronizar pasta…")}
        </button>
        <span className="grow" />
        <button className="icon" title={t("Atualizar")} onClick={() => load(cwd)}>
          ⟳
        </button>
      </div>

      <div className="table-wrap" onClick={(e) => e.target === e.currentTarget && setSelected(new Set())}>
        {entries === null ? (
          <div className="center">
            <Spinner />
          </div>
        ) : (
          <table className="files">
            <thead>
              <tr>
                <th>{t("Nome")}</th>
                <th className="num">{t("Tamanho")}</th>
                <th>{t("Modificado")}</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {cwd !== "/" && (
                <tr onDoubleClick={() => setCwd(parentPath(cwd))}>
                  <td colSpan={4}>
                    <span className="ficon">↩</span> ..
                  </td>
                </tr>
              )}
              {visible.map((e) => (
                <tr
                  key={e.path}
                  className={selected.has(e.path) ? "sel" : ""}
                  onClick={(ev) => click(e, ev)}
                  onDoubleClick={() => (e.isDir ? setCwd(e.path) : setDialog({ kind: "versions", entry: e }))}
                >
                  <td>
                    <span className="ficon">{e.isDir ? "📁" : "📄"}</span>
                    {e.name}
                  </td>
                  <td className="num">{e.isDir ? "" : human(e.size)}</td>
                  <td>{fmtTime(e.modified)}</td>
                  <td>{e.uploading && <span className="badge pending">{t("enviando")}</span>}</td>
                </tr>
              ))}
              {visible.length === 0 && (
                <tr className="placeholder">
                  <td colSpan={4}>
                    {filter ? t("Nada corresponde ao filtro.") : t("Pasta vazia. Arraste arquivos para cá ou use “Enviar arquivos”.")}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        )}
        {dragging && <div className="drop-hint">{t("Solte para enviar para {dir}", { dir: cwd })}</div>}
      </div>
      <div className="statusline muted small">
        {t("{n} item(ns)", { n: visible.length })}
        {chosen.length > 0 &&
          " · " + t("{n} selecionado(s), {size}", { n: chosen.length, size: human(chosen.reduce((s, e) => s + e.size, 0)) })}
      </div>

      {dialog?.kind === "versions" && (
        <VersionsDialog
          entry={dialog.entry}
          onClose={(changed) => {
            setDialog(null);
            if (changed) load(cwd);
          }}
        />
      )}
      {dialog?.kind === "trash" && (
        <TrashDialog
          cwd={cwd}
          onClose={(changed) => {
            setDialog(null);
            if (changed) load(cwd);
          }}
        />
      )}
      {dialog?.kind === "sync" && (
        <SyncDialog
          cwd={cwd}
          onClose={(changed) => {
            setDialog(null);
            if (changed) load(cwd);
          }}
        />
      )}

      {naming && (
        <NameDialog
          title={naming.kind === "mkdir" ? t("Nova pasta") : t("Renomear {name}", { name: naming.entry!.name })}
          initial={naming.kind === "rename" ? naming.entry!.name : ""}
          onCancel={() => setNaming(null)}
          onSubmit={async (name) => {
            if (naming.kind === "mkdir") await api.mkdir(joinPath(cwd, name));
            else await api.rename(naming.entry!.path, joinPath(cwd, name));
            setNaming(null);
            setSelected(new Set());
            load(cwd);
          }}
        />
      )}
    </div>
  );
}

function NameDialog(props: { title: string; initial: string; onCancel: () => void; onSubmit: (name: string) => Promise<void> }) {
  const [name, setName] = useState(props.initial);
  const [error, setError] = useState<string | null>(null);
  const valid = name.trim() !== "" && !/[\\/:*?"<>|]/.test(name) && name !== "." && name !== "..";
  const submit = async () => {
    try {
      await props.onSubmit(name.trim());
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  return (
    <Modal
      title={props.title}
      onClose={props.onCancel}
      footer={
        <>
          <button onClick={props.onCancel}>{t("Cancelar")}</button>
          <button className="primary" disabled={!valid} onClick={submit}>
            OK
          </button>
        </>
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (valid) submit();
        }}
      >
        <label>
          {t("Nome")}
          <input autoFocus value={name} onChange={(e) => setName(e.target.value)} onFocus={(e) => e.target.select()} />
        </label>
        {!valid && name && <p className="warn small">{t("Nomes não podem conter")} \ / : * ? " &lt; &gt; |</p>}
        {error && <p className="error">{error}</p>}
      </form>
    </Modal>
  );
}
