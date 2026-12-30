import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Sidebar, type View } from "../Sidebar";
import type { ProjectInfo } from "../../types";

afterEach(cleanup);

const project: ProjectInfo = { root: "E:/demo", name: "demo", counts: [] };

describe("Sidebar", () => {
  it("显示各状态计数（含已替代）并响应点击切换视图", () => {
    const onView = vi.fn();
    const view: View = { kind: "files", status: null, expiredOnly: false };
    render(
      <Sidebar
        view={view}
        onView={onView}
        counts={{ draft: 4, active: 2, stale: 1, archived: 1, superseded: 1 }}
        expiredCount={2}
        strayCount={3}
        trashCount={1}
        pendingProposals={2}
        project={project}
      />,
    );
    // 全部 = 4+2+1+1+1 = 9
    expect(screen.getByText("全部").textContent).toContain("9");
    expect(screen.getByText("已替代")).toBeTruthy();
    expect(screen.getByText("E:/demo")).toBeTruthy();

    fireEvent.click(screen.getByText("游离产物"));
    expect(onView).toHaveBeenCalledWith({ kind: "strays" });
    fireEvent.click(screen.getByText("已过期"));
    expect(onView).toHaveBeenCalledWith({ kind: "files", status: null, expiredOnly: true });

    // 治理：待批准提案计数 + 切换
    expect(screen.getByText("待批准提案").textContent).toContain("2");
    fireEvent.click(screen.getByText("待批准提案"));
    expect(onView).toHaveBeenCalledWith({ kind: "proposals" });
  });
});
