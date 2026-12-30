import { invoke } from "@tauri-apps/api/core";
import type {
  AdoptReport,
  Entry,
  EventItem,
  FileContent,
  GcReport,
  GuardReport,
  LinkEdge,
  ProjectInfo,
  Proposal,
  PurgeReport,
  StandaloneDoc,
  Stray,
  SyncReport,
  TickReport,
  TrashItem,
} from "./types";

export interface FileQuery {
  status?: string | null;
  kind?: string | null;
  query?: string | null;
  expiredOnly?: boolean;
}

export const api = {
  hotkey: () => invoke<string>("hotkey"),
  takeInitialFile: () => invoke<string | null>("take_initial_file"),
  projectState: () => invoke<ProjectInfo | null>("project_state"),
  openProject: (path: string) => invoke<ProjectInfo>("open_project", { path }),
  initProject: (path: string) => invoke<ProjectInfo>("init_project", { path }),
  pickFolder: () => invoke<string | null>("pick_folder"),

  sync: () => invoke<SyncReport>("sync"),
  files: (q: FileQuery = {}) =>
    invoke<Entry[]>("files", {
      status: q.status ?? null,
      kind: q.kind ?? null,
      query: q.query ?? null,
      expiredOnly: q.expiredOnly ?? false,
    }),
  readFile: (id: string) => invoke<FileContent>("read_file", { id }),
  takeStandalone: () => invoke<StandaloneDoc | null>("take_standalone_doc"),
  saveStandaloneDoc: (raw: string) => invoke<StandaloneDoc>("save_standalone_doc", { raw }),
  closeStandalone: () => invoke<void>("close_standalone"),
  writeFile: (id: string, content: string) =>
    invoke<Entry>("write_file", { id, content }),
  setStatus: (id: string, status: string) =>
    invoke<Entry>("set_status", { id, status }),
  events: (fileId: string | null, limit = 40) =>
    invoke<EventItem[]>("events", { fileId, limit }),
  links: () => invoke<LinkEdge[]>("links"),

  proposals: () => invoke<Proposal[]>("proposals"),
  proposalApprove: (id: string) => invoke<Proposal>("proposal_decide", { id, approve: true }),
  proposalReject: (id: string, reason = "") =>
    invoke<Proposal>("proposal_decide", { id, approve: false, reason }),

  strays: () => invoke<Stray[]>("strays"),
  adopt: (paths: string[], dryRun = false) =>
    invoke<AdoptReport>("adopt_strays", { paths, dryRun }),

  tick: () => invoke<TickReport>("tick"),
  gc: (yes: boolean, force = false) => invoke<GcReport>("gc_run", { yes, force }),
  archive: (id: string) => invoke<string>("archive_file", { id }),

  trashList: () => invoke<TrashItem[]>("trash_list"),
  trashFile: (id: string) => invoke<TrashItem>("trash_file", { id }),
  trashRestore: (id: string, toOrigin = false) =>
    invoke<string>("trash_restore", { id, toOrigin }),
  trashPurge: (olderThanDays: number, yes: boolean) =>
    invoke<PurgeReport>("trash_purge", { olderThanDays, yes }),

  guard: () => invoke<GuardReport>("guard_report"),
  cacheClean: (yes: boolean) => invoke<number>("cache_clean", { yes }),
};

export function humanBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v >= 100 ? 0 : 1)} ${units[i]}`;
}

export function shortTime(iso: string): string {
  if (!iso) return "—";
  return iso.replace("T", " ").slice(0, 16);
}
