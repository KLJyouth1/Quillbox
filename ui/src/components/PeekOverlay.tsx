import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { FileContent } from "../types";
import { renderMarkdown } from "../utils/markdown";
import { isTypingTarget } from "../utils/keyboard";
import { Icon } from "./Icon";

export interface PeekItem {
  id: string;
  title: string;
  sub: string;
  kind?: string;
  line_start?: number;
  line_end?: number;
}

export function PeekOverlay({
  items,
  index,
  onIndexChange,
  onClose,
  onOpen,
}: {
  items: PeekItem[];
  index: number;
  onIndexChange: (i: number) => void;
  onClose: () => void;
  onOpen: (item: PeekItem) => void;
}) {
  const item = items[index];
  const [content, setContent] = useState<FileContent | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const reqRef = useRef(0);
  const prevFocus = useRef<Element | null>(null);
  const closeBtnRef = useRef<HTMLButtonElement | null>(null);
  const onCloseRef = useRef(onClose);
  const onOpenRef = useRef(onOpen);
  const onIndexRef = useRef(onIndexChange);
  onCloseRef.current = onClose;
  onOpenRef.current = onOpen;
  onIndexRef.current = onIndexChange;

  useEffect(() => {
    prevFocus.current = document.activeElement;
    closeBtnRef.current?.focus();
    return () => {
      const el = prevFocus.current as HTMLElement | null;
      requestAnimationFrame(() => el?.focus?.());
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (isTypingTarget(e.target)) {
        if (e.key === "Escape") onCloseRef.current();
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        onCloseRef.current();
      } else if ((e.key === "j" || e.key === "ArrowDown") && index < items.length - 1) {
        e.preventDefault();
        onIndexRef.current(index + 1);
      } else if ((e.key === "k" || e.key === "ArrowUp") && index > 0) {
        e.preventDefault();
        onIndexRef.current(index - 1);
      } else if (e.key === "Enter" && items[index]) {
        e.preventDefault();
        onOpenRef.current(items[index]);
      } else if (e.key === " ") {
        e.preventDefault();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [index, items]);

  useEffect(() => {
    if (!item) return;
    const seq = ++reqRef.current;
    setLoading(true);
    setError(null);
    setContent(null);
    api
      .readFile(item.id)
      .then((c) => {
        if (seq !== reqRef.current) return;
        setContent(c);
        setLoading(false);
      })
      .catch((e) => {
        if (seq !== reqRef.current) return;
        setError(String(e));
        setLoading(false);
      });
  }, [item?.id]);

  if (!item) return null;

  const isCode =
    item.kind === "script" ||
    content?.entry.meta.kind === "script" ||
    (!/\.(md|markdown|txt)$/i.test(content?.entry.rel_path || item.sub) &&
      content?.entry.meta.kind !== "doc");

  const lines =
    content && item.line_start && item.line_end
      ? content.raw.split(/\r?\n/).slice(Math.max(0, item.line_start - 1), item.line_end)
      : [];

  return (
    <div className="overlay-backdrop" onClick={onClose}>
      <div
        className="peek-box"
        role="dialog"
        aria-modal="true"
        aria-label="快速预览"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="peek-head">
          <Icon name="eye" size={15} />
          <div className="peek-title-wrap">
            <div className="peek-title">{item.title}</div>
            <div className="mono peek-sub">{item.sub}</div>
          </div>
          <span className="peek-hint">J/K 切换上/下一条 · Enter 打开 · Esc 关闭</span>
          <span className="mono peek-pos">
            {index + 1}/{items.length}
          </span>
          <button
            ref={closeBtnRef}
            className="icon-btn"
            onClick={onClose}
            aria-label="关闭预览"
            title="关闭 (Esc)"
          >
            <Icon name="x" size={15} />
          </button>
        </div>
        <div className="peek-body">
          {lines.length > 0 && (
            <div className="loc-snippet">
              <div className="loc-head">
                出处区间原文 L{item.line_start}–L{item.line_end}
              </div>
              <pre className="mono">
                {lines.map((ln, i) => `${(item.line_start ?? 1) + i}  ${ln}`).join("\n")}
              </pre>
            </div>
          )}
          {loading && <div className="muted peek-state">正在读取文档…</div>}
          {error && <div className="inline-alert danger">{error}</div>}
          {content && !loading && (
            isCode ? (
              <pre className="peek-code mono">{content.raw}</pre>
            ) : (
              <div
                className="prose"
                dangerouslySetInnerHTML={{ __html: renderMarkdown(content.body) }}
              />
            )
          )}
        </div>
      </div>
    </div>
  );
}
