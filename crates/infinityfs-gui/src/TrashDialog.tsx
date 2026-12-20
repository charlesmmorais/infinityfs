// Arquivos apagados que ainda podem ser recuperados.

import { useEffect, useMemo, useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { useRepoApi, errorMessage, fileName, fmtTime, human, parentPath, Version } from "./api";
import { Modal, Spinner, useToast } from "./ui";
import { t } from "./i18n";

export default function TrashDialog(props: { cwd: string; onClose: (changed: boolean) => void }) {
  const api = useRepoApi();
  const [all, setAll] = useState(props.cwd === "/");
  const [items, setItems] = useState<Version[] | null>(null);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [busy, setBusy] = useState(false);
  const [changed, setChanged] = useState(false);
  const toast = useToast();
  const prefix = all ? "/" : props.cwd;

  const load = () =>
    api
      .deletedFiles(prefix)
      .then((v) => {
        setItems(v);
        setSelected(new Set());
      })
      .catch((e) => toast("error", errorMessage(e)));
  useEffect(() => {
    setItems(null);
    load();
  }, [prefix]);

  const chosen = useMemo(() => (items ?? []).filter((v) => selected.has(v.id)), [items, selected]);
  const toggle = (id: number) => {
    const next = new Set(selected);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    setSelected(next);
  };

  const restore = async () => {
    setBusy(true);
    let ok = 0;
    for (const v of chosen) {
      try {
        await api.restoreVersion(v.id, null);
        ok++;
      } catch (e) {
        toast("error", `${v.path}: ${errorMessage(e)}`);
      }
    }
    if (ok) {
      toast("success", t("{n} arquivo(s) recuperado(s).", { n: ok }));
      setChanged(true);
    }
    setBusy(false);
    load();
  };

  const purge = async () => {
    const yes = await ask(
      t(
        "Apagar de vez {n} arquivo(s) e todo o histórico deles? Não dá para desfazer. O espaço no backend é liberado em Manutenção → Liberar espaço.",
        { n: chosen.length },
      ),
      { title: t("Apagar de vez"), kind: "warning", okLabel: t("Apagar de vez"), cancelLabel: t("Cancelar") },
    );
    if (!yes) return;
    setBusy(true);
    try {
      await api.purgeDeleted(chosen.map((v) => v.path));
    } catch (e) {
      toast("error", errorMessage(e));
    }
    setBusy(false);
    load();
  };

  return (
    <Modal
      title={t("Lixeira")}
      wide
      onClose={busy ? undefined : () => props.onClose(changed)}
      footer={
        <>
          <span className="muted small grow">{chosen.length > 0 && t("{n} selecionado(s)", { n: chosen.length })}</span>
          <button className="danger" disabled={busy || !chosen.length} onClick={purge}>
            {t("Apagar de vez")}
          </button>
          <button className="primary" disabled={busy || !chosen.length} onClick={restore}>
            {busy ? <Spinner /> : t("Recuperar")}
          </button>
        </>
      }
    >
      <div className="row between">
        <p className="muted small">{t("Arquivos apagados ficam aqui enquanto a retenção de versões permitir.")}</p>
        {props.cwd !== "/" && (
          <label className="check small">
            <input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} />
            {t("Todo o repositório")}
          </label>
        )}
      </div>
      {items === null ? (
        <div className="center">
          <Spinner />
        </div>
      ) : (
        <div className="scroll">
          <table className="files">
            <thead>
              <tr>
                <th />
                <th>{t("Nome")}</th>
                <th>{t("Pasta")}</th>
                <th className="num">{t("Tamanho")}</th>
                <th>{t("Apagado em")}</th>
              </tr>
            </thead>
            <tbody>
              {items.map((v) => (
                <tr key={v.id} className={selected.has(v.id) ? "sel" : ""} onClick={() => toggle(v.id)}>
                  <td>
                    <input type="checkbox" readOnly checked={selected.has(v.id)} />
                  </td>
                  <td>{fileName(v.path)}</td>
                  <td className="muted">{parentPath(v.path)}</td>
                  <td className="num">{human(v.size)}</td>
                  <td>{fmtTime(v.archived)}</td>
                </tr>
              ))}
              {items.length === 0 && (
                <tr className="placeholder">
                  <td colSpan={5}>{all ? t("Nada na lixeira.") : t("Nada na lixeira nesta pasta.")}</td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}
    </Modal>
  );
}
