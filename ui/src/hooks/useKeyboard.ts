import { useEffect, useRef } from "react";
import { classifyGlobalKey, handleChord } from "../utils/keyboard";
import type { ListNav } from "./useListNav";

export interface UseKeyboardOptions {
  enabled?: boolean;
  paletteOpen: boolean;
  shortcutsOpen: boolean;
  peekOpen: boolean;
  pendingChord: string | null;
  isListView: boolean;
  listNavRef: { current: ListNav | null };
  onPalette: () => void;
  onToggleSidebar: () => void;
  onToggleInspector: () => void;
  onToggleBottom: () => void;
  onSave: () => void;
  onEscape: (fromTyping: boolean) => void;
  onToggleShortcuts: () => void;
  onFocusSearch: () => void;
  onChordNavigate: (action: string) => void;
  onChordChange: (pending: string | null) => void;
  onSpace: () => void;
}

export function useKeyboard(options: UseKeyboardOptions) {
  const optsRef = useRef(options);
  optsRef.current = options;
  const pendingRef = useRef(options.pendingChord);
  pendingRef.current = options.pendingChord;
  const chordTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    const clearChordTimer = () => {
      if (chordTimer.current !== null) {
        clearTimeout(chordTimer.current);
        chordTimer.current = null;
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      const o = optsRef.current;
      if (o.enabled === false) {
        // 独立文件模式仍拦截浏览器 Ctrl+S 保存网页并交由编辑器保存
        if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "s") {
          e.preventDefault();
          o.onSave();
        }
        return;
      }

      const intent = classifyGlobalKey(e, e.target, {
        paletteOpen: o.paletteOpen,
        shortcutsOpen: o.shortcutsOpen,
        peekOpen: o.peekOpen,
        pendingChord: pendingRef.current,
        isListView: o.isListView,
      });

      if (intent.type === "none") return;
      e.preventDefault();

      switch (intent.type) {
        case "palette":
          o.onPalette();
          return;
        case "sidebar":
          o.onToggleSidebar();
          return;
        case "inspector":
          o.onToggleInspector();
          return;
        case "bottom":
          o.onToggleBottom();
          return;
        case "save":
          o.onSave();
          return;
        case "escape":
          clearChordTimer();
          if (pendingRef.current) o.onChordChange(null);
          o.onEscape(e.target instanceof HTMLElement && e.target.closest("input, textarea, select, [contenteditable]") !== null);
          return;
        case "shortcuts":
          o.onToggleShortcuts();
          return;
        case "focusSearch":
          o.onFocusSearch();
          return;
        case "chord": {
          const prev = pendingRef.current;
          if (!prev && intent.key === "g") {
            o.onChordChange("g");
            clearChordTimer();
            chordTimer.current = setTimeout(() => {
              o.onChordChange(null);
              chordTimer.current = null;
            }, 1200);
            return;
          }
          clearChordTimer();
          o.onChordChange(null);
          const res = handleChord(prev, intent.key);
          if (res.action) o.onChordNavigate(res.action);
          return;
        }
        case "listNext":
          o.listNavRef.current?.next();
          return;
        case "listPrev":
          o.listNavRef.current?.prev();
          return;
        case "open":
          o.listNavRef.current?.open?.();
          return;
        case "peek":
          o.onSpace();
          return;
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => {
      clearChordTimer();
      window.removeEventListener("keydown", onKeyDown);
    };
  }, []);
}
