export type Kind = "doc" | "script" | "report" | "log" | "card";
export type Status = "draft" | "active" | "stale" | "archived" | "trashed" | "superseded";

export type Mode =
  | "today"
  | "approvals"
  | "search"
  | "files"
  | "doctor"
  | "disk"
  | "timeline"
  | "graph"
  | "settings";

export type Density = "compact" | "comfort";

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
  never_inject?: boolean;
  quarantine?: boolean;
  provenance?: string;
  source_path?: string;
  source_hash?: string;
  verified_at?: string;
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
  args_sha256?: string;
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

// ── 新增 IPC 契约类型（后端 JSON 字段为 snake_case） ─────────────

export interface SchemaToolItem {
  name: string;
  group: string;
  tokens: number;
  description_tokens: number;
  bytes?: number;
}

export interface SchemaLedger {
  profile: string;
  tool_count: number;
  total_tokens: number;
  total_bytes?: number;
  context_200k_pct: number;
  annotations_complete: boolean;
  tools: SchemaToolItem[];
  note?: string;
}

export interface StatusOverview {
  root: string;
  name: string;
  doc_count: number;
  status_counts: Record<string, number>;
  pending_proposals: number;
  strays: number;
  quarantine_count: number;
  never_inject_count: number;
  stale_source_count: number;
  expired_count: number;
  disk_free_pct: number;
  disk_level: string;
  managed_bytes: number;
  reclaimable_bytes: number;
  index_bytes: number;
  docs_bytes: number;
  manifest_ok: boolean;
  mcp_profiles: {
    core: SchemaLedger;
    readonly: SchemaLedger;
    full: SchemaLedger;
  };
  mcp_annotations_complete: boolean;
  quillbox_version: string;
  hotkey: string;
}

export interface RecallTimingUs {
  t_parse_us: number;
  t_bm25_us: number;
  t_routes_us: number;
  t_fuse_us: number;
  t_rank_us: number;
  t_total_us: number;
}

export interface RecallConfidence {
  score: number;
  tier: string;
  margin: number;
  concentration: number;
  coverage: number;
  low: boolean;
  abstain: boolean;
  reasons: string[];
}

export type ExplainObj = Record<string, unknown> & {
  routes?: Array<Record<string, unknown>>;
};

export interface HitCard {
  file_id: string;
  chunk_hash: string;
  rel_path: string;
  title: string;
  kind: string;
  status: string;
  heading_path: string;
  line_start: number;
  line_end: number;
  snippet: string;
  score: number;
  untrusted: boolean;
  stale_source: boolean;
  source_note: string;
  tags: string[];
  updated: string;
  refs: number;
  size: number;
  quarantine: boolean;
  provenance: string;
  summary: string;
  why_ranked: string;
  route_names: string[];
  explain?: ExplainObj | null;
}

export interface RecallResult {
  query: string;
  found: boolean;
  abstain: boolean;
  note: string;
  tried_queries: string[];
  filtered_never_inject: number;
  timing_ms: number;
  timing_us: RecallTimingUs;
  confidence: RecallConfidence;
  hits: HitCard[];
}

export interface ContextPackItem {
  rel_path: string;
  title: string;
  heading_path: string;
  line_start: number;
  line_end: number;
  level: string;
  tokens: number;
}

export interface ContextPackDropped {
  rel_path: string;
  title: string;
  reason: string;
  est_tokens: number;
}

export interface ContextPack {
  query: string;
  budget: number;
  tokens_used: number;
  truncated: boolean;
  excluded: number;
  items: ContextPackItem[];
  dropped: ContextPackDropped[];
  text: string;
  timing: {
    t_search_us: number;
    t_select_us: number;
    t_render_us: number;
    t_total_us: number;
  };
  log_path: string;
}

export interface CompileLogSelected {
  rel_path?: string;
  line_start?: number;
  line_end?: number;
  level?: string;
  tokens?: number;
}

export interface CompileLogDropped {
  rel_path?: string;
  reason?: string;
  est_tokens?: number;
}

export interface CompileLogEntry {
  ts?: string;
  query?: string;
  budget?: number;
  tokens_used?: number;
  selected?: CompileLogSelected[];
  dropped?: CompileLogDropped[];
  timing_us?: { t_search_us?: number; t_select_us?: number; t_render_us?: number; t_total_us?: number };
  [key: string]: unknown;
}

export interface DoctorCheck {
  id: string;
  category: string;
  title: string;
  severity: "ok" | "info" | "warn" | "error" | string;
  conclusion: string;
  impact: string;
  evidence: string[];
  action_label: string;
  action_kind: string;
  action_payload: Record<string, any>;
  fix_command: string | null;
}

export interface DoctorReport {
  ok: boolean;
  score: number;
  score_breakdown: Array<{ item: string; points: number }>;
  generated_at: string;
  duration_ms: number;
  checks: DoctorCheck[];
  summary: { errors: number; warns: number; infos: number; oks: number };
  mcp_self?: { profiles: { core: SchemaLedger; readonly: SchemaLedger; full: SchemaLedger } };
}

