import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { lang } from "./i18n";
import { Modal } from "./ui";

type Info = { version: string; enabled: boolean; pending: string | null; rollback: boolean; failed: string | null };
const labels = {
  pt: ["Atualizações", "Verificar agora", "Verificar a cada 24 horas", "Baixar e ativar na próxima abertura", "Preparada para a próxima abertura", "Cancelar atualização", "Voltar à versão anterior", "Versão descartada", "Esta compilação não tem uma chave de atualização compatível.", "Nenhuma nova versão assinada disponível.", "Falha na verificação ou transferência. A versão atual foi mantida.", "Fechar", "Alteração salva. Saia pelo menu da bandeja e abra o aplicativo novamente.", "Confirmar?", "Preparar automaticamente as versões assinadas"],
  en: ["Updates", "Check now", "Check every 24 hours", "Download and activate on next launch", "Ready for next launch", "Cancel update", "Restore previous version", "Discarded version", "This build has no compatible update key.", "No new signed version available.", "Check or transfer failed. Current version kept.", "Close", "Saved. Quit from the tray and reopen the app.", "Confirm?", "Automatically prepare signed versions"],
  es: ["Actualizaciones","Buscar ahora","Buscar cada 24 horas","Descargar y activar al abrir","Lista para el próximo inicio","Cancelar actualización","Volver a la versión anterior","Versión descartada","Sin clave compatible.","No hay versiones firmadas nuevas.","Error de verificación o descarga. Se conservó la versión actual.","Cerrar","Guardado. Sal desde la bandeja y vuelve a abrir.","¿Confirmar?","Preparar versiones firmadas automáticamente"],
  fr: ["Mises à jour","Vérifier","Vérifier toutes les 24 h","Télécharger pour le prochain démarrage","Prête au prochain démarrage","Annuler la mise à jour","Restaurer la version précédente","Version rejetée","Clé incompatible ou absente.","Aucune nouvelle version signée.","Échec de vérification ou de transfert. Version actuelle conservée.","Fermer","Enregistré. Quittez depuis la zone de notification et relancez.","Confirmer ?","Préparer automatiquement les versions signées"],
  it: ["Aggiornamenti","Verifica","Controlla ogni 24 ore","Scarica e attiva al prossimo avvio","Pronta al prossimo avvio","Annulla aggiornamento","Ripristina la versione precedente","Versione scartata","Chiave non disponibile.","Nessuna nuova versione firmata.","Verifica o trasferimento non riuscito. Versione attuale mantenuta.","Chiudi","Salvato. Esci dalla barra e riapri.","Confermare?","Prepara automaticamente le versioni firmate"],
  de: ["Updates","Jetzt prüfen","Alle 24 Stunden prüfen","Beim nächsten Start aktivieren und jetzt laden","Beim nächsten Start bereit","Update abbrechen","Vorherige Version wiederherstellen","Verworfene Version","Kein passender Schlüssel.","Keine neue signierte Version verfügbar.","Prüfung oder Download fehlgeschlagen. Aktuelle Version bleibt erhalten.","Schließen","Gespeichert. Über das Infobereich-Menü beenden und neu starten.","Bestätigen?","Signierte Versionen automatisch vorbereiten"],
  ru: ["Обновления","Проверить","Проверять каждые 24 часа","Скачать и применить при запуске","Готово к следующему запуску","Отменить обновление","Вернуть предыдущую версию","Отклонённая версия","Нет подходящего ключа.","Новых подписанных версий нет.","Ошибка проверки или загрузки. Сохранена текущая версия.","Закрыть","Сохранено. Выйдите через трей и откройте снова.","Подтвердить?","Автоматически готовить подписанные версии"],
  ja: ["更新","今すぐ確認","24 時間ごとに確認","ダウンロードして次回起動時に適用","次回起動時に適用","更新を取り消す","前のバージョンに戻す","破棄したバージョン","対応する鍵がありません。","新しい署名付きバージョンはありません。","確認または転送に失敗しました。現在の版を維持します。","閉じる","保存しました。トレイから終了して再起動してください。","確認しますか？","署名付きバージョンを自動準備"],
  zh: ["更新","立即检查","每 24 小时检查","下载并在下次启动时启用","下次启动时启用","取消更新","恢复上一版本","已放弃的版本","没有兼容的密钥。","没有新的签名版本。","验证或下载失败。保留当前版本。","关闭","已保存。请从托盘退出并重新打开。","确认？","自动准备签名版本"],
}[lang];
const key = "infinityfs.update.mode";
let working = false;
const info = () => invoke<Info>("update_info");

