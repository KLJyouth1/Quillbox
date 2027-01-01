import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import type { Mode, Proposal } from "../types";
import { proposalKindLabel, proposalKindShort } from "../utils/proposals";
import { getRecentQueries } from "../utils/storage";
import { Icon } from "./Icon";

export type PaletteAction =
  | { type: "mode"; mode: Mode }
  | { type: "cmd"; id: string }
  | { type: "doc"; id: string }
  | { type: "proposal"; id: string }
  | { type: "searchQuery"; query: string };

export interface PaletteItem {
  key: string;
  group: string;
  label: string;
  hint?: string;
  mono?: string;
  keywords?: string;
  action: PaletteAction;
}

export function filterPaletteItems(items: PaletteItem[], query: string): PaletteItem[] {
  const q = query.trim().toLowerCase();
  if (!q) return items;
  const tokens = q.split(/\s+/).filter(Boolean);
  return items.filter((it) => {
    const hay = `${it.label} ${it.mono ?? ""} ${it.keywords ?? ""}`.toLowerCase();
    return tokens.every((t) => hay.includes(t));
  });
}

function buildStaticItems(pendingProposals: Proposal[]): PaletteItem[] {
  const jump: Array<[Mode, string, string, string]> = [
    ["today", "今日", "G H", "jinri today inbox 收件箱 首页"],
    ["approvals", "审批", "G A", "shenpi approve 审批 批准 提案"],
    ["search", "检索", "G S", "jiansuo search recall 搜索 检索 全文"],
    ["files", "文档库", "G F", "wendang files docs 文档 文件 列表"],
    ["doctor", "Doctor 体检", "G D", "doctor tijian 体检 健康 检查 规则 hook"],
    ["disk", "磁盘账本", "G L", "cipan disk space 磁盘 空间 清理 账本"],
    ["timeline", "时间线", "G T", "shijian timeline events 时间线 历史 事件"],
    ["graph", "局部图谱", "G G", "tupu graph local 图谱 关系 引用"],
    ["settings", "设置", "G P", "shezhi settings mcp 设置 配置 token"],
  ];
  const items: PaletteItem[] = jump.map(([mode, label, hint, kw]) => ({
    key: `mode-${mode}`,
    group: "跳转",
    label,
    hint,
    keywords: kw,
    action: { type: "mode", mode },
  }));

  const cmds: Array<[string, string, string, string?]> = [
    ["sync", "同步索引", "tongbu sync reindex 同步 索引 刷新", "reindex"],
    ["doctor", "运行 Doctor 体检", "doctor tijian run 运行体检 体检", "只读"],
    ["density", "切换界面密度（紧凑 / 舒适）", "midu density compact comfort 密度 紧凑 舒适"],
    ["openProject", "打开 / 初始化项目…", "open project init 打开 项目 初始化"],
    ["shortcuts", "显示快捷键帮助", "help shortcuts keyboard 帮助 快捷键 ?"],
  ];
  for (const [id, label, kw, hint] of cmds) {
    items.push({
      key: `cmd-${id}`,
      group: "动作",
      label,
      hint,
      keywords: kw,
      action: { type: "cmd", id },
    });
  }

  for (const p of pendingProposals.slice(0, 3)) {
    items.push({
      key: `pend-${p.id}`,
      group: "提案",
      label: `${proposalKindShort(p.kind)}：${p.reason || p.id}`,
      mono: p.id,
      keywords: `${p.kind} ${proposalKindLabel(p.kind)} pending`,
      action: { type: "proposal", id: p.id },
    });
  }

  return items;
}

