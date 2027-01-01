import { describe, expect, it } from "vitest";
import { splitHighlight, tokenizeQuery } from "../highlight";
import { computeTreemap } from "../treemap";
import {
  isSnoozedActive,
  isViewedCurrent,
  proposalKindLabel,
  riskForProposal,
  sortProposalsByRisk,
  viewFingerprint,
} from "../proposals";
import type { Proposal } from "../../types";

function pr(id: string, kind: string, created = "2027-01-01T00:00:00Z"): Proposal {
  return {
    id,
    kind,
    args: "{}",
    reason: "r",
    status: "pending",
    created_at: created,
    decided_at: "",
    decided_by: "",
    result: "",
    args_sha256: `sha-${id}`,
  };
}

describe("tokenizeQuery", () => {
  it("英文按词小写去重，中文保留整词与二字组，过滤单字虚词", () => {
    const terms = tokenizeQuery("缓存 TTL 策略");
    expect(terms).toContain("缓存");
    expect(terms).toContain("ttl");
    expect(terms).toContain("策略");
    const long = tokenizeQuery("数据库设计");
    expect(long).toContain("数据库设计");
    expect(long).toContain("数据");
    expect(long).toContain("据库");
    expect(long).not.toContain("的");
    const single = tokenizeQuery("的 我 a b");
    expect(single).toEqual([]);
  });
});

describe("splitHighlight", () => {
  it("拼接后与原文完全一致，命中片段按原文切分", () => {
    const text = "缓存 TTL 与缓存策略";
    const segs = splitHighlight(text, ["缓存", "TTL"]);
    expect(segs.map((s) => s.text).join("")).toBe(text);
    expect(segs.filter((s) => s.hit).map((s) => s.text)).toEqual(["缓存", "TTL", "缓存"]);
  });

  it("重叠候选长词优先，相邻命中合并", () => {
    const segs = splitHighlight("abcdef", ["abc", "bcd"]);
    expect(segs.map((s) => s.text).join("")).toBe("abcdef");
    expect(segs.filter((s) => s.hit).map((s) => s.text)).toEqual(["abc"]);
    const merged = splitHighlight("abcd", ["ab", "cd"]);
    expect(merged.filter((s) => s.hit).map((s) => s.text)).toEqual(["abcd"]);
  });

  it("HTML 字面量只作为纯文本片段返回，不做任何标签解析", () => {
    const raw = `<img src=x onerror="alert(1)"> 缓存`;
    const segs = splitHighlight(raw, ["img", "缓存"]);
    expect(segs.map((s) => s.text).join("")).toBe(raw);
    expect(segs.some((s) => s.hit && s.text === "img")).toBe(true);
    expect(segs.every((s) => typeof s.text === "string")).toBe(true);
  });

  it("空文本、空词表优雅回退", () => {
    expect(splitHighlight("", ["x"])).toEqual([{ text: "", hit: false }]);
    expect(splitHighlight("abc", [])).toEqual([{ text: "abc", hit: false }]);
    expect(splitHighlight("abc", ["zzz"])).toEqual([{ text: "abc", hit: false }]);
  });
});

describe("computeTreemap", () => {
  const items = [
    { id: "a", value: 50 },
    { id: "b", value: 30 },
    { id: "c", value: 20 },
    { id: "zero", value: 0 },
    { id: "neg", value: -5 },
  ];

  it("跳过非正值，面积与 value 成正比且严格落在画布内", () => {
    const rects = computeTreemap(items, 400, 200);
    expect(rects.map((r) => r.id)).toEqual(["a", "b", "c"]);
    const canvas = 400 * 200;
    for (const r of rects) {
      expect(r.x).toBeGreaterThanOrEqual(-1e-6);
      expect(r.y).toBeGreaterThanOrEqual(-1e-6);
      expect(r.x + r.w).toBeLessThanOrEqual(400 + 1e-4);
      expect(r.y + r.h).toBeLessThanOrEqual(200 + 1e-4);
      const value = items.find((it) => it.id === r.id)!.value;
      expect((r.w * r.h) / canvas).toBeCloseTo(value / 100, 4);
    }
    const sum = rects.reduce((s, r) => s + r.w * r.h, 0);
    expect(sum / canvas).toBeCloseTo(1, 3);
  });

  it("矩形互不重叠且结果确定", () => {
    const rects = computeTreemap(items, 400, 200);
    for (let i = 0; i < rects.length; i++) {
      for (let j = i + 1; j < rects.length; j++) {
        const a = rects[i];
        const b = rects[j];
        const overlapW = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
        const overlapH = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
        const overlap = Math.max(0, overlapW) * Math.max(0, overlapH);
        expect(overlap).toBeLessThan(1e-3);
      }
    }
    expect(computeTreemap(items, 400, 200)).toEqual(rects);
  });

  it("零画布或全非正输入返回空数组", () => {
    expect(computeTreemap(items, 0, 200)).toEqual([]);
    expect(computeTreemap([{ id: "x", value: 0 }], 100, 100)).toEqual([]);
  });
});

describe("提案风险与 Viewed 指纹", () => {
  it("风险映射：trash_purge 高，clean_dirs/adopt_all 中，gc/cache_clean 低；显式 risk_level 优先", () => {
    expect(riskForProposal({ kind: "trash_purge" })).toBe("high");
    expect(riskForProposal({ kind: "clean_dirs" })).toBe("medium");
    expect(riskForProposal({ kind: "adopt_all" })).toBe("medium");
    expect(riskForProposal({ kind: "gc" })).toBe("low");
    expect(riskForProposal({ kind: "cache_clean" })).toBe("low");
    expect(riskForProposal({ kind: "gc", risk_level: "high" })).toBe("high");
    expect(proposalKindLabel("clean_dirs")).toContain("隔离");
  });

  it("审批队列排序：高风险优先，同风险按创建时间升序", () => {
    const list = [
      pr("pr-gc", "gc", "2027-01-01T00:00:00Z"),
      pr("pr-clean", "clean_dirs", "2027-01-01T00:02:00Z"),
      pr("pr-purge", "trash_purge", "2027-01-01T00:03:00Z"),
      pr("pr-cache", "cache_clean", "2027-01-01T00:01:00Z"),
    ];
    expect(sortProposalsByRisk(list).map((p) => p.id)).toEqual([
      "pr-purge",
      "pr-clean",
      "pr-gc",
      "pr-cache",
    ]);
  });

  it("Viewed 指纹随 args_sha256/args 变化，内容变化后需重新核对", () => {
    const a = pr("pr-1", "clean_dirs");
    const fp = viewFingerprint(a);
    const map = { [a.id]: fp };
    expect(isViewedCurrent(map, a)).toBe(true);
    const tampered = { ...a, args: JSON.stringify({ paths: ["other"] }) };
    expect(isViewedCurrent(map, tampered)).toBe(false);
    expect(isViewedCurrent(map, null)).toBe(false);
  });

  it("搁置是否生效按时间判断", () => {
    const now = Date.parse("2027-01-01T00:00:00Z");
    expect(isSnoozedActive({ "pr-1": "2027-01-02T00:00:00Z" }, "pr-1", now)).toBe(true);
    expect(isSnoozedActive({ "pr-1": "2026-12-31T00:00:00Z" }, "pr-1", now)).toBe(false);
    expect(isSnoozedActive({}, "pr-1", now)).toBe(false);
  });
});
