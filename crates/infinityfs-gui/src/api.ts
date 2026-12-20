import { createContext, useContext, useMemo } from "react";
// Ponte com o backend em Rust (comandos do Tauri) e utilidades de formatação.

import { Channel, invoke } from "@tauri-apps/api/core";
import { locale, t } from "./i18n";

export interface RepoInfo {
  path: string;
  name: string;
  initialized: boolean;
  backend: string | null;
  location: string | null;
  encrypted: boolean;
  files: number;
  logicalBytes: number;
  storedBytes: number;
  lastBackup: number | null;
  telegramLoggedIn: boolean | null;
  error: string | null;
}

export interface OpenRepo {
  path: string;
  name: string;
  backend: string;
  location: string;
  encrypted: boolean;
  mountPoint: string | null;
  closing: boolean;
  files: number;
  versions: number;
  versionBytes: number;
  logicalBytes: number;
  storedBytes: number;
  uniqueChunks: number;
  lastBackup: number | null;
  diskCacheBytes: number;
  diskCacheBlocks: number;
  diskCacheLimit: number;
}

export interface Transfer {
  id: number;
  kind: "upload" | "download";
  label: string;
  total: number;
  done: number;
  started: number;
}

export interface LogEntry {
  seq: number;
  time: number;
  level: "info" | "warning" | "error";
  message: string;
}

export interface Counters {
  bytesUp: number;
  bytesDown: number;
  chunksUp: number;
  chunksDedup: number;
  chunksDown: number;
  hitsMemory: number;
  hitsDisk: number;
}

export interface Status {
  repo: OpenRepo | null;
  transfers: Transfer[];
  queue: { path: string; size: number }[];
  counters: Counters;
  log: LogEntry[];
}

export interface Entry {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
  modified: number;
  uploading: boolean;
}

export type BackendKind = "local" | "telegram" | "s3" | "webdav" | "onedrive";

export interface S3Spec {
  endpoint: string;
  region: string;
  bucket: string;
  prefix: string;
  pathStyle: boolean;
  accessKey: string;
  secretKey: string;
}

export interface WebDavSpec {
  url: string;
  username: string;
  password: string;
}

export interface NewRepo {
  name: string;
  backend: BackendKind;
  clientId?: string;
  folder?: string;
  blocksPath?: string;
  apiId?: number;
  target?: string;
  s3?: S3Spec;
  webdav?: WebDavSpec;
  passphrase: string | null;
}

export interface Version {
  id: number;
  path: string;
  size: number;
  modified: number;
  archived: number;
  deleted: boolean;
}

export interface VersionPolicy {
  keep: number;
  maxDays: number;
}

export type SyncMode = "twoWay" | "push" | "pull";

export interface SyncActionInfo {
  kind: "upload" | "download" | "deleteRemote" | "deleteLocal" | "conflict";
  rel: string;
  size: number;
  keptAs: string | null;
}

export interface SyncResult {
  actions: SyncActionInfo[];
  failures: [string, string][];
  unchanged: number;
  uploadedBytes: number;
  downloadedBytes: number;
}

export interface VerifyResult {
  files: number;
  chunks: number;
  bytes: number;
  failures: [string, string][];
}

export interface Chat {
  id: number;
  title: string;
  kind: "canal" | "grupo";
  username: string | null;
  canPost: boolean;
}

export interface MigrateReq {
  backend: BackendKind;
  path?: string;
  apiId?: number;
  target?: string;
  s3?: S3Spec;
  webdav?: WebDavSpec;
}

export interface MigrateResult {
  copied: number;
  total: number;
  forwarded: boolean;
  deletedOld: number;
  deleteFailures: number;
}

export interface StartupSettings {
  trayOnClose: boolean;
  autostart: boolean;
  autoOpen: { repo: string; mountPoint: string | null; ready: boolean } | null;
}

export interface StartupReq {
  path: string;
  trayOnClose: boolean;
  autostart: boolean;
  autoOpen: { repo: string; mountPoint: string | null; passphrase: string | null } | null;
}

export interface MountPoints {
  supported: boolean;
  free: string[];
  default: string;
}

/** Erro devolvido pelos comandos. */
export interface CmdError {
  code: "telegramLogin" | "wrongPassphrase" | "passphraseRequired" | "notOpen" | "busy" | "error";
  message: string;
}

export function errorMessage(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as CmdError).message);
  return String(e);
}

export function errorCode(e: unknown): CmdError["code"] | undefined {
  if (e && typeof e === "object" && "code" in e) return (e as CmdError).code;
  return undefined;
}