export function CommandPalette({
  open,
  onClose,
  onExecute,
  proposals,
}: {
  open: boolean;
  onClose: () => void;
  onExecute: (action: PaletteAction) => void;
  proposals: Proposal[];
}) {
  const [query, setQuery] = useState("");
  const [activeIdx, setActiveIdx] = useState(0);
  const [docHits, setDocHits] = useState<Array<{ id: string; title: string; rel_path: string }>>([]);
  const [docLoading, setDocLoading] = useState(false);
  const [recent, setRecent] = useState<string[]>([]);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const prevFocusRef = useRef<HTMLElement | null>(null);
  const seqRef = useRef(0);

  useEffect(() => {
    if (!open) return;
    prevFocusRef.current = document.activeElement as HTMLElement | null;
    setQuery("");
    setActiveIdx(0);
    setDocHits([]);
    setRecent(getRecentQueries().slice(0, 4));
    const id = requestAnimationFrame(() => inputRef.current?.focus());
    return () => {
      cancelAnimationFrame(id);
      const prev = prevFocusRef.current;
      requestAnimationFrame(() => prev?.focus?.());
    };
  }, [open]);

  // 非空查询时异步拉取 Tantivy 文档命中（150ms 防抖 + seq 防竞态）
  useEffect(() => {
    if (!open) return;
    const q = query.trim();
    if (!q) {
      seqRef.current++;
      setDocHits([]);
      setDocLoading(false);
      return;
    }
    const seq = ++seqRef.current;
    setDocLoading(true);
    const t = setTimeout(() => {
      api
        .recall(q, { limit: 5 })
        .then((res) => {
          if (seq !== seqRef.current) return;
          setDocHits(
            (res.hits ?? []).map((h) => ({
              id: h.file_id || h.rel_path,
              title: h.title,
              rel_path: h.rel_path,
            })),
          );
          setDocLoading(false);
        })
        .catch(() => {
          if (seq !== seqRef.current) return;
          setDocHits([]);
          setDocLoading(false);
        });
    }, 150);
    return () => clearTimeout(t);
  }, [query, open]);

  const visible = useMemo(() => {
    const q = query.trim();
    const pending = proposals.filter((p) => p.status === "pending");
    const staticAll = buildStaticItems(pending);

    const recentItems: PaletteItem[] = q
      ? []
      : recent.map((r, i) => ({
          key: `recent-${i}`,
          group: "最近",
          label: r,
          mono: "最近检索",
          action: { type: "searchQuery", query: r } as PaletteAction,
        }));

    const matchedStatic = filterPaletteItems(
      staticAll.filter((it) => it.group !== "提案"),
      q,
    );
    const pendingProposals = proposals.filter((p) => p.status === "pending");

    let proposalItems: PaletteItem[] = [];
    if (q) {
      const lq = q.toLowerCase();
      proposalItems = proposals
        .filter((p) => {
          const hay =
            `${p.id} ${p.reason} ${p.kind} ${proposalKindShort(p.kind)} ${proposalKindLabel(p.kind)}`.toLowerCase();
          return hay.includes(lq);
        })
        .slice(0, 6)
        .map((p) => ({
          key: `prop-${p.id}`,
          group: "提案",
          label: `${proposalKindShort(p.kind)}：${p.reason || p.id}`,
          mono: `${p.id} · ${p.status}`,
          action: { type: "proposal", id: p.id } as PaletteAction,
        }));
    } else {
      void pending;
      void pendingProposals;
      proposalItems = staticAll.filter((it) => it.group === "提案");
    }

    const docItems: PaletteItem[] = docHits.map((h) => ({
      key: `doc-${h.id}`,
      group: "文档",
      label: h.title || h.rel_path,
      mono: h.rel_path,
      action: { type: "doc", id: h.id } as PaletteAction,
    }));

    if (!q) {
      return [...recentItems, ...matchedStatic, ...proposalItems];
    }
    return [...matchedStatic, ...docItems, ...proposalItems];
  }, [query, proposals, docHits, recent]);

  useEffect(() => {
    if (activeIdx >= visible.length) setActiveIdx(0);
  }, [visible.length, activeIdx]);

  useEffect(() => {
    const el = listRef.current?.querySelector(`[data-idx="${activeIdx}"]`);
    (el as HTMLElement | null)?.scrollIntoView?.({ block: "nearest" });
  }, [activeIdx, visible.length]);

  if (!open) return null;

  const execute = (item: PaletteItem) => {
    onClose();
    onExecute(item.action);
  };

  const groups: string[] = query.trim()
    ? ["跳转", "动作", "文档", "提案"]
    : ["最近", "跳转", "动作", "提案"];

  return (
    <div
      className="palette-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="palette" role="dialog" aria-label="命令面板">
        <div className="palette-input-row">
          <Icon name="search" size={16} />
          <input
            ref={inputRef}
            role="combobox"
            aria-expanded="true"
            aria-controls="qb-cmd-list"
            aria-activedescendant={visible[activeIdx] ? `qb-opt-${activeIdx}` : undefined}
            aria-label="搜索命令或文档"
            placeholder="输入命令、视图名、提案号，或直接检索文档…"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIdx(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                e.stopPropagation();
                if (visible.length > 0) setActiveIdx((i) => (i + 1) % visible.length);
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                e.stopPropagation();
                if (visible.length > 0) setActiveIdx((i) => (i - 1 + visible.length) % visible.length);
              } else if (e.key === "Enter") {
                e.preventDefault();
                e.stopPropagation();
                const item = visible[activeIdx] ?? visible[0];
                if (item) execute(item);
              } else if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                onClose();
              }
            }}
          />
          {docLoading && <span className="palette-loading">检索中…</span>}
          <kbd>Esc</kbd>
        </div>

        <div className="palette-list" role="listbox" id="qb-cmd-list" ref={listRef}>
          {groups.map((g) => {
            const rows = visible
              .map((it, idx) => ({ it, idx }))
              .filter(({ it }) => it.group === g);
            if (rows.length === 0) {
              return g === "文档" && docLoading && query.trim() ? (
                <div key={g}>
                  <div className="palette-group">文档</div>
                  <div className="palette-hint-row">正在检索文档…</div>
                </div>
              ) : null;
            }
            return (
              <div key={g}>
                <div className="palette-group">{g}</div>
                {rows.map(({ it, idx }) => {
                  const active = idx === activeIdx;
                  return (
                    <div
                      key={it.key}
                      id={`qb-opt-${idx}`}
                      role="option"
                      aria-selected={active}
                      data-idx={idx}
                      className={active ? "palette-item active" : "palette-item"}
                      onMouseDown={(e) => e.preventDefault()}
                      onMouseEnter={() => setActiveIdx(idx)}
                      onClick={() => execute(it)}
                    >
                      <Icon
                        name={
                          it.group === "文档"
                            ? "file-text"
                            : it.group === "提案"
                              ? "triage"
                              : it.group === "动作"
                                ? "zap"
                                : it.group === "最近"
                                  ? "clock"
                                  : "chevron-right"
                        }
                        size={14}
                      />
                      <span className="palette-label ellipsis">{it.label}</span>
                      {it.mono && <span className="palette-mono mono ellipsis">{it.mono}</span>}
                      {it.hint && <kbd>{it.hint}</kbd>}
                    </div>
                  );
                })}
              </div>
            );
          })}

          {visible.length === 0 && !docLoading && (
            <div className="palette-empty">
              <div>没有匹配的命令</div>
              {query.trim() && (
                <button
                  className="btn sm primary"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    const q = query.trim();
                    onClose();
                    onExecute({ type: "searchQuery", query: q });
                  }}
                >
                  去检索页搜索 “{query.trim()}”
                </button>
              )}
            </div>
          )}
        </div>

        <div className="palette-foot">
          <span>↑↓ 选择 · Enter 打开 · Esc 关闭</span>
          <span className="muted">支持拼音 / 英文关键词（如 approve、doctor、disk）</span>
        </div>
      </div>
    </div>
  );
}
