// Versões anteriores de um arquivo: baixar, restaurar ou apagar.

import { useEffect, useState } from "react";
import { ask, open as openDialog } from "@tauri-apps/plugin-dialog";
import { useRepoApi, Entry, errorMessage, fmtTime, human, Version } from "./api";
import { Modal, Spinner, useToast } from "./ui";
import { t } from "./i18n";

export default function VersionsDialog(props: { entry: Entry; onClose: (changed: boolean) => void }) {
  const api = useRepoApi();
  const { entry } = props;
  const [versions, setVersions] = useState<Version[] | null>(null);
  const [busy, setBusy] = useState<number | null>(null);
  const [changed, setChanged] = useState(false);
  const toast = useToast();

  const load = () =>
    api
      .fileVersions(entry.path)
      .then(setVersions)
      .catch((e) => toast("error", errorMessage(e)));
  useEffect(() => {
    load();
  }, []);

  const run = async (id: number, f: () => Promise<unknown>, ok?: string) => {
    setBusy(id);
    try {
      await f();
      if (ok) toast("success", ok);
      await load();
    } catch (e) {
      toast("error", errorMessage(e));
    }
    setBusy(null);
  };

  const restore = (v: Version) =>
    run(
      v.id,
      async () => {
        await api.restoreVersion(v.id, null);
        setChanged(true);
      },
      t("{name} voltou à versão de {date}. A versão que estava em uso foi guardada no histórico.", { name: entry.name, date: fmtTime(v.modified) }),
    );

  const download = async (v: Version) => {
    const dest = await openDialog({ directory: true, title: t("Baixar a versão para…") });
    if (typeof dest !== "string") return;
    run(v.id, async () => {
      const out = await api.downloadVersion(v.id, dest);
      toast("success", t("Versão salva em {path}", { path: out }));
    });
  };

  const remove = async (v: Version) => {
    const ok = await ask(t("Apagar a versão de {date}? Não dá para desfazer.", { date: fmtTime(v.modified) }), {
      title: t("Apagar versão"),
      kind: "warning",
      okLabel: t("Apagar"),
      cancelLabel: t("Cancelar"),
    });
    if (ok) run(v.id, () => api.deleteVersion(v.id));
  };

  return (
    <Modal
      title={t("Versões: {name}", { name: entry.name })}
      wide
      onClose={() => props.onClose(changed)}
      footer={<button onClick={() => props.onClose(changed)}>{t("Fechar")}</button>}
    >
      <p className="muted small">
        {t(
          "Cada vez que o arquivo é substituído ou apagado, o conteúdo anterior é guardado aqui (veja a retenção em Manutenção). Versões não ocupam espaço extra no que for igual entre elas.",
        )}
      </p>
      {versions === null ? (
        <div className="center">
          <Spinner />
        </div>
      ) : (
        <div className="scroll">
          <table className="files">
            <thead>
              <tr>
                <th>{t("Modificado em")}</th>
                <th className="num">{t("Tamanho")}</th>
                <th>{t("Guardada em")}</th>
                <th />
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>{fmtTime(entry.modified)}</td>
                <td className="num">{human(entry.size)}</td>
                <td>
                  <span className="badge">{t("versão atual")}</span>
                </td>
                <td />
              </tr>
              {versions.map((v) => (
                <tr key={v.id}>
                  <td>{fmtTime(v.modified)}</td>
                  <td className="num">{human(v.size)}</td>
                  <td>
                    {fmtTime(v.archived)}
                    {v.deleted && <span className="muted small"> ({t("apagado")})</span>}
                  </td>
                  <td className="actions">
                    {busy === v.id ? (
                      <Spinner />
                    ) : (
                      <>
                        <button className="small" disabled={busy !== null} onClick={() => download(v)}>
                          {t("Baixar")}
                        </button>
                        <button className="small primary" disabled={busy !== null} onClick={() => restore(v)}>
                          {t("Restaurar")}
                        </button>
                        <button className="small danger" disabled={busy !== null} onClick={() => remove(v)}>
                          {t("Apagar")}
                        </button>
                      </>
                    )}
                  </td>
                </tr>
              ))}
              {versions.length === 0 && (
                <tr className="placeholder">
                  <td colSpan={4}>{t("Nenhuma versão anterior.")}</td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}
    </Modal>
  );
}
