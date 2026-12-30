export type Kind = "doc" | "script" | "report" | "log" | "card";
export type Status = "draft" | "active" | "stale" | "archived" | "trashed" | "superseded";

export interface Meta {
  id: string;
  kind: Kind;
  /** 自定义 kind id（如 adr）；空串表示用内置 kind */
  kind_name: string;
  status: Status;
  source: string;
  session: string;
  task: string;
  created: string;
  updated: string;
  ttl_days: number | null;
  hash: string;
  tags: string[];
  origin: string;
  /** 被本卡显式替代的旧卡（知识卡） */
  supersedes: string;
}

export interface Entry {
  meta: Meta;
  rel_path: string;
  size: number;
  title: string;
  summary: string;
  refs: number;
  days_left: number | null;
}

export interface Proposal {
  id: string;
  kind: string;
  args: string;
  reason: string;
  status: "pending" | "approved" | "rejected" | string;
  created_at: string;
  decided_at: string;
  decided_by: string;
  result: string;
}

export interface LinkEdge {
  src: string;
  dst: string;
}

export interface ProjectInfo {
  root: string;
  name: string;
  counts: [string, number][];
}

export interface StandaloneDoc {
  path: string;
  name: string;
  title: string;
  raw: string;
  body: string;
  style: string;
}

export interface FileContent {
  entry: Entry;
  raw: string;
  body: string;
  style: string;
}

export interface Stray {
  rel_path: string;
  size: number;
  kind: Kind;
  has_identity: boolean;
  reason: string;
}

export interface TrashItem {
  id: string;
  rel_path: string;
  trashed_at: string;
  size: number;
  meta: Meta;
}

export interface SyncReport {
  indexed: number;
  injected: number;
  refreshed: number;
  removed: number;
  duplicate_groups: number;
}

export interface AdoptItem {
  from: string;
  to: string;
  id: string;
}

export interface AdoptReport {
  moved: AdoptItem[];
  skipped: [string, string][];
  sync: SyncReport | null;
  dry_run: boolean;
}

export interface TickReport {
  checked: number;
  marked: string[];
}

export interface SkippedItem {
  rel_path: string;
  reason: string;
}

export interface GcReport {
  trashed: string[];
  skipped: SkippedItem[];
  dry_run: boolean;
}

export interface PurgeReport {
  purged: [string, number][];
  kept: number;
  freed: number;
  dry_run: boolean;
}

export interface DirStat {
  name: string;
  bytes: number;
  files: number;
}

export interface GuardReport {
  disk_total: number;
  disk_free: number;
  free_pct: number;
  level: string;
  managed_bytes: number;
  dirs: DirStat[];
  reclaimable: number;
  duplicate_groups: number;
  duplicate_bytes: number;
  trash_files: number;
  advice: string[];
}

export interface EventItem {
  at: string;
  file_id: string;
  action: string;
  detail: string;
}

export const KIND_LABEL: Record<Kind, string> = {
  doc: "文档",
  script: "脚本",
  report: "报告",
  log: "日志",
  card: "知识卡",
};

export function kindText(meta: Pick<Meta, "kind" | "kind_name">): string {
  return meta.kind_name && meta.kind_name.trim().length > 0
    ? meta.kind_name
    : KIND_LABEL[meta.kind];
}

export const STATUS_LABEL: Record<Status, string> = {
  draft: "草稿",
  active: "生效",
  stale: "过期",
  archived: "归档",
  trashed: "回收站",
  superseded: "已替代",
};

export const SOURCE_LABEL: Record<string, string> = {
  agent: "Agent 生成",
  human: "人工撰写",
  adopted: "收编",
};
