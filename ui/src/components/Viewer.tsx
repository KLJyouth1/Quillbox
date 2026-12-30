import { useEffect, useMemo, useRef, useState } from "react";
import MarkdownIt from "markdown-it";
import hljs from "highlight.js/lib/common";
import "highlight.js/styles/github.css";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { basicSetup } from "codemirror";
import { markdown } from "@codemirror/lang-markdown";
import { STATUS_LABEL, kindText, type FileContent } from "../types";

const md: MarkdownIt = new MarkdownIt({
  html: false,
  linkify: true,
  breaks: false,
  highlight: (code: string, lang: string): string => {
    if (lang && hljs.getLanguage(lang)) {
      try {
        const html = hljs.highlight(code, { language: lang, ignoreIllegals: true }).value;
        return `<pre class="hljs"><code>${html}</code></pre>`;
      } catch {
        // 语法高亮失败时退化为纯文本
      }
    }
    return `<pre class="hljs"><code>${md.utils.escapeHtml(code)}</code></pre>`;
  },
});

type LinkRule = (tokens: any[], idx: number, options: any, env: any, self: any) => string;

const defaultLinkOpen: LinkRule =
  md.renderer.rules.link_open ??
  ((tokens, idx, options, _env, self) => self.renderToken(tokens, idx, options));

md.renderer.rules.link_open = (tokens, idx, options, env, self) => {
  const href = tokens[idx].attrGet("href") ?? "";
  if (/^https?:\/\//i.test(href)) {
    tokens[idx].attrSet("target", "_blank");
    tokens[idx].attrSet("rel", "noopener noreferrer");
  }
  return defaultLinkOpen(tokens, idx, options, env, self);
};

/** 取原文正文（去掉首部 YAML frontmatter），供分栏预览实时渲染草稿。 */
function bodyOf(raw: string): string {
  const text = raw.replace(/^\uFEFF/, "");
  const m = text.match(/^---\r?\n([\s\S]*?)\r?\n---\r?\n/);
  return m ? text.slice(m[0].length) : text;
}

function resolveRel(base: string, href: string): string {
  const dir = base.includes("/") ? base.slice(0, base.lastIndexOf("/")) : "";
  const parts = (dir ? dir.split("/") : []).concat(href.split("/"));
  const out: string[] = [];
  for (const p of parts) {
    if (p === "." || p === "") continue;
    if (p === "..") out.pop();
    else out.push(p);
  }
  return out.join("/");
}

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
}: {
  content: FileContent;
  busy: boolean;
  onBack: () => void;
  onNavigate: (rel: string) => void;
  onSave: (raw: string) => Promise<void> | void;
}) {
  const [mode, setMode] = useState<Mode>("preview");
  const [draft, setDraft] = useState(content.raw);
  const [dirty, setDirty] = useState(false);

  const id = content.entry.meta.id;
  useEffect(() => {
    setDraft(content.raw);
    setDirty(false);
    setMode("preview");
  }, [id]);

  const save = async () => {
    if (!dirty || busy) return;
    await onSave(draft);
    setDirty(false);
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        void save();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const html = useMemo(() => md.render(content.body), [content.body]);
  const splitHtml = useMemo(() => md.render(bodyOf(draft)), [draft]);
  const entry = content.entry;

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
    <>
      <div className="viewer-head">
        <button className="btn ghost sm" onClick={onBack} title="返回列表 (Esc)">
          ‹ 返回
        </button>
        <div style={{ minWidth: 0 }}>
          <h1 className="viewer-title">{entry.title}</h1>
          <div className="viewer-path">{entry.rel_path}</div>
        </div>
        <span className={`chip ${entry.meta.status}`}>{STATUS_LABEL[entry.meta.status]}</span>
        <span className="chip kind">{kindText(entry.meta)}</span>
        {(mode === "edit" || mode === "split") && (
          <button className="btn accent sm" disabled={!dirty || busy} onClick={() => void save()}>
            {dirty ? "保存" : "已保存"}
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

      {mode === "preview" && (
        <div className="scroll">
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

      {mode === "source" && <div className="scroll source">{content.raw}</div>}
    </>
  );
}
