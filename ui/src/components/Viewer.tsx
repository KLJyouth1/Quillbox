import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { basicSetup } from "codemirror";
import { markdown } from "@codemirror/lang-markdown";
import { STATUS_LABEL, kindText, type FileContent } from "../types";
import { bodyOf, renderMarkdown, resolveRel } from "../utils/markdown";
import { Icon } from "./Icon";

type Mode = "preview" | "split" | "edit" | "source";

function Editor({
  value,
  onChange,
}: {
  value: string;
  onChange: (next: string) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const cb = useRef(onChange);
  cb.current = onChange;

  useEffect(() => {
    if (!host.current) return;
    const view = new EditorView({
      state: EditorState.create({
        doc: value,
        extensions: [
          basicSetup,
          markdown(),
          EditorView.lineWrapping,
          EditorView.updateListener.of((u) => {
            if (u.docChanged) cb.current(view.state.doc.toString());
          }),
        ],
      }),
      parent: host.current,
    });
    return () => view.destroy();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return <div className="editor-host" ref={host} />;
}

export function Viewer({
  content,
  busy,
  onBack,
  onNavigate,
  onSave,
  highlightLines,
  onHighlightClear,
  registerSave,
  backLabel,
}: {
  content: FileContent;
  busy: boolean;
  onBack: () => void;
  onNavigate: (rel: string) => void;
  onSave: (raw: string) => Promise<void> | void;
  highlightLines?: { start: number; end: number } | null;
  onHighlightClear?: () => void;
  registerSave?: (fn: (() => void) | null) => void;
  backLabel?: string;
}) {
  const [mode, setMode] = useState<Mode>("preview");
  const [draft, setDraft] = useState(content.raw);
  const [dirty, setDirty] = useState(false);
  const [locDismissed, setLocDismissed] = useState(false);

  const id = content.entry.meta.id;
  useEffect(() => {
    setDraft(content.raw);
    setDirty(false);
    setMode("preview");
    setLocDismissed(false);
  }, [id, content.raw]);

  useEffect(() => {
    setLocDismissed(false);
  }, [highlightLines?.start, highlightLines?.end]);

  const saveRef = useRef<() => Promise<void>>(async () => undefined);
  saveRef.current = async () => {
    if (!dirty || busy) return;
    await onSave(draft);
    setDirty(false);
  };

  const stableSave = useCallback(() => {
    void saveRef.current();
  }, []);

  useEffect(() => {
    if (registerSave) {
      registerSave(stableSave);
      return () => registerSave(null);
    }
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        stableSave();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [registerSave, stableSave]);

  const html = useMemo(() => renderMarkdown(content.body), [content.body]);
  const splitHtml = useMemo(() => renderMarkdown(bodyOf(draft)), [draft]);
  const entry = content.entry;

  const locLines = useMemo(() => {
    if (!highlightLines || locDismissed) return [];
    const all = content.raw.split(/\r?\n/);
    const start = Math.max(1, highlightLines.start);
    const end = Math.max(start, highlightLines.end);
    return all.slice(start - 1, end).map((text, i) => ({ no: start + i, text }));
  }, [content.raw, highlightLines, locDismissed]);

  const onProseClick = (e: React.MouseEvent) => {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    const href = a.getAttribute("href") ?? "";
    if (/^[a-z][a-z0-9+.-]*:/i.test(href)) return;
    e.preventDefault();
    const [path] = href.split("#");
    if (!path) return;
    onNavigate(resolveRel(entry.rel_path, decodeURIComponent(path)));
  };

  return (
    <div className="viewer-shell">
      <div className="viewer-head">
        <button className="btn ghost sm" onClick={onBack} title="返回列表 (Esc)">
          <Icon name="chevron-left" size={14} /> {backLabel ?? "返回列表"}
        </button>
        <div className="viewer-title-block">
          <h1 className="viewer-title">
            {entry.title}
            {dirty && <span className="dirty-dot" title="有未保存修改"> •</span>}
          </h1>
          <div className="viewer-path">{entry.rel_path}</div>
        </div>
        <span className={`chip ${entry.meta.status}`}>{STATUS_LABEL[entry.meta.status] ?? entry.meta.status}</span>
        <span className="chip kind">{kindText(entry.meta)}</span>
        {(mode === "edit" || mode === "split") && (
          <button className="btn accent sm" disabled={!dirty || busy} onClick={() => void saveRef.current()}>
            {dirty ? "保存 •" : "已保存"}
          </button>
        )}
        <div className="tabs">
          <button className={mode === "preview" ? "on" : ""} onClick={() => setMode("preview")}>
            预览
          </button>
          <button className={mode === "split" ? "on" : ""} onClick={() => setMode("split")}>
            分栏
          </button>
          <button className={mode === "edit" ? "on" : ""} onClick={() => setMode("edit")}>
            编辑
          </button>
          <button className={mode === "source" ? "on" : ""} onClick={() => setMode("source")}>
            原文
          </button>
        </div>
      </div>

      {locLines.length > 0 && highlightLines && (
        <div className="loc-banner">
          <div className="loc-banner-head">
            <Icon name="pin" size={13} />
            <strong>定位：L{highlightLines.start}–L{highlightLines.end}</strong>
            <span className="muted small">检索命中出处原文区间</span>
            <span className="spacer" />
            <button
              className="btn xs ghost"
              onClick={() => {
                setLocDismissed(true);
                onHighlightClear?.();
              }}
            >
              关闭定位
            </button>
          </div>
          <pre className="mono loc-banner-lines">
            {locLines.map((l) => `${String(l.no).padStart(4, " ")}  ${l.text}`).join("\n")}
          </pre>
        </div>
      )}

      {mode === "preview" && (
        <div className="scroll viewer-scroll">
          <div className="prose" onClick={onProseClick} dangerouslySetInnerHTML={{ __html: html }} />
        </div>
      )}

      {mode === "split" && (
        <div className="split">
          <Editor
            value={draft}
            onChange={(next) => {
              setDraft(next);
              setDirty(true);
            }}
          />
          <div className="scroll">
            <div
              className="prose split-prose"
              onClick={onProseClick}
              dangerouslySetInnerHTML={{ __html: splitHtml }}
            />
          </div>
        </div>
      )}

      {mode === "edit" && (
        <Editor
          value={draft}
          onChange={(next) => {
            setDraft(next);
            setDirty(true);
          }}
        />
      )}

      {mode === "source" && (
        <div className="scroll">
          <div className="source">{content.raw}</div>
        </div>
      )}
    </div>
  );
}
