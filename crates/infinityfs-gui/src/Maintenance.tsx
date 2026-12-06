// Manutenção: integridade, versões, inicialização e bandeja, limpeza de blocos
// sem uso, cache e backup.

import { useEffect, useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import {
  api,
  backendLabel,
  errorMessage,
  fmtTime,
  human,
  StartupSettings,
  Status,
  VerifyResult,
  VersionPolicy,
} from "./api";
import { Spinner, useToast } from "./ui";
import { LanguageSelect } from "./LanguageSelect";
import { t, tx } from "./i18n";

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
      t(
        "Apagar do backend os blocos que nenhum arquivo usa mais? Isso libera espaço e não pode ser desfeito (snapshots antigos do índice podem deixar de ser restauráveis por completo).",
      ),
      { title: t("Liberar espaço"), kind: "warning", okLabel: t("Liberar"), cancelLabel: t("Cancelar") },
    );
    if (!ok) return;
    setCollecting(true);
    try {
      const [n, bytes] = await api.gc();
      toast("success", t("{n} bloco(s) removido(s), {size} liberados.", { n, size: human(bytes) }));
    } catch (e) {
      toast("error", errorMessage(e));
    }
    setCollecting(false);
  };

  return (
    <div className="maintenance">
      <section className="panel">
        <h3>{t("Repositório")}</h3>
        <dl className="facts">
          <dt>{t("Pasta")}</dt>
          <dd className="ellipsis" title={repo.path}>
            {repo.path}
          </dd>
          <dt>Backend</dt>
          <dd className="ellipsis" title={repo.location}>
            {backendLabel(repo.backend)}: {repo.location === "me" ? t("Mensagens Salvas") : repo.location}
          </dd>
          <dt>{t("Criptografia")}</dt>
          <dd>{repo.encrypted ? "AES-256-GCM" : t("desativada")}</dd>
          <dt>{t("Arquivos")}</dt>
          <dd>
            {repo.files} ({human(repo.logicalBytes)})
          </dd>
          <dt>{t("Blocos únicos")}</dt>
          <dd>{repo.uniqueChunks}</dd>
          <dt>{t("No backend")}</dt>
          <dd>
            {human(repo.storedBytes)}
            {saving >= 0.1 && " " + t("(economia de {pct}%)", { pct: saving.toFixed(1) })}
          </dd>
          <dt>{t("Backup do índice")}</dt>
          <dd>{fmtTime(repo.lastBackup)}</dd>
        </dl>
        <div className="row">
          <button
            onClick={() =>
              api
                .backupNow()
                .then(() => toast("success", t("Backup do índice enviado.")))
                .catch((e) => toast("error", errorMessage(e)))
            }
          >
            {t("Enviar backup do índice agora")}
          </button>
        </div>
      </section>

      <section className="panel">
        <h3>{t("Integridade")}</h3>
        <p className="muted">
          {t(
            "Baixa e confere todos os blocos de todos os arquivos (pode demorar e consumir banda). Use depois de restaurar um backup ou para conferir o backend.",
          )}
        </p>
        <button className="primary" disabled={verifying} onClick={verify}>
          {verifying ? (
            <>
              <Spinner /> {t("Verificando…")}
            </>
          ) : (
            t("Verificar integridade")
          )}
        </button>
        {verifyResult && (
          <div className={verifyResult.failures.length ? "error" : "success"}>
            <p>
              {t("{files} arquivo(s), {chunks} bloco(s), {size} conferidos.", {
                files: verifyResult.files,
                chunks: verifyResult.chunks,
                size: human(verifyResult.bytes),
              })}{" "}
              {verifyResult.failures.length ? t("{n} com problema:", { n: verifyResult.failures.length }) : t("tudo íntegro.")}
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

      <VersionsPanel status={status} />

      <StartupPanel status={status} />

      <section className="panel">
        <h3>{t("Idioma")}</h3>
        <LanguageSelect />
      </section>

      <section className="panel">
        <h3>{t("Liberar espaço no backend")}</h3>
        <p className="muted">
          {t(
            "Blocos que nenhum arquivo nem versão guardada usa mais são apagados do backend. Exige a unidade desmontada e nenhum envio pendente.",
          )}
        </p>
        <button
          disabled={collecting || !!repo.mountPoint || status.queue.length > 0}
          onClick={gc}
          title={repo.mountPoint ? t("Desmonte a unidade primeiro") : status.queue.length ? t("Espere os envios terminarem") : ""}
        >
          {collecting ? <Spinner /> : t("Liberar espaço")}
        </button>
      </section>

      <section className="panel">
        <h3>{t("Cache em disco")}</h3>
        <p className="muted">
          {t("Blocos baixados ficam guardados (cifrados) na pasta do repositório para leituras repetidas não irem ao backend.")}
        </p>
        <dl className="facts">
          <dt>{t("Em uso")}</dt>
          <dd>
            {t("{used} de {limit} ({n} bloco(s))", {
              used: human(repo.diskCacheBytes),
              limit: human(repo.diskCacheLimit),
              n: repo.diskCacheBlocks,
            })}
          </dd>
        </dl>
        <button
          disabled={repo.diskCacheBlocks === 0}
          onClick={() =>
            api
              .clearCache()
              .then(() => toast("success", t("Cache em disco esvaziado.")))
              .catch((e) => toast("error", errorMessage(e)))
          }
        >
          {t("Esvaziar cache")}
        </button>
      </section>
    </div>
  );
}

function VersionsPanel({ status }: { status: Status }) {
  const repo = status.repo!;
  const [policy, setPolicy] = useState<VersionPolicy | null>(null);
  const [keep, setKeep] = useState("");
  const [days, setDays] = useState("");
  const [saving, setSaving] = useState(false);
  const toast = useToast();

  useEffect(() => {
    api
      .versionPolicy()
      .then((p) => {
        setPolicy(p);
        setKeep(String(p.keep));
        setDays(String(p.maxDays));
      })
      .catch((e) => toast("error", errorMessage(e)));
  }, []);

  const valid = /^\d+$/.test(keep) && /^\d+$/.test(days);
  const dirty = policy && valid && (Number(keep) !== policy.keep || Number(days) !== policy.maxDays);

  const save = async () => {
    const next = { keep: Number(keep), maxDays: Number(days) };
    if (next.keep === 0 && repo.versions > 0) {
      const ok = await ask(t("Desligar o versionamento apaga as {n} versão(ões) guardada(s) e a lixeira. Continuar?", { n: repo.versions }), {
        title: t("Desligar versões"),
        kind: "warning",
        okLabel: t("Desligar"),
        cancelLabel: t("Cancelar"),
      });
      if (!ok) return;
    }
    setSaving(true);
    try {
      const n = await api.setVersionPolicy(next);
      setPolicy(next);
      toast("success", n > 0 ? t("Retenção salva; {n} versão(ões) fora dela apagada(s).", { n }) : t("Retenção salva."));
    } catch (e) {
      toast("error", errorMessage(e));
    }
    setSaving(false);
  };

  return (
    <section className="panel">
      <h3>{t("Versões e lixeira")}</h3>
      <p className="muted">
        {t("Ao substituir ou apagar um arquivo, o conteúdo anterior é guardado. Partes iguais entre versões não ocupam espaço de novo.")}
      </p>
      <dl className="facts">
        <dt>{t("Guardadas")}</dt>
        <dd>
          {t("{n} versão(ões), {size}", { n: repo.versions, size: human(repo.versionBytes) })}
        </dd>
      </dl>
      <div className="row">
        <label className="grow">
          {t("Versões por arquivo (0 desliga)")}
          <input inputMode="numeric" value={keep} onChange={(e) => setKeep(e.target.value.trim())} />
        </label>
        <label className="grow">
          {t("Apagar após (dias, 0 = nunca)")}
          <input inputMode="numeric" value={days} onChange={(e) => setDays(e.target.value.trim())} />
        </label>
      </div>
      <button disabled={!dirty || saving} onClick={save}>
        {saving ? <Spinner /> : t("Salvar retenção")}
      </button>
    </section>
  );
}

/** Início com o sistema, bandeja e abertura automática deste repositório. */
function StartupPanel({ status }: { status: Status }) {
  const repo = status.repo!;
  const [saved, setSaved] = useState<StartupSettings | null>(null);
  const [trayOnClose, setTrayOnClose] = useState(true);
  const [autostart, setAutostart] = useState(false);
  const [autoOpen, setAutoOpen] = useState(false);
  const [mountPoint, setMountPoint] = useState("");
  const [passphrase, setPassphrase] = useState("");
  const [saving, setSaving] = useState(false);
  const toast = useToast();

  const otherRepo = saved?.autoOpen && saved.autoOpen.repo !== repo.path ? saved.autoOpen.repo : null;
  const thisReady = !!saved?.autoOpen && saved.autoOpen.repo === repo.path && saved.autoOpen.ready;
  const needsPassword = autoOpen && repo.encrypted && !thisReady;

  const load = async () => {
    try {
      const s = await api.startupSettings();
      setSaved(s);
      setTrayOnClose(s.trayOnClose);
      setAutostart(s.autostart);
      const mine = s.autoOpen?.repo === repo.path;
      setAutoOpen(mine);
      setMountPoint(mine ? (s.autoOpen?.mountPoint ?? "") : (repo.mountPoint ?? ""));
    } catch (e) {
      toast("error", errorMessage(e));
    }
  };

  useEffect(() => {
    load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [repo.path]);

  const save = async () => {
    setSaving(true);
    try {
      // Desmarcar aqui só desliga a abertura automática se ela for deste repositório.
      const keepOther = !autoOpen && otherRepo ? saved!.autoOpen : null;
      await api.setStartup({
        trayOnClose,
        autostart,
        autoOpen: autoOpen
          ? { repo: repo.path, mountPoint: mountPoint.trim() || null, passphrase: passphrase || null }
          : keepOther
            ? { repo: keepOther.repo, mountPoint: keepOther.mountPoint, passphrase: null }
            : null,
      });
      setPassphrase("");
      toast("success", t("Preferências de inicialização salvas."));
      await load();
    } catch (e) {
      toast("error", errorMessage(e));
    }
    setSaving(false);
  };

  if (!saved) return null;
  return (
    <section className="panel">
      <h3>{t("Inicialização e bandeja")}</h3>
      <label className="check">
        <input type="checkbox" checked={trayOnClose} onChange={(e) => setTrayOnClose(e.target.checked)} />
        {t("Fechar a janela deixa o InfinityFS na bandeja (a unidade continua montada)")}
      </label>
      <label className="check">
        <input type="checkbox" checked={autostart} onChange={(e) => setAutostart(e.target.checked)} />
        {t("Iniciar com o sistema, só na bandeja")}
      </label>
      <label className="check">
        <input type="checkbox" checked={autoOpen} onChange={(e) => setAutoOpen(e.target.checked)} />
        {t("Ao iniciar, abrir este repositório")}
      </label>
      {otherRepo && !autoOpen && (
        <p className="muted small">
          {tx("Hoje o repositório aberto ao iniciar é {repo}.", { repo: <strong>{otherRepo}</strong> })}
        </p>
      )}
      {autoOpen && (
        <div className="indent">
          <label>
            {t("e montar em (vazio: só abrir)")}
            <input value={mountPoint} onChange={(e) => setMountPoint(e.target.value)} placeholder="T:" />
          </label>
          {repo.encrypted && (
            <label>
              {t("Senha do repositório")} {thisReady ? t("(já guardada; preencha só para trocar)") : ""}
              <input type="password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} />
            </label>
          )}
          {repo.encrypted && (
            <p className="muted small">
              {t(
                "A senha fica no cofre do sistema (Gerenciador de Credenciais do Windows / Keychain do macOS), não em arquivo. Quem usar esta conta do computador consegue abrir o repositório sem digitá-la.",
              )}
            </p>
          )}
        </div>
      )}
      <div className="row">
        <button className="primary" disabled={saving || (needsPassword && !passphrase)} onClick={save}>
          {saving ? <Spinner /> : null} {t("Salvar")}
        </button>
      </div>
    </section>
  );
}
