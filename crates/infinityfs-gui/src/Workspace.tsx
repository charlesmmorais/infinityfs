// Repositório aberto: cabeçalho (montagem, backup, fechar) e abas.

import { useEffect, useState } from "react";
import { useRepoApi, backendLabel, errorMessage, human, LogEntry, MountPoints, rate, Status } from "./api";
import type { RatePoint } from "./App";
import FileBrowser from "./FileBrowser";
import Monitor from "./Monitor";
import Maintenance from "./Maintenance";
import { Modal, Progress, Spinner, useToast } from "./ui";
import logo from "./logo.svg";
import { t, tx } from "./i18n";

type Tab = "files" | "transfers" | "maintenance";

export default function Workspace(props: { status: Status; log: LogEntry[]; history: RatePoint[]; refresh: () => void }) {
  const api = useRepoApi();
  const { status, history } = props;
  const repo = status.repo!;
  const [tab, setTab] = useState<Tab>("files");
  const [closing, setClosing] = useState(false);
  const toast = useToast();

  const active = status.transfers.length + status.queue.length;
  const last = history[history.length - 1] ?? { up: 0, down: 0 };

  const close = async (force: boolean) => {
    setClosing(true);
    try {
      await api.closeRepo(force);
    } catch (e) {
      toast("error", errorMessage(e));
    }
    setClosing(false);
    props.refresh();
  };

  return (
    <div className="workspace">
      <header className="topbar">
        <div className="row">
          <img src={logo} alt="" width={30} height={30} />
          <div>
            <div className="repo-name">{repo.name}</div>
            <div className="muted small" title={repo.location}>
              {backendLabel(repo.backend)} · {t("{n} arquivo(s)", { n: repo.files })} · {human(repo.logicalBytes)}
              {" · "}
              {repo.encrypted ? t("cifrado") : t("sem criptografia")}
            </div>
          </div>
        </div>
        <div className="row">
          <div className="speed" title={t("Velocidade atual (envio / recebimento)")}>
            <span className="up">↑ {rate(last.up)}</span>
            <span className="down">↓ {rate(last.down)}</span>
          </div>
          <MountControl backend={repo.backend} mountPoint={repo.mountPoint} refresh={props.refresh} />
          <button
            onClick={() =>
              api
                .backupNow()
                .then(() => toast("success", t("Backup do índice enviado.")))
                .catch((e) => toast("error", errorMessage(e)))
            }
          >
            {t("Backup")}
          </button>
          <button onClick={() => close(false)}>{t("Fechar")}</button>
        </div>
      </header>

      <nav className="tabs">
        <button className={tab === "files" ? "on" : ""} onClick={() => setTab("files")}>
          {t("Arquivos")}
        </button>
        <button className={tab === "transfers" ? "on" : ""} onClick={() => setTab("transfers")}>
          {t("Transferências")} {active > 0 && <span className="count">{active}</span>}
        </button>
        <button className={tab === "maintenance" ? "on" : ""} onClick={() => setTab("maintenance")}>
          {t("Manutenção")}
        </button>
      </nav>

      <main>
        {tab === "files" && <FileBrowser status={status} />}
        {tab === "transfers" && <Monitor status={status} log={props.log} history={history} />}
        {tab === "maintenance" && <Maintenance status={status} />}
      </main>

      {closing && (
        <Modal title={t("Fechando o repositório")}>
          <p>{t("Desmontando, terminando os envios e salvando o backup do índice…")}</p>
          {status.queue.length > 0 && (
            <p>{tx("{n} arquivo(s) ainda sendo enviado(s).", { n: <strong>{status.queue.length}</strong> })}</p>
          )}
          <Progress value={0} total={0} indeterminate />
          <div className="row end">
            <button className="danger" onClick={() => close(true)}>
              {t("Fechar sem esperar")}
            </button>
          </div>
          <p className="muted small">{t("Envios interrompidos são retomados na próxima vez que o repositório for aberto.")}</p>
        </Modal>
      )}
    </div>
  );
}

function MountControl({ backend, mountPoint, refresh }: { backend: string; mountPoint: string | null; refresh: () => void }) {
  const api = useRepoApi();
  const [points, setPoints] = useState<MountPoints | null>(null);
  const [choice, setChoice] = useState("");
  const [busy, setBusy] = useState(false);
  const toast = useToast();

  useEffect(() => {
    if (mountPoint) return;
    api.mountPoints().then((p) => {
      setPoints(p);
      const preferred = backend === "onedrive" ? "O:" : "T:";
      setChoice(p.free.includes(preferred) ? preferred : p.default);
    });
  }, [mountPoint, backend, api]);

  const run = async (f: () => Promise<unknown>, ok: string) => {
    setBusy(true);
    try {
      await f();
      toast("success", ok);
    } catch (e) {
      toast("error", errorMessage(e));
    }
    setBusy(false);
    refresh();
  };

  if (mountPoint) {
    return (
      <div className="mount on">
        <span title={t("Unidade montada")}>● {mountPoint}</span>
        <button disabled={busy} onClick={() => run(api.unmount, t("{point} desmontado.", { point: mountPoint }))}>
          {busy ? <Spinner /> : t("Desmontar")}
        </button>
      </div>
    );
  }
  if (!points?.supported) return null;
  return (
    <div className="mount">
      {points.free.length > 0 ? (
        <select value={choice} onChange={(e) => setChoice(e.target.value)} title={t("Letra da unidade")}>
          {points.free.map((l) => (
            <option key={l}>{l}</option>
          ))}
        </select>
      ) : (
        <input value={choice} onChange={(e) => setChoice(e.target.value)} title={t("Pasta onde montar")} />
      )}
      <button className="primary" disabled={busy || !choice} onClick={() => run(() => api.mount(choice), t("Montado em {point}.", { point: choice }))}>
        {busy ? <Spinner /> : t("Montar")}
      </button>
    </div>
  );
}
