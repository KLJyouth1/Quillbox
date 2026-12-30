import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Viewer } from "../Viewer";
import type { FileContent } from "../../types";

beforeAll(() => {
  // jsdom 缺少的布局 API：CodeMirror 6 挂载时需要
  const proto = Range.prototype as unknown as Record<string, unknown>;
  if (!proto.getClientRects) {
    proto.getClientRects = () => ({
      length: 0,
      item: () => null,
      [Symbol.iterator]: function* () {},
    });
  }
  if (!proto.getBoundingClientRect) {
    proto.getBoundingClientRect = () => ({
      top: 0, left: 0, bottom: 0, right: 0, width: 0, height: 0, x: 0, y: 0,
      toJSON: () => ({}),
    });
  }
  if (!document.elementFromPoint) {
    document.elementFromPoint = () => null;
  }
});

afterEach(cleanup);

const fc: FileContent = {
  entry: {
    meta: {
      id: "qb-1", kind: "doc", kind_name: "", status: "active", source: "agent",
      session: "", task: "t", created: "2026-01-01T00:00:00Z", updated: "2026-01-01T00:00:00Z",
      ttl_days: null, hash: "x", tags: [], origin: "", supersedes: "",
    },
    rel_path: ".quillbox/docs/方案.md", size: 10, title: "方案", summary: "", refs: 0, days_left: null,
  },
  raw: "---\nqb_id: qb-1\n---\n\n# 方案\n\n正文**加粗**。\n",
  body: "# 方案\n\n正文**加粗**。\n",
  style: "frontmatter",
};

describe("Viewer", () => {
  it("默认预览；切到分栏后出现编辑器与实时预览（不显示 frontmatter）", async () => {
    const { container } = render(
      <Viewer content={fc} busy={false} onBack={() => undefined} onNavigate={() => undefined} onSave={vi.fn()} />,
    );
    expect(screen.getByText("分栏")).toBeTruthy();
    expect(container.querySelector(".split")).toBeNull();

    fireEvent.click(screen.getByText("分栏"));
    expect(container.querySelector(".split")).toBeTruthy();
    const prose = container.querySelector(".split-prose") as HTMLElement;
    expect(prose.innerHTML).toContain("<strong>加粗</strong>");
    expect(prose.innerHTML).not.toContain("qb_id");
  });
});
