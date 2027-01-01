import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { SearchCard } from "../SearchCard";
import type { HitCard } from "../../types";

afterEach(cleanup);

function mkHit(over: Partial<HitCard> = {}): HitCard {
  return {
    file_id: "qb-hit-1",
    chunk_hash: "h-1",
    rel_path: ".quillbox/docs/缓存策略说明.md",
    title: "缓存策略说明",
    kind: "doc",
    status: "active",
    heading_path: "架构 / 缓存",
    line_start: 12,
    line_end: 30,
    snippet: "缓存 TTL 设为 90 秒，见 <img src=x onerror=1> 与旧版缓存对照。",
    score: 0.812,
    untrusted: true,
    stale_source: true,
    source_note: "源文件哈希已变更",
    tags: ["缓存", "TTL", "架构"],
    updated: "2027-01-01T00:00:00Z",
    refs: 3,
    size: 2048,
    quarantine: false,
    provenance: "external",
    summary: "缓存 TTL 规范",
    why_ranked: "正文 BM25 命中「缓存」+ 标签加权",
    route_names: ["BM25 正文", "标签路"],
    explain: {
      confidence_tier: "medium",
      coverage: 0.66,
      note: "EXPLAIN_MARKER",
    } as unknown as HitCard["explain"],
    ...over,
  };
}

function setup(hit: HitCard, query = "缓存 TTL") {
  const onOpen = vi.fn();
  const onPeek = vi.fn();
  const onSelect = vi.fn();
  const onToggleNeverInject = vi.fn();
  const toast = vi.fn();
  const utils = render(
    <SearchCard
      hit={hit}
      maxScore={1}
      query={query}
      onOpen={onOpen}
      onPeek={onPeek}
      onSelect={onSelect}
      onTagClick={vi.fn()}
      onToggleNeverInject={onToggleNeverInject}
      toast={toast}
    />,
  );
  return { ...utils, onOpen, onPeek, onSelect, onToggleNeverInject, toast };
}

describe("SearchCard", () => {
  it("高亮只生成 <mark> 纯文本节点，不解析片段里的 HTML", () => {
    const { container } = setup(mkHit());
    const marks = Array.from(container.querySelectorAll("mark")).map((m) => m.textContent);
    expect(marks.length).toBeGreaterThan(0);
    expect(marks).toContain("缓存");
    expect(marks.some((m) => m?.toLowerCase() === "ttl")).toBe(true);
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toContain("<img src=x onerror=1>");
  });

  it("展示不可信隔离与源变更徽标、排序理由与出处行区间", () => {
    const { container } = setup(mkHit());
    expect(container.textContent).toContain("外部未核实（隔离）");
    expect(container.textContent).toContain("源已变更");
    expect(screen.getByText("正文 BM25 命中「缓存」+ 标签加权")).toBeTruthy();
    expect(container.textContent).toContain(".quillbox/docs/缓存策略说明.md#L12-L30");
  });

  it("已核对且未隔离的文档不显示警示徽标", () => {
    const { container } = setup(
      mkHit({
        untrusted: false,
        quarantine: false,
        stale_source: false,
        source_note: "源哈希已核对",
      }),
    );
    expect(container.textContent).not.toContain("外部未核实");
    expect(container.textContent).not.toContain("源已变更");
    expect(container.textContent).toContain("源已核对");
  });

  it("展开 why 面板显示命中路由与 explain 调试 JSON", () => {
    const { container } = setup(mkHit());
    expect(container.textContent).not.toContain("BM25 正文");
    fireEvent.click(container.querySelector(".why-btn")!);
    expect(screen.getByText("BM25 正文")).toBeTruthy();
    expect(screen.getByText("标签路")).toBeTruthy();
    expect(container.textContent).toContain("EXPLAIN_MARKER");
  });

  it("打开 / 预览 / 永不注入 / 单击选中 都走回调且不互相误触发", () => {
    const { container, onOpen, onPeek, onSelect, onToggleNeverInject } = setup(mkHit());

    fireEvent.click(screen.getByText("打开"));
    expect(onOpen).toHaveBeenCalledWith(expect.objectContaining({ file_id: "qb-hit-1" }));
    onOpen.mockClear();

    fireEvent.click(screen.getByText("预览"));
    expect(onPeek).toHaveBeenCalledTimes(1);
    expect(onOpen).not.toHaveBeenCalled();

    fireEvent.click(screen.getByText("永不注入"));
    expect(onToggleNeverInject).toHaveBeenCalledWith(
      expect.objectContaining({ file_id: "qb-hit-1" }),
      true,
    );
    // 本地乐观态切换为「取消不注入」
    expect(screen.getByText("取消不注入")).toBeTruthy();
    fireEvent.click(screen.getByText("取消不注入"));
    expect(onToggleNeverInject).toHaveBeenLastCalledWith(
      expect.objectContaining({ file_id: "qb-hit-1" }),
      false,
    );

    onSelect.mockClear();
    fireEvent.click(container.querySelector(".sc-title")!);
    expect(onSelect).toHaveBeenCalledTimes(1);
  });

  it("点击标签触发 onTagClick，不冒泡到选中", () => {
    const onSelect = vi.fn();
    const onTagClick = vi.fn();
    render(
      <SearchCard
        hit={mkHit()}
        maxScore={1}
        query="缓存"
        onOpen={vi.fn()}
        onPeek={vi.fn()}
        onSelect={onSelect}
        onTagClick={onTagClick}
        onToggleNeverInject={vi.fn()}
        toast={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByText("TTL"));
    expect(onTagClick).toHaveBeenCalledWith("TTL");
    expect(onSelect).not.toHaveBeenCalled();
  });
});
