import type { Proposal } from "../types";

export type RiskLevel = "high" | "medium" | "low";

export function riskForProposal(
  p: Pick<Proposal, "kind"> & { risk_level?: string },
): RiskLevel {
  if (p.risk_level === "high" || p.risk_level === "medium" || p.risk_level === "low") {
    return p.risk_level;
  }
  switch (p.kind) {
    case "trash_purge":
      return "high";
    case "clean_dirs":
    case "adopt_all":
      return "medium";
    case "gc":
    case "cache_clean":
      return "low";
    default:
      return "medium";
  }
}

export const RISK_LABEL: Record<RiskLevel, string> = {
  high: "高风险",
  medium: "中风险",
  low: "低风险",
};

export const PROPOSAL_KIND_SHORT: Record<string, string> = {
  gc: "清理",
  trash_purge: "清空回收站",
  adopt_all: "收编",
  cache_clean: "清缓存",
  clean_dirs: "环境隔离",
};

export const PROPOSAL_KIND_LABEL: Record<string, string> = {
  gc: "清理过期文件（移入回收站）",
  trash_purge: "永久清空回收站",
  adopt_all: "收编游离产物",
  cache_clean: "清理 .quillbox/cache 缓存",
  clean_dirs: "隔离清理环境目录（可恢复）",
};

export function proposalKindShort(kind: string): string {
  return PROPOSAL_KIND_SHORT[kind] ?? kind;
}

export function proposalKindLabel(kind: string): string {
  return PROPOSAL_KIND_LABEL[kind] ?? kind;
}

function riskRank(kind: string): number {
  if (kind === "trash_purge") return 0;
  if (kind === "clean_dirs" || kind === "adopt_all") return 1;
  if (kind === "gc" || kind === "cache_clean") return 2;
  return 1;
}

/** 审批队列排序：高风险 trash_purge 最前，其次中风险，再低风险；同风险 created_at 升序（久的先审）。 */
export function sortProposalsByRisk(list: Proposal[]): Proposal[] {
  return [...list].sort((a, b) => {
    const r = riskRank(a.kind) - riskRank(b.kind);
    if (r !== 0) return r;
    const c = (a.created_at || "").localeCompare(b.created_at || "");
    if (c !== 0) return c;
    return a.id.localeCompare(b.id);
  });
}

export function viewFingerprint(pr: Proposal): string {
  return `${pr.id}:${pr.args_sha256 || pr.args}:${pr.args}`;
}

export function isViewedCurrent(
  map: Record<string, string>,
  pr: Proposal | null | undefined,
): boolean {
  if (!pr) return false;
  return map[pr.id] === viewFingerprint(pr);
}

export function isSnoozedActive(
  snoozed: Record<string, string>,
  id: string,
  now = Date.now(),
): boolean {
  const raw = snoozed[id];
  if (!raw) return false;
  const t = Date.parse(raw);
  if (Number.isNaN(t)) return raw !== "0";
  return t > now;
}

export function formatArgsJson(args: string): { text: string; isDefault: boolean } {
  const trimmed = (args || "").trim();
  if (!trimmed || trimmed === "{}") return { text: "默认参数", isDefault: true };
  try {
    const parsed = JSON.parse(trimmed);
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed) && Object.keys(parsed).length === 0) {
      return { text: "默认参数", isDefault: true };
    }
    return { text: JSON.stringify(parsed, null, 2), isDefault: false };
  } catch {
    return { text: args, isDefault: false };
  }
}
