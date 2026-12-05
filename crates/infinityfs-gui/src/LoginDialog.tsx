// Login no Telegram: telefone + api_hash, depois código e (se houver) a senha
// da verificação em duas etapas.

import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, errorMessage, RepoInfo } from "./api";
import { Modal, Spinner } from "./ui";

type Stage = "start" | "waiting" | "code" | "password" | "done" | "error";

export default function LoginDialog(props: { repo: RepoInfo; apiId?: number; onClose: () => void }) {
  const [stage, setStage] = useState<Stage>("start");
  const [detail, setDetail] = useState<string | null>(null);
  const [phone, setPhone] = useState("");
  const [apiHash, setApiHash] = useState("");
  const [answer, setAnswer] = useState("");

  useEffect(() => {
    const un = listen<{ stage: Stage; detail: string | null }>("telegram-login", (e) => {
      setStage(e.payload.stage);
      setDetail(e.payload.detail);
      setAnswer("");
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  const close = () => {
    if (stage === "waiting" || stage === "code" || stage === "password") api.loginCancel();
    props.onClose();
  };

  const start = async () => {
    setStage("waiting");
    setDetail(null);
    try {
      await api.loginStart(props.repo.path, phone.trim(), apiHash.trim(), props.apiId);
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
          <label>
            Telefone (formato internacional)
            <input autoFocus value={phone} onChange={(e) => setPhone(e.target.value)} placeholder="+5561999999999" />
          </label>
          <label>
            api_hash
            <input type="password" value={apiHash} onChange={(e) => setApiHash(e.target.value)} />
          </label>
          <p className="muted small">O api_hash vem de my.telegram.org e não é salvo. A sessão fica na pasta do repositório.</p>
        </form>
      );
      footer = (
        <button className="primary" disabled={!phone.trim() || !apiHash.trim()} onClick={start}>
          Enviar código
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
