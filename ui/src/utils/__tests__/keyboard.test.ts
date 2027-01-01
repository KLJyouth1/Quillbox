import { describe, expect, it } from "vitest";
import {
  classifyGlobalKey,
  handleChord,
  isCheckboxLike,
  isTypingTarget,
  type KeyContext,
  type KeyEventLike,
} from "../keyboard";

function ev(key: string, mods: Partial<KeyEventLike> = {}): KeyEventLike {
  return { key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...mods };
}

function ctx(over: Partial<KeyContext> = {}): KeyContext {
  return {
    paletteOpen: false,
    shortcutsOpen: false,
    peekOpen: false,
    pendingChord: null,
    isListView: false,
    ...over,
  };
}

describe("isTypingTarget / isCheckboxLike", () => {
  it("文本输入、textarea、select 视为输入中；checkbox 不视为输入中", () => {
    const text = document.createElement("input");
    expect(isTypingTarget(text)).toBe(true);
    const area = document.createElement("textarea");
    expect(isTypingTarget(area)).toBe(true);
    const select = document.createElement("select");
    expect(isTypingTarget(select)).toBe(true);
    const box = document.createElement("input");
    box.type = "checkbox";
    expect(isTypingTarget(box)).toBe(false);
    expect(isCheckboxLike(box)).toBe(true);
    expect(isTypingTarget(document.body)).toBe(false);
    expect(isTypingTarget(null)).toBe(false);
  });

  it("contenteditable 与 CodeMirror 视为输入中", () => {
    const editable = document.createElement("div");
    editable.setAttribute("contenteditable", "true");
    expect(isTypingTarget(editable)).toBe(true);
    const cm = document.createElement("div");
    cm.className = "cm-content";
    const inner = document.createElement("span");
    cm.appendChild(inner);
    expect(isTypingTarget(inner)).toBe(true);
  });
});

describe("classifyGlobalKey", () => {
  const body = document.body;

  it("修饰键组合优先于输入框判断", () => {
    const input = document.createElement("input");
    expect(classifyGlobalKey(ev("k", { ctrlKey: true }), input, ctx())).toEqual({ type: "palette" });
    expect(classifyGlobalKey(ev("k", { metaKey: true }), body, ctx())).toEqual({ type: "palette" });
    expect(classifyGlobalKey(ev("p", { ctrlKey: true }), body, ctx())).toEqual({ type: "palette" });
    expect(classifyGlobalKey(ev("b", { ctrlKey: true }), body, ctx())).toEqual({ type: "sidebar" });
    expect(classifyGlobalKey(ev("b", { ctrlKey: true, altKey: true }), body, ctx())).toEqual({
      type: "inspector",
    });
    expect(classifyGlobalKey(ev("j", { ctrlKey: true }), body, ctx())).toEqual({ type: "bottom" });
    expect(classifyGlobalKey(ev("s", { ctrlKey: true }), input, ctx())).toEqual({ type: "save" });
  });

  it("输入框内屏蔽页面动作，但保留 Escape", () => {
    const input = document.createElement("input");
    expect(classifyGlobalKey(ev("j"), input, ctx())).toEqual({ type: "none" });
    expect(classifyGlobalKey(ev("g"), input, ctx())).toEqual({ type: "none" });
    expect(classifyGlobalKey(ev(" "), input, ctx())).toEqual({ type: "none" });
    expect(classifyGlobalKey(ev("1"), input, ctx())).toEqual({ type: "none" });
    expect(classifyGlobalKey(ev("Escape"), input, ctx())).toEqual({ type: "escape" });
  });

  it("命令面板/快捷键帮助打开时只响应 Escape 与关闭帮助", () => {
    expect(classifyGlobalKey(ev("Escape"), body, ctx({ paletteOpen: true }))).toEqual({
      type: "escape",
    });
    expect(classifyGlobalKey(ev("j"), body, ctx({ paletteOpen: true }))).toEqual({ type: "none" });
    expect(classifyGlobalKey(ev("?"), body, ctx({ shortcutsOpen: true }))).toEqual({
      type: "shortcuts",
    });
    expect(classifyGlobalKey(ev("x"), body, ctx({ shortcutsOpen: true }))).toEqual({ type: "none" });
  });

  it("? / 打开帮助，/ 聚焦检索，G 和弦与列表导航、Space Peek", () => {
    expect(classifyGlobalKey(ev("?"), body, ctx())).toEqual({ type: "shortcuts" });
    expect(classifyGlobalKey(ev("/"), body, ctx())).toEqual({ type: "focusSearch" });
    expect(classifyGlobalKey(ev("g"), body, ctx())).toEqual({ type: "chord", key: "g" });
    expect(classifyGlobalKey(ev("a"), body, ctx({ pendingChord: "g" }))).toEqual({
      type: "chord",
      key: "a",
    });
    expect(classifyGlobalKey(ev("j"), body, ctx())).toEqual({ type: "listNext" });
    expect(classifyGlobalKey(ev("k"), body, ctx())).toEqual({ type: "listPrev" });
    expect(classifyGlobalKey(ev("ArrowDown"), body, ctx({ isListView: true }))).toEqual({
      type: "listNext",
    });
    expect(classifyGlobalKey(ev("ArrowUp"), body, ctx({ isListView: true }))).toEqual({
      type: "listPrev",
    });
    expect(classifyGlobalKey(ev("ArrowDown"), body, ctx({ isListView: false }))).toEqual({
      type: "none",
    });
    expect(classifyGlobalKey(ev("Enter"), body, ctx())).toEqual({ type: "open" });
    expect(classifyGlobalKey(ev(" "), body, ctx())).toEqual({ type: "peek" });
    expect(classifyGlobalKey(ev("j"), body, ctx({ peekOpen: true }))).toEqual({ type: "none" });
  });

  it("checkbox / radio 上的 Space 与 Enter 交还给原生控件，不触发 Peek/打开", () => {
    const box = document.createElement("input");
    box.type = "checkbox";
    expect(classifyGlobalKey(ev(" "), box, ctx())).toEqual({ type: "none" });
    expect(classifyGlobalKey(ev("Enter"), box, ctx())).toEqual({ type: "none" });
    // 但 j/k 列表导航仍可用
    expect(classifyGlobalKey(ev("j"), box, ctx())).toEqual({ type: "listNext" });
  });
});

describe("handleChord", () => {
  it("G 前缀映射全部九个工作区模式", () => {
    const expected: Array<[string, string]> = [
      ["h", "today"],
      ["a", "approvals"],
      ["s", "search"],
      ["f", "files"],
      ["d", "doctor"],
      ["l", "disk"],
      ["t", "timeline"],
      ["g", "graph"],
      ["p", "settings"],
    ];
    for (const [key, action] of expected) {
      expect(handleChord("g", key)).toEqual({ nextPending: null, action });
    }
    expect(handleChord("g", "A")).toEqual({ nextPending: null, action: "approvals" });
  });

  it("单独按 g 进入 pending，未知第二键清空 pending", () => {
    expect(handleChord(null, "g")).toEqual({ nextPending: "g" });
    expect(handleChord("g", "z")).toEqual({ nextPending: null });
    expect(handleChord(null, "z")).toEqual({ nextPending: null });
  });
});
