import { useUpdates } from "./Updates";
import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, errorMessage, LogEntry, Status } from "./api";
import RepoPicker from "./RepoPicker";
import Workspace from "./Workspace";
import { Modal, Progress, Spinner, useToast } from "./ui";
import { t, tx } from "./i18n";

/** Um ponto do histórico de velocidade (bytes/s). */
export interface RatePoint {
  up: number;
  down: number;
}

const HISTORY = 90; // segundos no gráfico
const LOG_KEEP = 300;

/** Consulta o estado do backend a cada segundo e acumula registro e velocidades. */
function useMonitor() {
  const [status, setStatus] = useState<Status | null>(null);
  const [log, setLog] = useState<LogEntry[]>([]);
  const [history, setHistory] = useState<RatePoint[]>([]);
  const lastSeq = useRef(0);
  const prev = useRef<{ t: number; up: number; down: number } | null>(null);
  const repoPath = useRef<string | null>(null);

  const poll = useCallback(async () => {
    try {
      const s = await api.status(lastSeq.current);
      const path = s.repo?.path ?? null;
      if (path !== repoPath.current) {
        // Outro repositório (ou nenhum): recomeça o registro e o gráfico.
        repoPath.current = path;
        prev.current = null;
        setHistory([]);
        setLog([]);
        if (!path) lastSeq.current = 0;
      }
      if (s.log.length) {
        lastSeq.current = s.log[s.log.length - 1].seq;
        setLog((l) => [...l, ...s.log].slice(-LOG_KEEP));
      }
      if (s.repo) {
        const now = performance.now();
        const p = prev.current;
        if (p) {
          const dt = Math.max(0.2, (now - p.t) / 1000);
          const point = {
            up: Math.max(0, s.counters.bytesUp - p.up) / dt,
            down: Math.max(0, s.counters.bytesDown - p.down) / dt,
          };
          setHistory((h) => [...h, point].slice(-HISTORY));
        }
        prev.current = { t: now, up: s.counters.bytesUp, down: s.counters.bytesDown };
      }
      setStatus(s);
    } catch {
      // backend ocupado; tenta de novo no próximo ciclo
    }
  }, []);

  useEffect(() => {
    poll();
    const id = setInterval(poll, 1000);
    return () => clearInterval(id);
  }, [poll]);

  return { status, log, history, refresh: poll };
}

export default function App() {
  const { status, log, history, refresh } = useMonitor();
  const [exiting, setExiting] = useState(false);
  const toast = useToast();
  const updates = useUpdates(status !== null);

  // Menu da bandeja no idioma da interface.
  useEffect(() => {
    api.setTrayLabels(t("Abrir o InfinityFS"), t("Sair")).catch(() => {});
  }, []);

  // Fechar a janela com um repositório aberto: desmonta, espera os envios e sai.
  useEffect(() => {
    const un = listen("close-requested", async () => {
      setExiting(true);
      try {
        await api.closeRepo(false);
      } catch (e) {
        toast("error", errorMessage(e));
      }
      await api.exitApp();
    });
    return () => {
      un.then((f) => f());
    };
  }, [toast]);

  // Avisos do início automático (ex.: não conseguiu montar a unidade).
  useEffect(() => {
    const id = setInterval(async () => {
      const notice = await api.takeNotice().catch(() => null);
      if (notice) toast("error", notice);
    }, 2000);
    return () => clearInterval(id);
  }, [toast]);

  if (!status) {
    return (
      <div className="center-screen">
        <Spinner />
      </div>
    );
  }

  return (
    <>
      {status.repo ? (
        <Workspace status={status} log={log} history={history} refresh={refresh} />
      ) : (
        <RepoPicker updates={updates} onOpened={refresh} />
      )}
      {exiting && (
        <Modal title={t("Saindo do InfinityFS")}>
          <p>{t("Desmontando a unidade, terminando os envios e salvando o backup do índice…")}</p>
          {status.queue.length > 0 && (
            <p>{tx("{n} arquivo(s) ainda sendo enviado(s).", { n: <strong>{status.queue.length}</strong> })}</p>
          )}
          <Progress value={0} total={0} indeterminate />
          <div className="row end">
            <button
              className="danger"
              onClick={async () => {
                await api.closeRepo(true).catch(() => {});
                await api.exitApp();
              }}
            >
              {t("Sair sem esperar")}
            </button>
          </div>
          <p className="muted small">{t("Envios interrompidos são retomados na próxima vez que o repositório for aberto.")}</p>
        </Modal>
      )}
    </>
  );
}
