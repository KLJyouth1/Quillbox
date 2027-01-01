import type { DoctorCheck, DoctorReport, Proposal } from "../types";

export interface DoctorActionDeps {
  scope: string;
  runSync: () => Promise<unknown>;
  runDoctor: (scope: string) => Promise<DoctorReport>;
  applyDoctorReport: (report: DoctorReport) => void;
  proposeAction: (
    kind: string,
    args?: Record<string, any> | null,
    reason?: string | null,
  ) => Promise<{ proposal: Proposal; preview_summary?: string }>;
  copyText: (text: string) => Promise<boolean> | boolean;
  openFile: (relPath: string) => Promise<void> | void;
  goFiles: (filter: { status?: string | null; expiredOnly?: boolean; query?: string }) => void;
  goReviewQueue: () => void;
  goProposal: (proposalId: string) => void;
  toast: (msg: string, isError?: boolean) => void;
}

export const DOCTOR_CATEGORY_LABEL: Record<string, string> = {
  index: "索引",
  rules: "规则",
  rule: "规则",
  hooks: "Hook",
  hook: "Hook",
  mcp: "MCP",
  privacy: "安全隐私",
  security: "安全隐私",
  disk: "磁盘",
  docs: "文档",
  lifecycle: "生命周期",
  storage: "存储",
};

export function doctorCategoryLabel(cat: string): string {
  return DOCTOR_CATEGORY_LABEL[cat] ?? cat;
}

/**
 * Doctor 检查项动作真实分发器。覆盖后端所有 action_kind 并对未知值优雅回退；
 * 绝不调用 shell —— CLI 类动作只复制建议命令到剪贴板。
 */
export async function runDoctorAction(
  check: DoctorCheck,
  deps: DoctorActionDeps,
): Promise<void> {
  const payload = check.action_payload ?? {};
  try {
    switch (check.action_kind) {
      case "sync": {
        await deps.runSync();
        const report = await deps.runDoctor(deps.scope);
        deps.applyDoctorReport(report);
        deps.toast("已重建索引并复检");
        return;
      }
      case "view_files":
      case "view_lint": {
        const status =
          typeof payload.status === "string" && payload.status.trim() ? payload.status : null;
        const expiredOnly =
          payload.expiredOnly === true ||
          payload.expired === true ||
          payload.rule === "expired" ||
          payload.filter === "expired";
        const query = typeof payload.query === "string" ? payload.query : undefined;
        deps.goFiles({ status, expiredOnly, query });
        if (!status && !expiredOnly && !query) {
          deps.toast("已切换到文档列表（该检查未指定精确筛选，请对照详情查看）");
        }
        return;
      }
      case "open_file": {
        const rel = payload.rel_path;
        if (typeof rel === "string" && rel.trim()) {
          await deps.openFile(rel);
        } else {
          deps.toast(`未找到该检查指向的文件路径（${check.title}）`, true);
        }
        return;
      }
      case "view_review_queue": {
        deps.goReviewQueue();
        return;
      }
      case "propose_gc": {
        const res = await deps.proposeAction("gc", {}, "Doctor 建议清理过期产物");
        deps.toast(`已生成清理提案 ${res.proposal.id}，需人工批准`);
        deps.goProposal(res.proposal.id);
        return;
      }
      case "cli":
      case "none":
      default: {
        if (check.fix_command) {
          await deps.copyText(check.fix_command);
          const shown =
            check.fix_command.length > 90
              ? `${check.fix_command.slice(0, 90)}…`
              : check.fix_command;
          deps.toast(`命令已复制到剪贴板（请人工确认后在终端执行）：${shown}`);
        } else {
          deps.toast(`${check.title}：${check.conclusion || check.impact || "请查看详情"}`);
        }
      }
    }
  } catch (e) {
    deps.toast(String(e), true);
  }
}