export type RuleStatus =
  | "loaded"
  | "shadowed"
  | "truncated"
  | "not_imported"
  | "unreferenced"
  | "broken_import"
  | "oversized"
  | "symlink_text"
  | string;

export interface RuleMatrixRow {
  rule_file: string;
  tool: string;
  status: RuleStatus;
  budget_bytes: number;
  effective_bytes: number;
  est_tokens: number;
  basis: string;
  issues: string[];
  evidence: string;
}

export interface RuleAuditReport {
  ok: boolean;
  files: Array<Record<string, any>>;
  matrix: RuleMatrixRow[];
  conflicts: string[];
  suggestions: string[];
  total_resident_tokens_estimate: number;
  basis_note: string;
}

export interface PitfallResult {
  id: string;
  name: string;
  severity: string;
  status: string;
  evidence: string;
  advice: string;
}

export interface HookAuditGroup {
  config_file: string;
  event: string;
  matcher: string;
  command: string;
  timeout: number | null;
  has_on_failure_policy: boolean;
  script_exists: boolean | null;
  issues: PitfallResult[];
  script_source_note: string;
}

export interface HookAuditReport {
  ok: boolean;
  configs_scanned: string[];
  total_hooks: number;
  groups: HookAuditGroup[];
  cross_hook_issues: PitfallResult[];
  summary: string[];
  executed_samples: boolean;
}

export interface HookTestRun {
  scenario: string;
  exit_code: number | null;
  timed_out: boolean;
  stdout: string;
  stderr: string;
  parsed_json: boolean;
  json_layer_ok: boolean;
  verdict: string;
}

export interface HookTestReport {
  ok: boolean;
  tested_at: string;
  command: string;
  event: string;
  matcher: string;
  executed: boolean;
  sandbox_dir: string;
  runs: HookTestRun[];
  pitfalls: PitfallResult[];
  receipt: string;
  receipt_hash: string;
}

export type ReviewFlag = "stale_source" | "quarantine" | "expired" | "long_draft" | "never_inject";

export interface ReviewItem {
  id: string;
  rel_path: string;
  title: string;
  kind: string;
  status: string;
  updated: string;
  days_left: number | null;
  reasons: string[];
  flags: string[];
  source_path: string;
  quarantine: boolean;
  never_inject: boolean;
  source_hash: string;
  verified_at: string;
}

export interface ReviewQueue {
  items: ReviewItem[];
  total: number;
  counts: {
    expired: number;
    stale_source: number;
    quarantine: number;
    never_inject: number;
    long_draft: number;
  };
}

export interface DiskItem {
  path: string;
  abs_path: string;
  name: string;
  category: string;
  tier: string;
  cleanable: boolean;
  bytes: number;
  files: number;
  last_modified: string;
  age_days: number;
  default_selected: boolean;
  active: boolean;
  scan_capped: boolean;
  reason: string;
}

export interface DiskLedgerReport {
  generated_at: string;
  disk_total: number;
  disk_free: number;
  free_pct: number;
  level: string;
  managed_bytes: number;
  index_bytes: number;
  docs_bytes: number;
  index_ratio: number;
  total_bytes: number;
  safe_bytes: number;
  confirm_bytes: number;
  protected_bytes: number;
  items: DiskItem[];
  notes: string[];
}

export interface ProposalDetail {
  proposal: Proposal;
  preview_summary: string;
  risk_level: string;
  preview: any;
  preview_full?: any;
  args_integrity_ok: boolean;
  readiness: Array<{ label: string; status: string; detail: string }>;
  preflight_ok: boolean | null;
}

export interface TimelineEvent {
  at: string;
  file_id: string;
  action: string;
  detail: string;
  rel_path: string;
  title: string;
  lane: string;
  lane_label: string;
}

export interface TimelineResult {
  events: TimelineEvent[];
  lanes: Array<{ id: string; label: string; count: number }>;
  action_counts: Array<{ action: string; count: number }>;
  dormant: Array<{
    id: string;
    rel_path: string;
    title: string;
    updated: string;
    days_idle: number;
    refs: number;
    status: string;
  }>;
}

export interface LocalGraphNode {
  id: string;
  label: string;
  title: string;
  rel_path: string;
  kind: string;
  status: string;
  group: string;
  is_orphan: boolean;
  hop: number;
}

export interface LocalGraphEdge {
  src: string;
  dst: string;
  kind: string;
  weight: number;
}

export interface LocalGraph {
  center: string;
  nodes: LocalGraphNode[];
  edges: LocalGraphEdge[];
  orphan_files: Array<{ id: string; rel_path: string; title: string; status: string; updated: string }>;
  stats: { total_nodes: number; shown_nodes: number; shown_edges: number; orphan_count: number };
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
    : KIND_LABEL[meta.kind] ?? meta.kind;
}

export const STATUS_LABEL: Record<string, string> = {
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