export function useUpdates(ready: boolean) {
  const [data, setData] = useState<Info>();
  const [mode, setMode] = useState(() => localStorage.getItem(key) || "check");
  const [offer, setOffer] = useState("");
  const [message, setMessage] = useState("");
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);

  function change(value: string) {
    localStorage.setItem(key, value);
    setMode(value);
  }

  async function run(action: "check" | "auto" | "download" | "undo") {
    if (working) return;
    working = true;
    setBusy(true);
    setMessage("");
    setConfirm(false);
    try {
      if (action === "undo") {
        await invoke("undo_update");
        setOffer("");
        setMessage(labels[12]);
      } else {
        const next = action === "download" ? offer : await invoke<string | null>("check_update");
        setOffer(next || "");
        if (!next) setMessage(labels[9]);
        if (next && (action === "download" || (action === "auto" && localStorage.getItem(key) === "auto"))) {
          await invoke("stage_update", { version: next });
          setOffer("");
          setMessage(labels[12]);
        }
      }
      setData(await info());
    } catch {
      setMessage(labels[10]);
    } finally {
      working = false;
      setBusy(false);
    }
  }

  useEffect(() => {
    if (!ready) return;
    let stopped = false;
    const tick = async () => {
      try {
        const current = await info();
        if (stopped || working) return;
        setData(current);
        if (!current.enabled || mode === "off" || current.pending) return;
        const last = Number(localStorage.getItem(key + ".last"));
        if (last && Date.now() >= last && Date.now() - last < 86400000) return;
        localStorage.setItem(key + ".last", String(Date.now()));
        await run("auto");
      } catch { setMessage(labels[10]); }
    };
    void invoke("update_ready").then(tick).catch(() => setMessage(labels[10]));
    const timer = setInterval(tick, 3600000);
    return () => { stopped = true; clearInterval(timer); };
  }, [ready, mode]);

  return <>
    <button onClick={() => { setOpen(true); setConfirm(false); }}>{labels[0]} {data?.pending || offer || (data?.failed ? "!" : "")}</button>
    {open && <Modal title={labels[0] + (data ? " · " + data.version : "")}>
      {data && !data.enabled && <p>{labels[8]}</p>}
      {data?.enabled && <>
        <p><label><input type="checkbox" disabled={busy} checked={mode !== "off"} onChange={e => change(e.target.checked ? "check" : "off")} /> {labels[2]}</label></p>
        {mode !== "off" && <p><label><input type="checkbox" disabled={busy} checked={mode === "auto"} onChange={e => change(e.target.checked ? "auto" : "check")} /> {labels[14]}</label></p>}
        {data.failed && <p>{labels[7]} · {data.failed}</p>}
        {data.pending ? <p>{labels[4]} · {data.pending}</p> :
          <div className="row"><button disabled={busy} onClick={() => run("check")}>{labels[1]}</button>
          {offer && <button className="primary" disabled={busy} onClick={() => run("download")}>{labels[3]} · {offer}</button>}</div>}
        {(data.pending || data.rollback) && <p><button disabled={busy} onClick={() => confirm ? run("undo") : setConfirm(true)}>
          {confirm ? labels[13] : data.pending ? labels[5] : labels[6]}</button></p>}
      </>}
      <p role="status">{busy ? "…" : message}</p>
      <div className="row end"><button onClick={() => setOpen(false)}>{labels[11]}</button></div>
    </Modal>}
  </>;
}
