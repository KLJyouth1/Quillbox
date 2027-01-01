import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { CommandPalette, filterPaletteItems, type PaletteItem } from "../CommandPalette";
import { DoctorView, type DoctorSubTab } from "../DoctorView";
import { PitfallChip } from "../DoctorSubPanels";
import type {
  DoctorCheck,
  DoctorReport,
  Proposal,
  SchemaLedger,
  SchemaToolItem,
} from "../../types";

const mocks = vi.hoisted(() => ({
  recall: vi.fn(),
}));

vi.mock("../../api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../api")>();
  return {
    ...actual,
    api: {
      ...actual.api,
      recall: mocks.recall,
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
  mocks.recall.mockResolvedValue({ hits: [] });
});

afterEach(cleanup);

function mkProposal(id: string, kind: string, reason: string): Proposal {
  return {
    id,
    kind,
    args: "{}",
    reason,
    status: "pending",
    created_at: "2027-01-01T00:00:00Z",
    decided_at: "",
    decided_by: "",
    result: "",
    args_sha256: `sha-${id}`,
  };
}

describe("CommandPalette（Ctrl+K 命令面板）", () => {
  const pending = mkProposal("pr-p1", "gc", "清理 3 个过期文件");

  it("filterPaletteItems 按多词 AND 过滤 label / mono / keywords", () => {
    const items: PaletteItem[] = [
      { key: "a", group: "跳转", label: "磁盘账本", keywords: "disk 磁盘", action: { type: "mode", mode: "disk" } },
      { key: "b", group: "跳转", label: "Doctor 体检", keywords: "doctor 体检", action: { type: "mode", mode: "doctor" } },
    ];
    expect(filterPaletteItems(items, "disk")).toHaveLength(1);
    expect(filterPaletteItems(items, "doctor 体检")[0].key).toBe("b");
    expect(filterPaletteItems(items, "  ")).toHaveLength(2);
    expect(filterPaletteItems(items, "不存在")).toHaveLength(0);
  });

  it("渲染命令面板、过滤命令、点击执行并关闭", () => {
    const onClose = vi.fn();
    const onExecute = vi.fn();
    render(
      <CommandPalette open onClose={onClose} onExecute={onExecute} proposals={[pending]} />,
    );
    expect(screen.getByRole("dialog", { name: "命令面板" })).toBeTruthy();
    const input = screen.getByRole("combobox", { name: "搜索命令或文档" }) as HTMLInputElement;
    expect(screen.getByText("磁盘账本")).toBeTruthy();
    expect(screen.getByText("同步索引")).toBeTruthy();

    fireEvent.change(input, { target: { value: "doctor" } });
    expect(screen.getByText("Doctor 体检")).toBeTruthy();
    expect(screen.queryByText("磁盘账本")).toBeNull();
    expect(screen.queryByText("同步索引")).toBeNull();

    fireEvent.click(screen.getByText("Doctor 体检"));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onExecute).toHaveBeenCalledWith({ type: "mode", mode: "doctor" });
  });

  it("输入关键字后 Enter 执行当前高亮项，Escape 关闭", () => {
    const onClose = vi.fn();
    const onExecute = vi.fn();
    render(
      <CommandPalette open onClose={onClose} onExecute={onExecute} proposals={[pending]} />,
    );
    const input = screen.getByRole("combobox", { name: "搜索命令或文档" });
    fireEvent.change(input, { target: { value: "approve" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onExecute).toHaveBeenCalledWith({ type: "mode", mode: "approvals" });
    expect(onClose).toHaveBeenCalledTimes(1);

    fireEvent.keyDown(input, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("输入查询经 150ms 防抖后调用 recall 并把文档命中列入面板，点击以 doc 动作执行", async () => {
    mocks.recall.mockResolvedValue({
      hits: [
        {
          file_id: "qb-doc-1",
          rel_path: ".quillbox/docs/缓存策略说明.md",
          title: "缓存策略说明",
        },
      ],
    });
    const onClose = vi.fn();
    const onExecute = vi.fn();
    render(
      <CommandPalette open onClose={onClose} onExecute={onExecute} proposals={[pending]} />,
    );
    const input = screen.getByRole("combobox", { name: "搜索命令或文档" });
    fireEvent.change(input, { target: { value: "缓存" } });
    await waitFor(() => expect(screen.getByText("缓存策略说明")).toBeTruthy(), {
      timeout: 2000,
    });
    expect(mocks.recall).toHaveBeenCalledWith("缓存", { limit: 5 });
    fireEvent.click(screen.getByText("缓存策略说明"));
    expect(onExecute).toHaveBeenCalledWith({ type: "doc", id: "qb-doc-1" });
  });

  it("没有匹配命令时提供「去检索页搜索」兜底动作", async () => {
    const onClose = vi.fn();
    const onExecute = vi.fn();
    render(
      <CommandPalette open onClose={onClose} onExecute={onExecute} proposals={[pending]} />,
    );
    const input = screen.getByRole("combobox", { name: "搜索命令或文档" });
    fireEvent.change(input, { target: { value: "zzz-no-such-cmd" } });
    await waitFor(() => expect(screen.getByText("没有匹配的命令")).toBeTruthy(), {
      timeout: 2000,
    });
    fireEvent.click(screen.getByRole("button", { name: /去检索页搜索/ }));
    expect(onExecute).toHaveBeenCalledWith({ type: "searchQuery", query: "zzz-no-such-cmd" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

function mkLedger(profile: string, names: string[], tokens: number): SchemaLedger {
  const tools: SchemaToolItem[] = names.map((name, i) => ({
    name: `quillbox_${name}`,
    group: "检索",
    tokens: 50 + i,
    description_tokens: 20,
    bytes: (50 + i) * 4,
  }));
  return {
    profile,
    tool_count: names.length,
    total_tokens: tokens,
    total_bytes: tokens * 4,
    context_200k_pct: Math.round((tokens / 200000) * 10000) / 100,
    annotations_complete: true,
    tools,
  };
}

function mkCheck(over: Partial<DoctorCheck> & Pick<DoctorCheck, "id" | "title">): DoctorCheck {
  return {
    category: "index",
    severity: "ok",
    conclusion: "已加载 40 篇 / 179 块",
    impact: "检索可用",
    evidence: [],
    action_label: "",
    action_kind: "none",
    action_payload: {},
    fix_command: null,
    ...over,
  };
}

describe("DoctorView 四子标签与 MCP 自律账本", () => {
  const report: DoctorReport = {
    ok: false,
    score: 85,
    score_breakdown: [{ item: "Hook 配置存在风险", points: -5 }],
    generated_at: "2027-01-01T00:00:00Z",
    duration_ms: 12,
    checks: [
      mkCheck({
        id: "index.exists",
        title: "索引存在且可读写",
        category: "index",
        severity: "ok",
        evidence: ["manifest schema 3", "docs=40 chunks=179"],
      }),
      mkCheck({
        id: "hooks.on_failure",
        title: "Hook 配置疑似 on_failure 未设 block",
        category: "hooks",
        severity: "warn",
        conclusion: "检测到 1 个 hook 未声明失败阻断策略",
        impact: "hook 崩溃时可能静默放行",
        evidence: ["settings.json#hooks.PreToolUse"],
        action_label: "",
        action_kind: "none",
        fix_command: "qb hook audit",
      }),
    ],
    summary: { errors: 0, warns: 1, infos: 0, oks: 1 },
    mcp_self: {
      profiles: {
        readonly: mkLedger("readonly", ["status", "recall"], 1200),
        core: mkLedger("core", ["status", "recall", "doctor"], 2600),
        full: mkLedger("full", ["status", "recall", "doctor", "hook_test"], 3400),
      },
    },
  };

  function renderDoctor(reportOrNull: DoctorReport | null = report) {
    const handlers = {
      onReportChange: vi.fn(),
      onSubTabChange: vi.fn(),
      onSeverityFilterChange: vi.fn(),
      onScopeChange: vi.fn(),
      onRunDoctor: vi.fn(async () => null),
      onRefreshStatus: vi.fn(),
      onOpenFileByPath: vi.fn(async () => true),
      onGoFilesFilter: vi.fn(),
      onGoProposal: vi.fn(),
      toast: vi.fn(),
    };
    const utils = render(
      <DoctorView
        report={reportOrNull}
        subTab={"checks" as DoctorSubTab}
        severityFilter="all"
        focusCheckId={null}
        scope="all"
        doctorBusy={false}
        reviewRBadge={2}
        onReportChange={handlers.onReportChange}
        onSubTabChange={handlers.onSubTabChange}
        onSeverityFilterChange={handlers.onSeverityFilterChange}
        onScopeChange={handlers.onScopeChange}
        onRunDoctor={handlers.onRunDoctor}
        onRefreshStatus={handlers.onRefreshStatus}
        onOpenFileByPath={handlers.onOpenFileByPath}
        onGoFilesFilter={handlers.onGoFilesFilter}
        onGoProposal={handlers.onGoProposal}
        toast={handlers.toast}
      />,
    );
    return { ...utils, handlers };
  }

  it("四子标签齐全，分数环与检查项渲染，切换子标签与严重度过滤走回调", () => {
    const { container, handlers } = renderDoctor();
    expect(container.querySelector('svg[aria-label="健康分 85"]')).toBeTruthy();
    const text = container.textContent ?? "";
    expect(text).toContain("耗时 12 ms");
    expect(text).toContain("索引存在且可读写");
    expect(text).toContain("Hook 配置疑似 on_failure 未设 block");

    fireEvent.click(screen.getByRole("button", { name: /规则加载矩阵/ }));
    expect(handlers.onSubTabChange).toHaveBeenCalledWith("rules");
    fireEvent.click(screen.getByRole("button", { name: /Hook 审计与试跑/ }));
    expect(handlers.onSubTabChange).toHaveBeenCalledWith("hooks");
    expect(screen.getByRole("button", { name: /待复核队列/ }).textContent).toContain("2");

    fireEvent.click(screen.getByRole("button", { name: /警告 warn 1/ }));
    expect(handlers.onSeverityFilterChange).toHaveBeenCalledWith("warn");
    fireEvent.click(screen.getByRole("button", { name: /重新体检/ }));
    expect(handlers.onRunDoctor).toHaveBeenCalledWith("all");
  });

  it("MCP 三档 schema 账本：默认展示摘要，展开后显示各档工具明细", () => {
    const { container } = renderDoctor();
    const text = container.textContent ?? "";
    expect(text).toContain("readonly 2 工具 ~1200 tok");
    expect(text).toContain("core 3 工具 ~2600 tok");
    expect(text).toContain("full 4 工具 ~3400 tok");
    expect(screen.queryByText("quillbox_hook_test")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "查看工具明细" }));
    expect(screen.getByText("quillbox_hook_test")).toBeTruthy();
    expect(screen.getAllByText("quillbox_status").length).toBe(3);
  });

  it("展开检查项详情显示证据与真实修复命令", () => {
    const { container } = renderDoctor();
    const detailButtons = screen.getAllByRole("button", { name: /详情/ });
    expect(detailButtons.length).toBe(2);
    expect(container.textContent).not.toContain("manifest schema 3");

    fireEvent.click(detailButtons[0]);
    expect(container.textContent).toContain("manifest schema 3");

    fireEvent.click(screen.getAllByRole("button", { name: /详情/ })[1]);
    expect(container.textContent).toContain("qb hook audit");
    expect(container.textContent).toContain("settings.json#hooks.PreToolUse");
  });

  it("尚未体检时给出只读说明与「运行只读体检」入口", () => {
    const { handlers } = renderDoctor(null);
    expect(screen.getByText(/点击上方「运行只读体检」开始检查/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /运行只读体检/ }));
    expect(handlers.onRunDoctor).toHaveBeenCalledWith("all");
  });
});

describe("PitfallChip", () => {
  it("五种坑位状态映射为不同语义徽标", () => {
    const { container, rerender } = render(<PitfallChip status="pass" />);
    expect(container.textContent).toContain("通过 pass");
    rerender(<PitfallChip status="fail" />);
    expect(container.textContent).toContain("未过 fail");
    rerender(<PitfallChip status="warn" />);
    expect(container.textContent).toContain("注意 warn");
    rerender(<PitfallChip status="skip" />);
    expect(container.textContent).toContain("不适用 skip");
    rerender(<PitfallChip status="not_tested" />);
    expect(container.textContent).toContain("未实测");
  });
});
