import { useCallback, useEffect, useRef, type ReactNode } from "react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ApprovalsView } from "../ApprovalsView";
import { ProposalDecisionPanel } from "../ProposalDecisionPanel";
import { useProposalDesk } from "../../hooks/useProposalDesk";
import {
  ListNavContext,
  type ListNav,
  type RegisterListNav,
} from "../../hooks/useListNav";
import { isTypingTarget } from "../../utils/keyboard";
import type { Proposal, ProposalDetail } from "../../types";

const mocks = vi.hoisted(() => ({
  proposals: {} as Record<string, any>,
  details: {} as Record<string, any>,
  snoozed: {} as Record<string, string>,
  proposalSnoozed: vi.fn(),
  proposalDetail: vi.fn(),
  proposalApprove: vi.fn(),
  proposalReject: vi.fn(),
  proposalSnooze: vi.fn(),
  proposalMerge: vi.fn(),
}));

vi.mock("../../api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../api")>();
  return {
    ...actual,
    api: {
      ...actual.api,
      proposalSnoozed: mocks.proposalSnoozed,
      proposalDetail: mocks.proposalDetail,
      proposalApprove: mocks.proposalApprove,
      proposalReject: mocks.proposalReject,
      proposalSnooze: mocks.proposalSnooze,
      proposalMerge: mocks.proposalMerge,
    },
  };
});

beforeAll(() => {
  if (typeof globalThis.requestAnimationFrame !== "function") {
    globalThis.requestAnimationFrame = ((cb: FrameRequestCallback) =>
      setTimeout(() => cb(Date.now()), 0) as unknown as number) as typeof requestAnimationFrame;
    globalThis.cancelAnimationFrame = ((id: number) =>
      clearTimeout(id)) as typeof cancelAnimationFrame;
  }
  if (!Element.prototype.scrollIntoView) {
    Element.prototype.scrollIntoView = () => undefined;
  }
});

beforeEach(() => {
  vi.clearAllMocks();
  mocks.proposals = {};
  mocks.details = {};
  mocks.snoozed = {};
  mocks.proposalSnoozed.mockImplementation(async () => ({ snoozed: { ...mocks.snoozed } }));
  mocks.proposalDetail.mockImplementation(async (id: string) => {
    const d = mocks.details[id];
    if (!d) throw new Error(`未登记提案详情：${id}`);
    return d;
  });
  mocks.proposalApprove.mockImplementation(async (id: string) => ({
    ...mocks.proposals[id],
    status: "approved",
    decided_at: "2027-01-01T00:10:00Z",
    decided_by: "human",
    result: "已执行：隔离 1 个目录",
  }));
  mocks.proposalReject.mockImplementation(async (id: string, reason = "") => ({
    ...mocks.proposals[id],
    status: "rejected",
    decided_at: "2027-01-01T00:11:00Z",
    decided_by: "human",
    result: reason,
  }));
  mocks.proposalSnooze.mockImplementation(async (ids: string[], hours = 24) => {
    const snoozed: Record<string, string> = { ...mocks.snoozed };
    for (const id of ids) {
      if (hours > 0) snoozed[id] = "2099-01-01T00:00:00Z";
      else delete snoozed[id];
    }
    mocks.snoozed = snoozed;
    return { snoozed };
  });
  mocks.proposalMerge.mockImplementation(async (keepId: string, dropIds: string[]) => ({
    keep_id: keepId,
    merged: dropIds,
    skipped: [],
  }));
});

afterEach(cleanup);

function mkProposal(id: string, kind: string, reason: string, over: Partial<Proposal> = {}): Proposal {
  return {
    id,
    kind,
    args: JSON.stringify({ paths: ["old-build"], min_idle_days: 0 }),
    reason,
    status: "pending",
    created_at: "2027-01-01T00:00:00Z",
    decided_at: "",
    decided_by: "",
    result: "",
    args_sha256: `sha-${id}`,
    ...over,
  };
}

function mkCleanDetail(pr: Proposal): ProposalDetail {
  return {
    proposal: pr,
    preview_summary: "将隔离 1 个目录（共 1.2 KB），跳过 1 个受保护目录",
    risk_level: "medium",
    preview: {
      items: [{ path: "old-build", tier: "confirm", bytes: 1234, age_days: 30, reason: "闲置 30 天" }],
      skipped: [{ path: "src", reason: "受保护：被 git 跟踪" }],
    },
    args_integrity_ok: true,
    readiness: [
      { label: "参数哈希绑定", status: "pass", detail: "与创建时一致" },
      { label: "活跃窗口检查", status: "warn", detail: "目录近 20 分钟无写入" },
    ],
    preflight_ok: true,
  };
}

