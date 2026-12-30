import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ProposalsPanel } from "../Proposals";
import type { Proposal } from "../../types";

const approveMock = vi.fn().mockResolvedValue({
  id: "pr-1",
  kind: "adopt_all",
  status: "approved",
  result: "已收编 2 个游离产物（跳过 0）",
});
const rejectMock = vi.fn().mockResolvedValue({ id: "pr-2", status: "rejected", result: "先别动" });

vi.mock("../../api", () => ({
  shortTime: (s: string) => (s ? s.replace("T", " ").slice(0, 16) : "—"),
  api: {
    proposalApprove: (...args: unknown[]) => approveMock(...args),
    proposalReject: (...args: unknown[]) => rejectMock(...args),
  },
}));

afterEach(() => {
  cleanup();
  approveMock.mockClear();
  rejectMock.mockClear();
});

const base: Omit<Proposal, "id" | "kind" | "reason" | "status"> = {
  args: "{}",
  created_at: "2026-12-29T12:00:00Z",
  decided_at: "",
  decided_by: "",
  result: "",
};

describe("ProposalsPanel", () => {
  it("空态说明 Agent 只能提议、由人批准", () => {
    render(<ProposalsPanel proposals={[]} onChanged={() => undefined} toast={() => undefined} />);
    expect(screen.getByText("没有待批准的提案")).toBeTruthy();
  });

  it("批准需二次确认，确认后调用 proposalApprove 并刷新", async () => {
    const onChanged = vi.fn();
    const toast = vi.fn();
    const proposals: Proposal[] = [
      { ...base, id: "pr-1", kind: "adopt_all", reason: "收编根目录产物", status: "pending" },
      { ...base, id: "pr-2", kind: "gc", reason: "清理过期", status: "pending" },
      { ...base, id: "pr-0", kind: "cache_clean", reason: "清缓存", status: "approved", decided_by: "human", result: "已清理缓存" },
    ];
    render(<ProposalsPanel proposals={proposals} onChanged={onChanged} toast={toast} />);
    expect(screen.getByText(/2 条待批准/)).toBeTruthy();

    // 点击第一条的「批准…」→ 弹出确认框，尚未调用 API
    const approveButtons = screen.getAllByText("批准…");
    fireEvent.click(approveButtons[0]);
    expect(approveMock).not.toHaveBeenCalled();
    expect(screen.getByText("批准并执行提案")).toBeTruthy();

    // 确认执行
    fireEvent.click(screen.getByText("批准并执行"));
    await waitFor(() => expect(approveMock).toHaveBeenCalledWith("pr-1"));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(toast).toHaveBeenCalledWith(expect.stringContaining("已批准并执行"));
  });

  it("拒绝可附理由并调用 proposalReject", async () => {
    const onChanged = vi.fn();
    const proposals: Proposal[] = [
      { ...base, id: "pr-2", kind: "gc", reason: "清理过期", status: "pending" },
    ];
    render(<ProposalsPanel proposals={proposals} onChanged={onChanged} toast={() => undefined} />);
    fireEvent.click(screen.getByText("拒绝"));
    const box = screen.getByLabelText("拒绝理由");
    fireEvent.change(box, { target: { value: "先别动" } });
    // 弹窗里的「拒绝」确认按钮（列表行里也有一个「拒绝」按钮，取最后一个 = Modal 的确定按钮）
    const rejectButtons = screen.getAllByText("拒绝");
    fireEvent.click(rejectButtons[rejectButtons.length - 1]);
    await waitFor(() => expect(rejectMock).toHaveBeenCalledWith("pr-2", "先别动"));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
  });
});
