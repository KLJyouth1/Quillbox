const NON_TEXT_INPUT_TYPES = new Set([
  "checkbox",
  "radio",
  "button",
  "submit",
  "reset",
  "range",
  "color",
  "file",
  "image",
]);

/** 仅文本输入类控件 / textarea / select / contenteditable / CodeMirror 视为输入中；checkbox 不视为输入中。 */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (!target || typeof Element === "undefined" || !(target instanceof Element)) return false;
  if (target.closest(".cm-content")) return true;
  const editable = target.closest("[contenteditable='true'], [contenteditable=''], [contenteditable='plaintext-only']");
  if (editable || (target as HTMLElement).isContentEditable) return true;

  if (target instanceof HTMLInputElement) {
    const type = (target.getAttribute("type") || "text").toLowerCase();
    return !NON_TEXT_INPUT_TYPES.has(type);
  }
  if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return true;
  return false;
}

export function isCheckboxLike(target: EventTarget | null): boolean {
  if (typeof HTMLInputElement === "undefined" || !(target instanceof HTMLInputElement)) return false;
  return ["checkbox", "radio", "button", "submit", "range"].includes(target.type);
}

const CHORD_ACTIONS: Record<string, string> = {
  h: "today",
  a: "approvals",
  s: "search",
  f: "files",
  d: "doctor",
  l: "disk",
  t: "timeline",
  g: "graph",
  p: "settings",
  ",": "settings",
};

export function handleChord(
  pending: string | null,
  key: string,
): { nextPending: string | null; action?: string } {
  const k = key.toLowerCase();
  if (pending === "g") {
    const action = CHORD_ACTIONS[k];
    if (action) return { nextPending: null, action };
    return { nextPending: null };
  }
  if (key === "g") return { nextPending: "g" };
  return { nextPending: null };
}

export interface KeyEventLike {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
}

export interface KeyContext {
  paletteOpen: boolean;
  shortcutsOpen: boolean;
  peekOpen: boolean;
  pendingChord: string | null;
  isListView: boolean;
}

export type KeyIntent =
  | { type: "none" }
  | { type: "palette" }
  | { type: "sidebar" }
  | { type: "inspector" }
  | { type: "bottom" }
  | { type: "save" }
  | { type: "escape" }
  | { type: "shortcuts" }
  | { type: "focusSearch" }
  | { type: "chord"; key: string }
  | { type: "listNext" }
  | { type: "listPrev" }
  | { type: "open" }
  | { type: "peek" };

/**
 * 纯函数键盘意图判定（useKeyboard 直接调用）：
 * 修饰键组合优先；输入框内除修饰键组合与 Escape 外一律返回 none，绝不触发 J/K/1/X/G/Space 等页面动作。
 */
export function classifyGlobalKey(
  ev: KeyEventLike,
  target: EventTarget | null,
  ctx: KeyContext,
): KeyIntent {
  const mod = ev.ctrlKey || ev.metaKey;
  const lower = ev.key.toLowerCase();

  if (mod && !ev.altKey && (lower === "k" || lower === "p")) return { type: "palette" };
  if (mod && ev.altKey && lower === "b") return { type: "inspector" };
  if (mod && !ev.altKey && !ev.shiftKey && lower === "b") return { type: "sidebar" };
  if (mod && !ev.altKey && !ev.shiftKey && lower === "j") return { type: "bottom" };
  if (mod && !ev.altKey && lower === "s") return { type: "save" };
  if (mod || ev.altKey) return { type: "none" };

  if (ctx.paletteOpen || ctx.shortcutsOpen) {
    if (ev.key === "Escape") return { type: "escape" };
    if (ctx.shortcutsOpen && !ctx.paletteOpen && ev.key === "?") return { type: "shortcuts" };
    return { type: "none" };
  }

  if (isTypingTarget(target)) {
    if (ev.key === "Escape") return { type: "escape" };
    return { type: "none" };
  }

  if (ev.key === "Escape") return { type: "escape" };
  if (ctx.peekOpen) return { type: "none" };

  if (ev.key === "?") return { type: "shortcuts" };
  if (ev.key === "/") return { type: "focusSearch" };

  if (ctx.pendingChord === "g") return { type: "chord", key: ev.key };
  if (ev.key === "g") return { type: "chord", key: "g" };

  if (isCheckboxLike(target) && (ev.key === " " || ev.key === "Spacebar" || ev.key === "Enter")) {
    return { type: "none" };
  }

  if (ev.key === "j" || (ev.key === "ArrowDown" && ctx.isListView)) return { type: "listNext" };
  if (ev.key === "k" || (ev.key === "ArrowUp" && ctx.isListView)) return { type: "listPrev" };
  if (ev.key === "Enter") return { type: "open" };
  if (ev.key === " " || ev.key === "Spacebar") return { type: "peek" };

  return { type: "none" };
}