/** 模拟 App 的全局键盘分发：J/K 列表导航由 ListNavContext 注册的回调驱动。 */
function NavHost({ children }: { children: ReactNode }) {
  const navRef = useRef<ListNav | null>(null);
  const register = useCallback<RegisterListNav>((nav) => {
    navRef.current = nav;
  }, []);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      if (isTypingTarget(e.target)) return;
      if (e.key === "j") navRef.current?.next();
      else if (e.key === "k") navRef.current?.prev();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  return <ListNavContext.Provider value={register}>{children}</ListNavContext.Provider>;
}

function DeskHarness({
  proposals,
  toast,
}: {
  proposals: Proposal[];
  toast: (msg: string, isError?: boolean) => void;
}) {
  const desk = useProposalDesk({ proposals, toast, onRefresh: () => undefined });
  return (
    <NavHost>
      <ApprovalsView desk={desk} />
      <ProposalDecisionPanel desk={desk} toast={toast} />
    </NavHost>
  );
}

describe("审批台三栏工作流", () => {
  it("无弹窗渲染三栏；结构化 clean_dirs 预演、就绪度与 Viewed 勾选齐全，按 1 批准走真实 API", async () => {
    const toast = vi.fn();
    const pr = mkProposal("pr-clean-1", "clean_dirs", "清理构建产物目录 old-build");
    mocks.proposals[pr.id] = pr;
    mocks.details[pr.id] = mkCleanDetail(pr);

    const { container } = render(<DeskHarness proposals={[pr]} toast={toast} />);
    await waitFor(() => expect(screen.getByLabelText("目录隔离预演")).toBeTruthy());

    // 三栏：左队列由 App 侧栏承载，中栏正文 + 右侧裁决面板（Inspector）固定停靠，绝不弹 Modal
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(container.querySelector(".modal-backdrop")).toBeNull();
    expect(container.querySelector(".approvals-main")).toBeTruthy();
    const text = container.textContent ?? "";
    expect(text).toContain("old-build");
    expect(text).toContain("受保护：被 git 跟踪");
    expect(text).toContain("哈希一致");
    expect(text).toContain("预检：通过");
    expect(text).toContain("参数哈希绑定");
    expect(text).toContain("活跃窗口检查");
    expect(text).toContain("批准并执行");

    const box = screen.getByRole("checkbox") as HTMLInputElement;
    expect(box.checked).toBe(false);
    fireEvent.click(box);
    expect(box.checked).toBe(true);

    fireEvent.keyDown(window, { key: "1" });
    await waitFor(() => expect(mocks.proposalApprove).toHaveBeenCalledWith("pr-clean-1"));
    await waitFor(() =>
      expect(toast).toHaveBeenCalledWith(expect.stringContaining("已批准并执行：已执行：隔离 1 个目录")),
    );
  });

  it("高风险 trash_purge 必须先 Viewed 再两次按 1 才能批准", async () => {
    const toast = vi.fn();
    const pr = mkProposal("pr-purge-1", "trash_purge", "清空回收站中 1 个历史文件", { args: "{}" });
    mocks.proposals[pr.id] = pr;
    mocks.details[pr.id] = {
      proposal: pr,
      preview_summary: "将永久清空 1 个回收站文件",
      risk_level: "high",
      preview: {
        purged: [{ rel_path: ".quillbox/trash/qb-old.md", bytes: 2048 }],
        skipped: [],
        kept: 0,
        freed: 2048,
      },
      args_integrity_ok: true,
      readiness: [{ label: "回收站条目检查", status: "pass", detail: "1 个可清除条目" }],
      preflight_ok: true,
    } as unknown as ProposalDetail;

    render(<DeskHarness proposals={[pr]} toast={toast} />);
    await waitFor(() => expect(screen.getByLabelText("清空回收站预演")).toBeTruthy());

    const boxes = screen.getAllByRole("checkbox") as HTMLInputElement[];
    expect(boxes.length).toBeGreaterThanOrEqual(2);
    expect((screen.getByRole("button", { name: /批准并执行/ }) as HTMLButtonElement).disabled).toBe(
      true,
    );

    // 未核对就按 1：拦截且不调用 API
    fireEvent.keyDown(window, { key: "1" });
    expect(mocks.proposalApprove).not.toHaveBeenCalled();
    expect(toast).toHaveBeenCalledWith(
      expect.stringContaining("高风险操作需先勾选"),
      expect.any(Boolean),
    );

    fireEvent.click(boxes[0]);
    expect(
      (screen.getByRole("button", { name: /批准并执行/ }) as HTMLButtonElement).disabled,
    ).toBe(false);

    // 第一次按 1：进入 3 秒二次确认，不执行
    fireEvent.keyDown(window, { key: "1" });
    expect(mocks.proposalApprove).not.toHaveBeenCalled();
    expect(toast).toHaveBeenCalledWith(expect.stringContaining("请在 3 秒内再次点击确认执行"));
    expect(screen.getByRole("button", { name: /再次点击确认执行/ })).toBeTruthy();

    // 第二次按 1：真正调用批准
    fireEvent.keyDown(window, { key: "1" });
    await waitFor(() => expect(mocks.proposalApprove).toHaveBeenCalledTimes(1));
    expect(mocks.proposalApprove).toHaveBeenCalledWith("pr-purge-1");
  });

  it("参数哈希不一致时展示安全拦截横幅并禁止批准", async () => {
    const toast = vi.fn();
    const pr = mkProposal("pr-tamper-1", "clean_dirs", "被篡改参数的提案");
    mocks.proposals[pr.id] = pr;
    const detail = mkCleanDetail(pr);
    detail.args_integrity_ok = false;
    mocks.details[pr.id] = detail;

    const { container } = render(<DeskHarness proposals={[pr]} toast={toast} />);
    await waitFor(() => expect(screen.getByLabelText("目录隔离预演")).toBeTruthy());
    expect(container.textContent).toContain("安全拦截：提案参数哈希与创建时不一致");
    expect(container.textContent).toContain("哈希不一致");
    expect(
      (screen.getByRole("button", { name: /批准并执行/ }) as HTMLButtonElement).disabled,
    ).toBe(true);

    fireEvent.keyDown(window, { key: "1" });
    expect(mocks.proposalApprove).not.toHaveBeenCalled();
    expect(toast).toHaveBeenCalledWith(expect.stringContaining("安全拦截"), true);
  });

  it("按 3 打开内联退回框，填写理由后提交真实退回 API", async () => {
    const toast = vi.fn();
    const pr = mkProposal("pr-rej-1", "clean_dirs", "需要退回的清理提案");
    mocks.proposals[pr.id] = pr;
    mocks.details[pr.id] = mkCleanDetail(pr);

    render(<DeskHarness proposals={[pr]} toast={toast} />);
    await waitFor(() => expect(screen.getByLabelText("目录隔离预演")).toBeTruthy());

    fireEvent.keyDown(window, { key: "3" });
    const ta = screen.getByLabelText("退回理由") as HTMLTextAreaElement;
    fireEvent.change(ta, { target: { value: "这批目录下周还要用，先别清理" } });
    fireEvent.click(screen.getByRole("button", { name: /确认退回/ }));

    await waitFor(() =>
      expect(mocks.proposalReject).toHaveBeenCalledWith(
        "pr-rej-1",
        "这批目录下周还要用，先别清理",
      ),
    );
    await waitFor(() =>
      expect(toast).toHaveBeenCalledWith(expect.stringContaining("已退回提案 pr-rej-1")),
    );
  });

  it("按 H 搁置 24 小时走真实 API 并提示", async () => {
    const toast = vi.fn();
    const pr = mkProposal("pr-snooze-1", "clean_dirs", "暂时不处理的清理提案");
    mocks.proposals[pr.id] = pr;
    mocks.details[pr.id] = mkCleanDetail(pr);

    render(<DeskHarness proposals={[pr]} toast={toast} />);
    await waitFor(() => expect(screen.getByLabelText("目录隔离预演")).toBeTruthy());

    fireEvent.keyDown(window, { key: "h" });
    await waitFor(() => expect(mocks.proposalSnooze).toHaveBeenCalledWith(["pr-snooze-1"], 24));
    await waitFor(() =>
      expect(toast).toHaveBeenCalledWith(expect.stringContaining("已搁置 1 天")),
    );
  });

  it("按 X 多选两条后按 2 合并重复提案，保留首条并归档其余", async () => {
    const toast = vi.fn();
    const a = mkProposal("pr-a", "clean_dirs", "重复提案 A");
    const b = mkProposal("pr-b", "clean_dirs", "重复提案 B");
    mocks.proposals[a.id] = a;
    mocks.proposals[b.id] = b;
    mocks.details[a.id] = mkCleanDetail(a);
    mocks.details[b.id] = mkCleanDetail(b);

    const { container } = render(<DeskHarness proposals={[b, a]} toast={toast} />);
    // 自动选中队列首条（同风险同时间按 id 升序 → pr-a）
    await waitFor(() => expect(container.textContent).toContain("重复提案 A"));

    fireEvent.keyDown(window, { key: "x" }); // 多选 pr-a
    fireEvent.keyDown(window, { key: "j" }); // 列表导航到 pr-b
    await waitFor(() => expect(container.textContent).toContain("重复提案 B"));
    fireEvent.keyDown(window, { key: "x" }); // 多选 pr-b，凑够 2 条

    await waitFor(() => expect(container.textContent).toContain("已选 2 条提案"));
    fireEvent.keyDown(window, { key: "2" });

    await waitFor(() => expect(mocks.proposalMerge).toHaveBeenCalledTimes(1));
    expect(mocks.proposalMerge).toHaveBeenCalledWith("pr-b", ["pr-a"]);
    await waitFor(() =>
      expect(toast).toHaveBeenCalledWith(expect.stringContaining("已合并归档 1 条重复提案至 pr-b")),
    );
  });
});
