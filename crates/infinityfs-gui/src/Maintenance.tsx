// Manutenção: integridade, limpeza de blocos sem uso, cache e backup.

import { useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { api, backendLabel, errorMessage, fmtTime, human, Status, VerifyResult } from "./api";
import { Spinner, useToast } from "./ui";

export default function Maintenance({ status }: { status: Status }) {
  const repo = status.repo!;
  const [verifying, setVerifying] = useState(false);
  const [verifyResult, setVerifyResult] = useState<VerifyResult | null>(null);
  const [collecting, setCollecting] = useState(false);
  const toast = useToast();
  const saving = repo.logicalBytes > 0 ? 100 * (1 - repo.storedBytes / repo.logicalBytes) : 0;

  const verify = async () => {
    setVerifying(true);
    setVerifyResult(null);
    try {
      setVerifyResult(await api.verify());
    } catch (e) {
      toast("error", errorMessage(e));
    }
    setVerifying(false);
  };

  const gc = async () => {
    const ok = await ask(
      "Apagar do backend os blocos que nenhum arquivo usa mais? Isso libera espaço e não pode ser desfeito " +
        "(snapshots antigos do índice podem deixar de ser restauráveis por completo).",
      { title: "Liberar espaço", kind: "warning", okLabel: "Liberar", cancelLabel: "Cancelar" },
    );
    if (!ok) return;
    setCollecting(true);
    try {
      const [n, bytes] = await api.gc();
      toast("success", `${n} bloco(s) removido(s), ${human(bytes)} liberados.`);
    } catch (e) {
      toast("error", errorMessage(e));
    }
    setCollecting(false);
  };

  return (
    <div className="maintenance">
      <section className="panel">
        <h3>Repositório</h3>
        <dl className="facts">
          <dt>Pasta</dt>
          <dd className="ellipsis" title={repo.path}>
            {repo.path}
          </dd>
          <dt>Backend</dt>
          <dd>{backendLabel(repo.backend)}</dd>
          <dt>Criptografia</dt>
          <dd>{repo.encrypted ? "AES-256-GCM" : "desativada"}</dd>
          <dt>Arquivos</dt>
          <dd>
            {repo.files} ({human(repo.logicalBytes)})
          </dd>
          <dt>Blocos únicos</dt>
          <dd>{repo.uniqueChunks}</dd>
          <dt>No backend</dt>
          <dd>
            {human(repo.storedBytes)}
            {saving >= 0.1 && ` (economia de ${saving.toFixed(1)}%)`}
          </dd>
          <dt>Backup do índice</dt>
          <dd>{fmtTime(repo.lastBackup)}</dd>
        </dl>
        <div className="row">
          <button
            onClick={() =>
              api
                .backupNow()
                .then(() => toast("success", "Backup do índice enviado."))
                .catch((e) => toast("error", errorMessage(e)))
            }
          >
            Enviar backup do índice agora
          </button>
        </div>
      </section>

      <section className="panel">
        <h3>Integridade</h3>
        <p className="muted">
          Baixa e confere todos os blocos de todos os arquivos (pode demorar e consumir banda). Use depois de restaurar um
          backup ou para conferir o backend.
        </p>
        <button className="primary" disabled={verifying} onClick={verify}>
          {verifying ? (
            <>
              <Spinner /> Verificando…
            </>
          ) : (
            "Verificar integridade"
          )}
        </button>
        {verifyResult && (
          <div className={verifyResult.failures.length ? "error" : "success"}>
            <p>
              {verifyResult.files} arquivo(s), {verifyResult.chunks} bloco(s), {human(verifyResult.bytes)} conferidos —{" "}
              {verifyResult.failures.length ? `${verifyResult.failures.length} com problema:` : "tudo íntegro."}
            </p>
            {verifyResult.failures.length > 0 && (
              <ul>
                {verifyResult.failures.map(([p, e]) => (
                  <li key={p}>
                    <strong>{p}</strong>: {e}
                  </li>
                ))}
              </ul>
            )}
          </div>
        )}
      </section>

      <section className="panel">
        <h3>Liberar espaço no backend</h3>
        <p className="muted">
          Arquivos apagados deixam blocos sem uso no backend. Exige a unidade desmontada e nenhum envio pendente.
        </p>
        <button
          disabled={collecting || !!repo.mountPoint || status.queue.length > 0}
          onClick={gc}
          title={repo.mountPoint ? "Desmonte a unidade primeiro" : status.queue.length ? "Espere os envios terminarem" : ""}
        >
          {collecting ? <Spinner /> : "Liberar espaço"}
        </button>
      </section>

      <section className="panel">
        <h3>Cache em disco</h3>
        <p className="muted">
          Blocos baixados ficam guardados (cifrados) na pasta do repositório para leituras repetidas não irem ao backend.
        </p>
        <dl className="facts">
          <dt>Em uso</dt>
          <dd>
            {human(repo.diskCacheBytes)} de {human(repo.diskCacheLimit)} ({repo.diskCacheBlocks} bloco(s))
          </dd>
        </dl>
        <button
          disabled={repo.diskCacheBlocks === 0}
          onClick={() =>
            api
              .clearCache()
              .then(() => toast("success", "Cache em disco esvaziado."))
              .catch((e) => toast("error", errorMessage(e)))
          }
        >
          Esvaziar cache
        </button>
      </section>
    </div>
  );
}
