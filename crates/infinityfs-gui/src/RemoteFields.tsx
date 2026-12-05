// Campos dos backends S3 e WebDAV, usados na criação do repositório e na
// mudança de destino.

import { S3Spec, WebDavSpec } from "./api";

export const emptyS3: S3Spec = {
  endpoint: "",
  region: "",
  bucket: "",
  prefix: "",
  pathStyle: true,
  accessKey: "",
  secretKey: "",
};

export const emptyWebDav: WebDavSpec = { url: "", username: "", password: "" };

/** Problema que impede continuar, ou `null`. */
export function s3Problem(s: S3Spec): string | null {
  if (!s.bucket.trim()) return "Informe o nome do bucket.";
  if (!s.accessKey.trim() || !s.secretKey) return "Informe a chave de acesso e a chave secreta.";
  if (s.endpoint.trim() && !/^https?:\/\/\S+$/.test(s.endpoint.trim())) return "O endereço do serviço deve começar com https://.";
  return null;
}

export function webDavProblem(w: WebDavSpec): string | null {
  if (!/^https?:\/\/\S/.test(w.url.trim())) return "Informe a URL da pasta WebDAV (https://…).";
  return null;
}

/** Atalhos para provedores S3 compatíveis conhecidos. */
const PRESETS: { label: string; endpoint: string; region: string; hint: string }[] = [
  { label: "AWS", endpoint: "", region: "us-east-1", hint: "Região do bucket, ex.: sa-east-1 (São Paulo)." },
  {
    label: "Backblaze B2",
    endpoint: "https://s3.us-west-004.backblazeb2.com",
    region: "us-west-004",
    hint: "Troque a região pela do seu bucket (aparece no painel do B2, em Endpoint).",
  },
  {
    label: "Cloudflare R2",
    endpoint: "https://<id-da-conta>.r2.cloudflarestorage.com",
    region: "auto",
    hint: "Troque <id-da-conta> pelo ID da sua conta Cloudflare.",
  },
  { label: "MinIO / outro", endpoint: "http://localhost:9000", region: "us-east-1", hint: "Endereço do seu servidor." },
];

export function S3Fields({ value, onChange, disabled }: { value: S3Spec; onChange: (v: S3Spec) => void; disabled?: boolean }) {
  const set = (patch: Partial<S3Spec>) => onChange({ ...value, ...patch });
  const preset = PRESETS.find((p) => p.endpoint === value.endpoint);
  return (
    <>
      <div className="row wrap">
        <span className="muted small">Provedor:</span>
        {PRESETS.map((p) => (
          <button
            key={p.label}
            className={`small ${preset === p ? "on" : ""}`}
            disabled={disabled}
            onClick={() => set({ endpoint: p.endpoint, region: p.region, pathStyle: p.endpoint !== "" })}
          >
            {p.label}
          </button>
        ))}
      </div>
      {preset && <p className="muted small">{preset.hint}</p>}
      <div className="row">
        <label className="grow">
          Endereço do serviço {value.endpoint ? "" : "(vazio = AWS)"}
          <input disabled={disabled} value={value.endpoint} onChange={(e) => set({ endpoint: e.target.value })} />
        </label>
        <label style={{ width: 140 }}>
          Região
          <input disabled={disabled} value={value.region} placeholder="us-east-1" onChange={(e) => set({ region: e.target.value })} />
        </label>
      </div>
      <div className="row">
        <label className="grow">
          Bucket
          <input disabled={disabled} value={value.bucket} onChange={(e) => set({ bucket: e.target.value.trim() })} />
        </label>
        <label className="grow">
          Pasta no bucket (opcional)
          <input disabled={disabled} value={value.prefix} placeholder="infinityfs" onChange={(e) => set({ prefix: e.target.value })} />
        </label>
      </div>
      <div className="row">
        <label className="grow">
          Chave de acesso (access key id)
          <input disabled={disabled} value={value.accessKey} autoComplete="off" onChange={(e) => set({ accessKey: e.target.value })} />
        </label>
        <label className="grow">
          Chave secreta
          <input
            disabled={disabled}
            type="password"
            autoComplete="off"
            value={value.secretKey}
            onChange={(e) => set({ secretKey: e.target.value })}
          />
        </label>
      </div>
      {value.endpoint.trim() !== "" && (
        <label className="check">
          <input type="checkbox" disabled={disabled} checked={value.pathStyle} onChange={(e) => set({ pathStyle: e.target.checked })} />
          Bucket no caminho da URL (servidor/bucket) — necessário no MinIO e aceito pela maioria
        </label>
      )}
      <p className="muted small">
        Use uma chave restrita a esse bucket. Ela fica no índice local (como a sessão do Telegram) e não vai para o
        backup do índice.
      </p>
    </>
  );
}

export function WebDavFields({
  value,
  onChange,
  disabled,
}: {
  value: WebDavSpec;
  onChange: (v: WebDavSpec) => void;
  disabled?: boolean;
}) {
  const set = (patch: Partial<WebDavSpec>) => onChange({ ...value, ...patch });
  return (
    <>
      <label>
        URL da pasta
        <input
          disabled={disabled}
          value={value.url}
          placeholder="https://nuvem.exemplo.com/remote.php/dav/files/usuario/InfinityFS"
          onChange={(e) => set({ url: e.target.value })}
        />
      </label>
      <div className="row">
        <label className="grow">
          Usuário
          <input disabled={disabled} value={value.username} autoComplete="off" onChange={(e) => set({ username: e.target.value })} />
        </label>
        <label className="grow">
          Senha (de preferência uma senha de app)
          <input
            disabled={disabled}
            type="password"
            autoComplete="off"
            value={value.password}
            onChange={(e) => set({ password: e.target.value })}
          />
        </label>
      </div>
      <p className="muted small">
        Nextcloud/ownCloud: Configurações → Segurança → crie uma senha de app; a URL aparece em Arquivos → Configurações
        (WebDAV). A pasta é criada se não existir.
      </p>
    </>
  );
}
