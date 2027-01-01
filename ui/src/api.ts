import { invoke } from "@tauri-apps/api/core";
import type {
  AdoptReport,
  ContextPack,
  DiskLedgerReport,
  DoctorReport,
  Entry,
  EventItem,
  FileContent,
  GcReport,
  GuardReport,
  HookAuditReport,
  HookTestReport,
  LinkEdge,
  LocalGraph,
  ProjectInfo,
  Proposal,
  ProposalDetail,
  PurgeReport,
  RecallResult,
  ReviewQueue,
  RuleAuditReport,
  StandaloneDoc,
  StatusOverview,
  Stray,
  SyncReport,
  TickReport,
  TimelineResult,
  TrashItem,
} from "./types";

export interface FileQuery {
  status?: string | null;
  kind?: string | null;
  query?: string | null;
  expiredOnly?: boolean;
}

export interface RecallOpts {
  limit?: number;
  kind?: string | null;
  status?: string | null;
  asOf?: string | null;
  explain?: boolean;
  includeSuperseded?: boolean;
}

export interface ReviewReleaseOpts {
  clearQuarantine?: boolean;
  verifySource?: boolean;
  extendTtl?: boolean;
  ttlDays?: number | null;
  clearTtl?: boolean;
  neverInject?: boolean;
}

export interface HookTestInput {
  command: string;
  event?: string;
  matcher?: string;
  inputJson?: string;
  onFailure?: string;
  timeoutMs?: number;
  execute?: boolean;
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

  // ── 治理工作台新增契约 ────────────────────────────────────
  statusOverview: () => invoke<StatusOverview>("status_overview"),

  recall: (query: string, opts?: RecallOpts) =>
    invoke<RecallResult>("recall_search", {
      query,
      limit: opts?.limit ?? 20,
      kind: opts?.kind ?? null,
      status: opts?.status ?? null,
      asOf: opts?.asOf ?? null,
      explain: opts?.explain ?? true,
      includeSuperseded: opts?.includeSuperseded ?? false,
    }),

  contextCompile: (query: string, budget?: number, limit?: number) =>
    invoke<ContextPack>("context_compile", {
      query,
      budget: budget ?? 1200,
      limit: limit ?? 8,
    }),

  compileLogs: (limit?: number) =>
    invoke<{ logs: Array<Record<string, unknown>> }>("compile_logs", {
      limit: limit ?? 50,
    }),

  doctor: (scope?: string) =>
    invoke<DoctorReport>("doctor_run", { scope: scope ?? "all" }),

  ruleMatrix: () => invoke<RuleAuditReport>("rule_matrix"),

  hookAudit: (execute?: boolean, configPath?: string | null) =>
    invoke<HookAuditReport>("hook_audit_run", {
      execute: execute ?? false,
      configPath: configPath ?? null,
    }),

  hookTest: (input: HookTestInput) =>
    invoke<HookTestReport>("hook_test_run", {
      command: input.command,
      event: input.event ?? null,
      matcher: input.matcher ?? null,
      inputJson: input.inputJson ?? null,
      onFailure: input.onFailure ?? null,
      timeoutMs: input.timeoutMs ?? null,
      execute: input.execute ?? false,
    }),

  reviewQueue: (filter?: string | null) =>
    invoke<ReviewQueue>("review_queue", { filter: filter ?? null }),

  reviewRelease: (id: string, opts?: ReviewReleaseOpts) =>
    invoke<Entry>("review_release", {
      id,
      clearQuarantine: opts?.clearQuarantine ?? null,
      verifySource: opts?.verifySource ?? null,
      extendTtl: opts?.extendTtl ?? null,
      ttlDays: opts?.ttlDays ?? null,
      clearTtl: opts?.clearTtl ?? null,
      neverInject: opts?.neverInject ?? null,
    }),

  diskLedger: () => invoke<DiskLedgerReport>("disk_ledger"),

  diskProposeCleanup: (paths: string[], minIdleDays?: number, reason?: string) =>
    invoke<{ proposal: Proposal; preview_summary: string; preview: any }>(
      "disk_propose_cleanup",
      { paths, minIdleDays: minIdleDays ?? 0, reason: reason ?? null },
    ),

  diskEnvBatches: () =>
    invoke<{ batches: Array<{ batch_id: string; created_at: string; items_count: number; bytes: number }> }>(
      "disk_env_batches",
    ),

  diskRestoreEnv: (batchId: string, yes: boolean) =>
    invoke<Record<string, any>>("disk_restore_env", { batchId, yes }),

  proposeAction: (kind: string, args?: Record<string, any> | null, reason?: string | null) =>
    invoke<{ proposal: Proposal; preview_summary: string }>("propose_action", {
      kind,
      args: args ?? {},
      reason: reason ?? null,
    }),

  proposalDetail: (id: string) =>
    invoke<ProposalDetail>("proposal_detail", { id }),

  proposalSnoozed: () =>
    invoke<{ snoozed: Record<string, string> }>("proposal_snoozed"),

  proposalSnooze: (ids: string[], hours?: number) =>
    invoke<{ snoozed: Record<string, string> }>("proposal_snooze", {
      ids,
      hours: hours ?? 24,
    }),

  proposalMerge: (keepId: string, dropIds: string[]) =>
    invoke<{ keep_id: string; merged: string[]; skipped: string[] }>("proposal_merge", {
      keepId,
      dropIds,
    }),

  timeline: (opts?: { limit?: number; action?: string | null; lane?: string | null }) =>
    invoke<TimelineResult>("timeline_events", {
      limit: opts?.limit ?? 200,
      action: opts?.action ?? null,
      lane: opts?.lane ?? null,
    }),

  localGraph: (id: string, opts?: { hops?: number; maxNodes?: number; includeSynonyms?: boolean }) =>
    invoke<LocalGraph>("local_graph", {
      id,
      hops: opts?.hops ?? 1,
      maxNodes: opts?.maxNodes ?? 60,
      includeSynonyms: opts?.includeSynonyms ?? false,
    }),
};

export function humanBytes(bytes: number): string {
  const n = Number.isFinite(bytes) ? bytes : 0;
  if (n < 1024) return `${Math.round(n)} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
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
