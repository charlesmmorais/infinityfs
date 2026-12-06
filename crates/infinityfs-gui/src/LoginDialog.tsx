// Login no Telegram: por QR Code (escaneado no app do celular) ou por telefone
// e código; depois, se houver, a senha da verificação em duas etapas.

import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, errorMessage, RepoInfo } from "./api";
import { Modal, Spinner } from "./ui";

type Stage = "start" | "waiting" | "qr" | "code" | "password" | "done" | "error";
type Method = "qr" | "phone";

function QrCountdown(props: { expires: number }) {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now() / 1000), 1000);
    return () => clearInterval(t);
  }, []);
  const left = Math.max(0, Math.round(props.expires - now));
  return <span className="muted small">{left > 0 ? `Código válido por ${left} s — um novo aparece sozinho.` : "Gerando um novo código…"}</span>;
}

export default function LoginDialog(props: { repo: RepoInfo; apiId?: number; onClose: () => void }) {
  const [stage, setStage] = useState<Stage>("start");
  const [detail, setDetail] = useState<string | null>(null);
  const [expires, setExpires] = useState<number | null>(null);
  const [method, setMethod] = useState<Method>("qr");
  const [phone, setPhone] = useState("");
  const [apiHash, setApiHash] = useState("");
  const [answer, setAnswer] = useState("");

  useEffect(() => {
    const un = listen<{ stage: Stage; detail: string | null; expires: number | null }>("telegram-login", (e) => {
      setStage(e.payload.stage);
      setDetail(e.payload.detail);
      setExpires(e.payload.expires);
      if (e.payload.stage !== "qr") setAnswer("");
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  const close = () => {
    if (stage === "waiting" || stage === "qr" || stage === "code" || stage === "password") api.loginCancel();
    props.onClose();
  };

  const start = async () => {
    setStage("waiting");
    setDetail(null);
    try {
      await api.loginStart(props.repo.path, method === "phone" ? phone.trim() : "", apiHash.trim(), props.apiId);
    } catch (e) {
      setStage("error");
      setDetail(errorMessage(e));
    }
  };

  const send = async () => {
    setStage("waiting");
    await api.loginAnswer(answer).catch((e) => {
      setStage("error");
      setDetail(errorMessage(e));
    });
  };

  let body;
  let footer;
  switch (stage) {
    case "start":
      body = (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            start();
          }}
        >
          <div className="segmented">
            <button type="button" className={method === "qr" ? "on" : ""} onClick={() => setMethod("qr")}>
              QR Code
            </button>
            <button type="button" className={method === "phone" ? "on" : ""} onClick={() => setMethod("phone")}>
              Telefone e código
            </button>
          </div>
          {method === "phone" && (
            <label>
              Telefone (formato internacional)
              <input autoFocus value={phone} onChange={(e) => setPhone(e.target.value)} placeholder="+5561999999999" />
            </label>
          )}
          <label>
            api_hash
            <input
              autoFocus={method === "qr"}
              type="password"
              value={apiHash}
              onChange={(e) => setApiHash(e.target.value)}
            />
          </label>
          <p className="muted small">O api_hash vem de my.telegram.org e não é salvo. A sessão fica na pasta do repositório.</p>
        </form>
      );
      footer = (
        <button
          className="primary"
          disabled={(method === "phone" && !phone.trim()) || !apiHash.trim()}
          onClick={start}
        >
          {method === "qr" ? "Mostrar QR Code" : "Enviar código"}
        </button>
      );
      break;
    case "waiting":
      body = (
        <p>
          <Spinner /> Falando com o Telegram…
        </p>
      );
      break;
    case "qr":
      body = (
        <div className="qr-login">
          {/* SVG gerado localmente pelo InfinityFS (crate qrcode), não vem da rede. */}
          <div className="qr" dangerouslySetInnerHTML={{ __html: detail ?? "" }} />
          <ol className="small">
            <li>Abra o Telegram no celular.</li>
            <li>
              Vá em <b>Configurações › Dispositivos › Conectar dispositivo</b>.
            </li>
            <li>Aponte a câmera para este código.</li>
          </ol>
          {expires && <QrCountdown expires={expires} />}
        </div>
      );
      footer = (
        <button
          onClick={() => {
            api.loginCancel();
            setMethod("phone");
            setStage("start");
          }}
        >
          Usar telefone e código
        </button>
      );
      break;
    case "code":
    case "password":
      body = (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (answer) send();
          }}
        >
          <label>
            {stage === "code"
              ? "Código recebido no app do Telegram"
              : `Senha da verificação em duas etapas${detail ? ` (dica: ${detail})` : ""}`}
            <input
              autoFocus
              type={stage === "password" ? "password" : "text"}
              inputMode={stage === "code" ? "numeric" : undefined}
              value={answer}
              onChange={(e) => setAnswer(e.target.value)}
            />
          </label>
        </form>
      );
      footer = (
        <button className="primary" disabled={!answer} onClick={send}>
          Continuar
        </button>
      );
      break;
    case "done":
      body = (
        <>
          <p className="success">Login feito como {detail}.</p>
          <p className="muted small">
            Para guardar os blocos num canal privado em vez das Mensagens Salvas, use “Mudar destino” no cartão do
            repositório.
          </p>
          <p className="warn small">
            O arquivo telegram.session na pasta do repositório dá acesso total à sua conta do Telegram — proteja-o.
          </p>
        </>
      );
      footer = (
        <button className="primary" onClick={props.onClose}>
          Pronto
        </button>
      );
      break;
    case "error":
      body = <p className="error">{detail}</p>;
      footer = <button onClick={() => setStage("start")}>Tentar de novo</button>;
      break;
  }

  return (
    <Modal title={`Login no Telegram — ${props.repo.name}`} onClose={close} footer={footer}>
      {body}
    </Modal>
  );
}