export const api = {
  listRepos: (extra: string[]) => invoke<RepoInfo[]>("list_repos", { extra }),
  createRepo: (req: NewRepo, show: (code: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = show;
    return invoke<RepoInfo>("create_repo", { req, channel });
  },
  oneDriveLogin: (path: string, show: (code: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = show;
    return invoke<void>("onedrive_login", { path, channel });
  },
  openRepo: (path: string, passphrase: string | null) => invoke<number>("open_repo", { path, passphrase }),
  sessions: () => invoke<SessionInfo[]>("sessions"),
  closeAll: (force: boolean) => invoke<void>("close_all", { force }),
  loginStart: (repo: string, phone: string, apiHash: string, apiId?: number) =>
    invoke<void>("telegram_login_start", { repo, phone, apiHash, apiId: apiId ?? null }),
  telegramChats: (repo: string, apiId?: number) => invoke<Chat[]>("telegram_chats", { repo, apiId: apiId ?? null }),
  migrateRepo: (path: string, req: MigrateReq, passphrase: string | null, deleteOld: boolean) =>
    invoke<MigrateResult>("migrate_repo", { path, req, passphrase, deleteOld }),
  loginAnswer: (value: string) => invoke<void>("telegram_login_answer", { value }),
  loginCancel: () => invoke<void>("telegram_login_cancel"),
  mountPoints: () => invoke<MountPoints>("mount_points"),
  startupSettings: (path: string) => invoke<StartupSettings>("startup_settings", { path }),
  setStartup: (req: StartupReq) => invoke<void>("set_startup", { req }),
  takeNotice: () => invoke<string | null>("take_notice"),
  setTrayLabels: (open: string, quit: string) => invoke<void>("set_tray_labels", { open, quit }),
};

export interface SessionInfo {
  id: number;
  path: string;
  name: string;
  backend: string;
  mountPoint: string | null;
  pending: number;
  closing: boolean;
}

export const SessionContext = createContext<SessionInfo | null>(null);

// Cada ação captura o ID na aba de origem, inclusive diálogos assíncronos.
function scopedApi(sessionId: number, repoPath: string) {
  const call = <T>(cmd: string, args: Record<string, unknown> = {}) =>
    invoke<T>(cmd, { ...args, sessionId });
  return {
    ...api, sessionId, repoPath,
    closeRepo: (force: boolean) => call<void>("close_repo", { force }),
    status: (logAfter: number) => call<Status>("status", { logAfter }),
    listDir: (path: string) => call<Entry[]>("list_dir", { path }),
    mkdir: (path: string) => call<void>("mkdir", { path }),
    rename: (src: string, dst: string) => call<void>("rename", { src, dst }),
    remove: (paths: string[]) => call<void>("delete", { paths }),
    upload: (sources: string[], dest: string) => call<void>("upload", { sources, dest }),
    download: (paths: string[], dest: string) => call<void>("download", { paths, dest }),
    mount: (mountPoint: string) => call<string>("mount", { mountPoint }),
    unmount: () => call<void>("unmount"),
    backupNow: () => call<void>("backup_now"),
    verify: () => call<VerifyResult>("verify"),
    gc: () => call<[number, number]>("gc"),
    clearCache: () => call<void>("clear_cache"),
    fileVersions: (path: string) => call<Version[]>("file_versions", { path }),
    deletedFiles: (prefix: string) => call<Version[]>("deleted_files", { prefix }),
    restoreVersion: (id: number, dest: string | null) => call<void>("restore_version", { id, dest }),
    deleteVersion: (id: number) => call<void>("delete_version", { id }),
    purgeDeleted: (paths: string[]) => call<number>("purge_deleted", { paths }),
    downloadVersion: (id: number, dest: string) => call<string>("download_version", { id, dest }),
    versionPolicy: () => call<VersionPolicy>("version_policy"),
    setVersionPolicy: (policy: VersionPolicy) => call<number>("set_version_policy", { policy }),
    syncFolder: (local: string, vdir: string, mode: SyncMode, del: boolean, dryRun: boolean) =>
      call<SyncResult>("sync_folder", { local, vdir, mode, delete: del, dryRun }),
  };
}

export function useRepoApi() {
  const session = useContext(SessionContext);
  if (!session) throw new Error("Sessão ausente");
  return useMemo(() => scopedApi(session.id, session.path), [session.id, session.path]);
}

// ---- formatação ----------------------------------------------------------------

const UNITS = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];

export function human(bytes: number): string {
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  return i === 0 ? `${bytes} B` : `${v.toFixed(1)} ${UNITS[i]}`;
}

export function rate(bytesPerSec: number): string {
  return `${human(Math.round(bytesPerSec))}/s`;
}

export function fmtTime(secs: number | null | undefined): string {
  if (!secs) return t("nunca");
  return new Date(secs * 1000).toLocaleString(locale, { dateStyle: "short", timeStyle: "short" });
}

export function fmtClock(secs: number): string {
  return new Date(secs * 1000).toLocaleTimeString(locale);
}

export function joinPath(dir: string, name: string): string {
  return `${dir.replace(/\/+$/, "")}/${name}`;
}

export function parentPath(path: string): string {
  const i = path.lastIndexOf("/");
  return i <= 0 ? "/" : path.slice(0, i);
}

export function backendLabel(b: string | null | undefined): string {
  if (b === "local") return t("Pasta local");
  if (b === "telegram") return "Telegram";
  if (b === "s3") return "S3";
  if (b === "onedrive") return "Microsoft OneDrive";
  if (b === "webdav") return "WebDAV";
  return b ?? t("desconhecido");
}

export function fileName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}
