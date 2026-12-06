// Monitor de transferências: velocidade, transferências em andamento, fila
// de envio, contadores e registro de eventos.

import { useMemo, useState } from "react";
import { fmtClock, human, LogEntry, rate, Status, Transfer } from "./api";
import type { RatePoint } from "./App";
import { Progress } from "./ui";
import { t, t as tr } from "./i18n";

export default function Monitor(props: { status: Status; log: LogEntry[]; history: RatePoint[] }) {
  const { status, history } = props;
  const c = status.counters;
  const last = history[history.length - 1] ?? { up: 0, down: 0 };
  const avg = (k: "up" | "down") => {
    const w = history.slice(-10);
    return w.length ? w.reduce((s, p) => s + p[k], 0) / w.length : 0;
  };

  // Transferências de arquivo em destaque; blocos baixados sob demanda à parte.
  const blocks = status.transfers.filter((t) => t.kind === "download" && t.label.startsWith("bloco "));
  const files = status.transfers.filter((t) => !blocks.includes(t));
  const readHits = c.hitsMemory + c.hitsDisk;
  const readTotal = readHits + c.chunksDown;

  return (
    <div className="monitor">
      <section className="panel chart-panel">
        <div className="row between">
          <h3>{t("Velocidade")}</h3>
          <div className="legend">
            <span className="up">■ {t("envio")} {rate(last.up)}</span>
            <span className="down">■ {t("recebimento")} {rate(last.down)}</span>
          </div>
        </div>
        <RateChart history={history} />
        <div className="muted small">
          {t("Média (10 s):")} ↑ {rate(avg("up"))} · ↓ {rate(avg("down"))}
        </div>
      </section>

      <section className="panel stats">
        <h3>{t("Nesta sessão")}</h3>
        <dl className="facts">
          <dt>{t("Enviado")}</dt>
          <dd>
            {t("{size} em {n} bloco(s)", { size: human(c.bytesUp), n: c.chunksUp })}
          </dd>
          <dt>{t("Deduplicado")}</dt>
          <dd>{t("{n} bloco(s) não precisaram ser enviados", { n: c.chunksDedup })}</dd>
          <dt>{t("Recebido")}</dt>
          <dd>
            {t("{size} em {n} bloco(s)", { size: human(c.bytesDown), n: c.chunksDown })}
          </dd>
          <dt>{t("Leituras do cache")}</dt>
          <dd>
            {t("{pct}% ({mem} memória, {disk} disco)", {
              pct: readTotal ? Math.round((100 * readHits) / readTotal) : 0,
              mem: c.hitsMemory,
              disk: c.hitsDisk,
            })}
          </dd>
        </dl>
      </section>

      <section className="panel transfers">
        <h3>
          {t("Em andamento")} <span className="muted">({files.length})</span>
        </h3>
        {files.length === 0 && <p className="muted">{t("Nenhuma transferência no momento.")}</p>}
        {files.map((t) => (
          <TransferRow key={t.id} t={t} />
        ))}
        {blocks.length > 0 && (
          <>
            <h4>{t("Blocos sendo baixados ({n})", { n: blocks.length })}</h4>
            {blocks.map((t) => (
              <TransferRow key={t.id} t={t} compact />
            ))}
          </>
        )}
      </section>

      <section className="panel queue">
        <h3>
          {t("Fila de envio")} <span className="muted">({status.queue.length})</span>
        </h3>
        {status.queue.length === 0 ? (
          <p className="muted">{t("Tudo enviado.")}</p>
        ) : (
          <>
            <p className="muted small">
              {t(
                "{size} aguardando. Os arquivos já estão seguros no disco local e são enviados em segundo plano.",
                { size: human(status.queue.reduce((s, q) => s + q.size, 0)) },
              )}
            </p>
            <ul className="plain">
              {status.queue.slice(0, 200).map((q) => (
                <li key={q.path} className="row between">
                  <span className="ellipsis">{q.path}</span>
                  <span className="muted">{human(q.size)}</span>
                </li>
              ))}
            </ul>
          </>
        )}
      </section>

      <LogPanel log={props.log} />
    </div>
  );
}

function TransferRow({ t, compact }: { t: Transfer; compact?: boolean }) {
  const elapsed = Math.max(1, Date.now() / 1000 - t.started);
  const speed = t.done / elapsed;
  const eta = t.total > t.done && speed > 0 ? (t.total - t.done) / speed : null;
  return (
    <div className={`transfer ${compact ? "compact" : ""}`}>
      <div className="row between">
        <span className="ellipsis" title={t.label}>
          <span className={`dir ${t.kind}`}>{t.kind === "upload" ? "↑" : "↓"}</span> {transferLabel(t.label)}
        </span>
        <span className="muted small nowrap">
          {human(t.done)}
          {t.total > 0 && " " + tr("de") + " " + human(t.total)}
          {!compact && ` · ${rate(speed)}`}
          {!compact && eta !== null && ` · ${fmtEta(eta)}`}
        </span>
      </div>
      <Progress value={t.done} total={t.total} />
    </div>
  );
}

/** O backend rotula leituras sob demanda como "bloco <id>". */
function transferLabel(label: string): string {
  return label.startsWith("bloco ") ? tr("bloco") + label.slice(5) : label;
}

function fmtEta(secs: number): string {
  if (secs < 60) return `${Math.ceil(secs)} s`;
  if (secs < 3600) return `${Math.ceil(secs / 60)} min`;
  return `${(secs / 3600).toFixed(1)} h`;
}

function RateChart({ history }: { history: RatePoint[] }) {
  const W = 600;
  const H = 120;
  const N = 90;
  const max = Math.max(64 * 1024, ...history.map((p) => Math.max(p.up, p.down)));
  const path = (k: "up" | "down") => {
    if (history.length < 2) return "";
    const x0 = W - (history.length - 1) * (W / (N - 1));
    const pts = history.map((p, i) => `${(x0 + i * (W / (N - 1))).toFixed(1)},${(H - (p[k] / max) * (H - 6)).toFixed(1)}`);
    return `M${x0.toFixed(1)},${H} L${pts.join(" L")} L${W},${H} Z`;
  };
  return (
    <svg className="chart" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" role="img" aria-label={tr("Gráfico de velocidade")}>
      <line x1="0" y1={H / 2} x2={W} y2={H / 2} className="grid" />
      <path d={path("down")} className="area down" />
      <path d={path("up")} className="area up" />
      <text x="4" y="12" className="axis">
        {rate(max)}
      </text>
    </svg>
  );
}

function LogPanel({ log }: { log: LogEntry[] }) {
  const [onlyProblems, setOnlyProblems] = useState(false);
  const rows = useMemo(
    () => [...log].reverse().filter((e) => !onlyProblems || e.level !== "info"),
    [log, onlyProblems],
  );
  return (
    <section className="panel log">
      <div className="row between">
        <h3>{tr("Registro")}</h3>
        <label className="check small">
          <input type="checkbox" checked={onlyProblems} onChange={(e) => setOnlyProblems(e.target.checked)} />
          {tr("só avisos e erros")}
        </label>
      </div>
      {rows.length === 0 && <p className="muted">{tr("Nenhum evento.")}</p>}
      <ul className="plain">
        {rows.map((e) => (
          <li key={e.seq} className={`log-${e.level}`}>
            <span className="muted nowrap">{fmtClock(e.time)}</span> {e.message}
          </li>
        ))}
      </ul>
    </section>
  );
}
