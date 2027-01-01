import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { api } from "../api";
import type { ContextPack, Entry, HitCard, RecallResult } from "../types";
import { useListNav } from "../hooks/useListNav";
import { copyText } from "../utils/format";
import { pushRecentQuery, saveQueryItem, type SavedQuery } from "../utils/storage";
import { Icon } from "./Icon";
import { SearchCard } from "./SearchCard";
import type { PeekItem } from "./PeekOverlay";

type Toast = (msg: string, isError?: boolean) => void;

export function extractKeywords(q: string): string {
  const cleaned = q
    .replace(/(为什么|什么|如何|怎么|哪些|请帮我|帮我|请问|的|了|是|呢|吗)/g, " ")
    .replace(/[?？!！。，、,]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  return cleaned || q.trim();
}

const KIND_CHIPS: Array<{ value: string | null; label: string }> = [
  { value: null, label: "全部" },
  { value: "doc", label: "文档" },
  { value: "script", label: "脚本" },
  { value: "report", label: "报告" },
  { value: "log", label: "日志" },
  { value: "card", label: "知识卡" },
];

const LEVEL_LABEL: Record<string, string> = {
  full: "full 全文",
  excerpt: "excerpt 摘录",
  locator: "locator 定位",
};

export function SearchView({
  query,
  onQueryChange,
  inputRef,
  sampleTitles,
  recentQueries,
  onRecentQueriesChange,
  savedQueries,
  onSavedQueriesChange,
  onOpenHit,
  onPeek,
  onInspect,
  onCompileDone,
  onBrowseFiles,
  toast,
}: {
  query: string;
  onQueryChange: (q: string) => void;
  inputRef: RefObject<HTMLInputElement | null>;
  sampleTitles: string[];
  recentQueries: string[];
  onRecentQueriesChange: (list: string[]) => void;
  savedQueries: SavedQuery[];
  onSavedQueriesChange: (list: SavedQuery[]) => void;
  onOpenHit: (hit: HitCard) => void;
  onPeek: (items: PeekItem[], index: number) => void;
  onInspect: (entry: Entry | null) => void;
  onCompileDone: () => void;
  onBrowseFiles: () => void;
  toast: Toast;
}) {
  const [kind, setKind] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [includeSuperseded, setIncludeSuperseded] = useState(false);
  const [asOf, setAsOf] = useState("");
  const [budget, setBudget] = useState(1200);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [syntaxOpen, setSyntaxOpen] = useState(false);
  const [showReasons, setShowReasons] = useState(false);

  const [result, setResult] = useState<RecallResult | null>(null);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [activeIndex, setActiveIndex] = useState(0);
  const [refreshNonce, setRefreshNonce] = useState(0);

  const [pack, setPack] = useState<ContextPack | null>(null);
  const [compiling, setCompiling] = useState(false);
  const [showPack, setShowPack] = useState(false);

  const seqRef = useRef(0);
  const listRef = useRef<HTMLDivElement | null>(null);

  const onRecentRef = useRef(onRecentQueriesChange);
  onRecentRef.current = onRecentQueriesChange;
  const onInspectRef = useRef(onInspect);
  onInspectRef.current = onInspect;

  // 200ms 防抖 + 每次参数变化立刻递增 seq 使旧响应失效，杜绝旧结果闪回
  useEffect(() => {
    const q = query.trim();
    const seq = ++seqRef.current;
    if (!q) {
      setResult(null);
      setSearching(false);
      setError(null);
      return;
    }
    setSearching(true);
    const timer = setTimeout(() => {
      api
        .recall(q, {
          limit: 20,
          kind,
          status,
          asOf: asOf || null,
          explain: true,
          includeSuperseded,
        })
        .then((res) => {
          if (seq !== seqRef.current) return;
          setResult(res);
          setSearching(false);
          setError(null);
          setActiveIndex(0);
          onRecentRef.current(pushRecentQuery(q));
        })
        .catch((e) => {
          if (seq !== seqRef.current) return;
          setError(String(e));
          setSearching(false);
        });
    }, 200);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [query, kind, status, asOf, includeSuperseded, refreshNonce]);

  const hits = result?.hits ?? [];
  const maxScore = useMemo(() => Math.max(1e-9, ...hits.map((h) => h.score)), [hits]);

  useEffect(() => {
    const el = listRef.current?.querySelector('[data-active="true"]');
    (el as HTMLElement | null)?.scrollIntoView?.({ block: "nearest" });
  }, [activeIndex]);

  // 选中卡片对应文档同步到右侧 Inspector（防抖，失败静默）
  useEffect(() => {
    const h = hits[activeIndex];
    if (!h) return;
    let alive = true;
    const t = setTimeout(() => {
      api
        .readFile(h.file_id || h.rel_path)
        .then((c) => {
          if (alive) onInspectRef.current(c.entry);
        })
        .catch(() => undefined);
    }, 140);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [hits, activeIndex]);

  const openPeekAt = (idx: number): boolean => {
    if (hits.length === 0 || !hits[idx]) return false;
    onPeek(
      hits.map((h) => ({
        id: h.file_id || h.rel_path,
        title: h.title,
        sub: `${h.rel_path}#L${h.line_start}-L${h.line_end}`,
        kind: h.kind,
        line_start: h.line_start,
        line_end: h.line_end,
      })),
      idx,
    );
    return true;
  };

  useListNav({
    next: () => {
      if (hits.length > 0) setActiveIndex((i) => Math.min(hits.length - 1, i + 1));
    },
    prev: () => {
      if (hits.length > 0) setActiveIndex((i) => Math.max(0, i - 1));
    },
    open: () => {
      if (hits[activeIndex]) onOpenHit(hits[activeIndex]);
    },
    peek: () => openPeekAt(activeIndex),
  });

  const compileContext = async () => {
    const q = query.trim();
    if (!q) {
      toast("请先输入检索词，再组装上下文", true);
      return;
    }
    setCompiling(true);
    try {
      const p = await api.contextCompile(q, budget || 1200, 8);
      setPack(p);
      setShowPack(true);
      onCompileDone();
      toast(
        `上下文已组装：${p.tokens_used}/${p.budget} tokens，选中 ${p.items.length} 段，丢弃 ${p.dropped.length} 段`,
      );
    } catch (e) {
      toast(String(e), true);
    } finally {
      setCompiling(false);
    }
  };

  const toggleNeverInject = async (hit: HitCard, nextNever: boolean) => {
    try {
      await api.reviewRelease(hit.file_id || hit.rel_path, { neverInject: nextNever });
      toast(nextNever ? `已设为永不注入：${hit.title}` : `已取消不注入：${hit.title}`);
      setRefreshNonce((n) => n + 1);
    } catch (e) {
      toast(String(e), true);
      setRefreshNonce((n) => n + 1);
    }
  };

  const examples = useMemo(() => {
    const fromDocs = sampleTitles
      .filter(Boolean)
      .slice(0, 3)
      .map((t) => t.replace(/\s+/g, " ").slice(0, 16));
    const defaults = ["部署与回滚流程", "过期清理规则", "接口鉴权"];
    return [...fromDocs, ...defaults.filter((d) => !fromDocs.includes(d))].slice(0, 3);
  }, [sampleTitles]);

  const timing = result?.timing_us;
  const timingTitle = timing
    ? `分段耗时（微秒）：\nparse ${timing.t_parse_us}µs · bm25 ${timing.t_bm25_us}µs · routes ${timing.t_routes_us}µs · fuse ${timing.t_fuse_us}µs · rank ${timing.t_rank_us}µs · total ${timing.t_total_us}µs`
    : undefined;

  const tier = result?.confidence?.tier ?? "low";
  const tierLabel = tier === "high" ? "高置信" : tier === "medium" ? "中置信" : "低置信";

  return (
    <div className="search-view">
      <div className="search-top sticky-top">
        <div className="search-bar-row">
          <div className="search-input-wrap">
            <Icon name="search" size={15} />
            <input
              ref={inputRef}
              aria-label="全文检索输入"
              placeholder="搜索知识库：错误码 / 路径 / 函数名 / 自然语言…"
              value={query}
              onChange={(e) => onQueryChange(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.stopPropagation();
                  (e.target as HTMLInputElement).blur();
                }
              }}
            />
            {query && (
              <button className="icon-btn tiny" onClick={() => onQueryChange("")} aria-label="清空检索词">
                <Icon name="x" size={13} />
              </button>
            )}
          </div>
          <button
            className="btn primary"
            disabled={!query.trim() || searching}
            onClick={() => {
              if (query.trim()) setRefreshNonce((n) => n + 1);
            }}
          >
            {searching ? "检索中…" : "检索"}
          </button>
          <button className="btn" disabled={compiling || !query.trim()} onClick={() => void compileContext()}>
            <Icon name="columns" size={14} /> {compiling ? "组装中…" : "组装上下文"}
          </button>
          <div className="syntax-anchor">
            <button
              className={syntaxOpen ? "btn sm on-soft" : "btn sm"}
              aria-expanded={syntaxOpen}
              onClick={() => setSyntaxOpen((v) => !v)}
              title="查询语法与历史时间点说明"
            >
              ? 语法
            </button>
            {syntaxOpen && (
              <div className="syntax-pop">
                <div className="row-between">
                  <strong>查询语法提示</strong>
                  <button className="icon-btn tiny" onClick={() => setSyntaxOpen(false)} aria-label="关闭语法提示">
                    <Icon name="x" size={12} />
                  </button>
                </div>
                <ul>
                  <li>支持中文自然语言、繁简自动同查；也可直接输入错误码、路径或函数名。</li>
                  <li>错误码与标识符走 BM25 精确优先，自然语言走多路融合排序。</li>
                  <li>在「高级」里输入 <code>YYYY-MM-DD</code> 的 <code>--as-of</code> 日期，可回看历史时间点快照。</li>
                  <li><code>never_inject</code> 条目默认不注入检索结果；底部状态条会显示被隐藏的篇数。</li>
                </ul>
              </div>
            )}
          </div>
        </div>

        <div className="filter-chips">
          {KIND_CHIPS.map((k) => (
            <button
              key={k.label}
              className={kind === k.value ? "chip chip-btn on" : "chip chip-btn"}
              onClick={() => setKind(k.value)}
            >
              {k.label}
            </button>
          ))}
          <span className="chip-sep" />
          <button
            className={status === "active" ? "chip chip-btn on" : "chip chip-btn"}
            onClick={() => setStatus(status === "active" ? null : "active")}
          >
            生效
          </button>
          <button
            className={status === "draft" ? "chip chip-btn on" : "chip chip-btn"}
            onClick={() => setStatus(status === "draft" ? null : "draft")}
          >
            草稿
          </button>
          <button
            className={includeSuperseded ? "chip chip-btn on" : "chip chip-btn"}
            aria-pressed={includeSuperseded}
            onClick={() => setIncludeSuperseded((v) => !v)}
          >
            含已被替代
          </button>
          <button
            className={advancedOpen ? "chip chip-btn on" : "chip chip-btn"}
            onClick={() => setAdvancedOpen((v) => !v)}
          >
            高级过滤
          </button>
          <div className="spacer" />
          <select
            className="sel sm"
            aria-label="已保存查询"
            value=""
            onChange={(e) => {
              if (e.target.value) onQueryChange(e.target.value);
            }}
          >
            <option value="">已保存查询…</option>
            {savedQueries.map((s) => (
              <option key={s.label} value={s.query}>
                {s.label}
              </option>
            ))}
          </select>
          <button
            className="btn xs"
            disabled={!query.trim()}
            title="收藏当前查询（最多 12 条）"
            onClick={() => {
              const next = saveQueryItem(query.trim().slice(0, 24), query.trim());
              onSavedQueriesChange(next);
              toast("已收藏当前查询");
            }}
          >
            <Icon name="bookmark" size={12} /> 收藏当前查询
          </button>
        </div>

        {advancedOpen && (
          <div className="advanced-bar">
            <label className="inline-label">
              --as-of 历史日期
              <input
                type="date"
                aria-label="as_of 历史日期"
                value={asOf}
                onChange={(e) => setAsOf(e.target.value)}
              />
            </label>
            {asOf && (
              <button className="btn xs ghost" onClick={() => setAsOf("")}>
                清除日期
              </button>
            )}
            <label className="inline-label">
              上下文 token 预算
              <input
                type="number"
                min={100}
                max={32000}
                step={100}
                aria-label="上下文 token 预算"
                value={budget}
                onChange={(e) => setBudget(Math.max(100, Number(e.target.value) || 1200))}
              />
            </label>
          </div>
        )}
      </div>

      <div className="view-scroll" ref={listRef}>
        {!query.trim() ? (
          <div className="search-empty-guide">
            <div className="guide-card card">
              <div className="section-label">最近检索</div>
              <div className="chip-row">
                {recentQueries.length === 0 && <span className="muted small">还没有检索历史</span>}
                {recentQueries.map((q) => (
                  <button key={q} className="chip chip-btn" onClick={() => onQueryChange(q)}>
                    {q}
                  </button>
                ))}
              </div>
            </div>
            <div className="guide-card card">
              <div className="section-label">试试这些查询</div>
              <div className="chip-row">
                {examples.map((q) => (
                  <button key={q} className="chip chip-btn" onClick={() => onQueryChange(q)}>
                    {q}
                  </button>
                ))}
              </div>
            </div>
            <div className="kbd-hint-card">
              <span><kbd>Enter</kbd> 检索 / 打开</span>
              <span><kbd>J</kbd><kbd>K</kbd> 移动</span>
              <span><kbd>Space</kbd> 预览</span>
              <span><kbd>Enter</kbd> 打开全文</span>
            </div>
          </div>
        ) : (
          <div className="search-results-wrap">
            {pack && showPack && (
              <section className="card pack-card">
                <div className="card-head">
                  <h3>
                    上下文编译 · <span className="mono">{pack.query}</span>
                  </h3>
                  <div className="btn-row">
                    <button
                      className="btn xs primary"
                      onClick={() => {
                        void copyText(pack.text).then((ok) =>
                          toast(ok ? "已复制编译上下文到剪贴板" : "复制失败，请手动复制", !ok),
                        );
                      }}
                    >
                      <Icon name="copy" size={12} /> 复制编译上下文
                    </button>
                    <button className="icon-btn tiny" onClick={() => setShowPack(false)} aria-label="收起上下文编译卡片">
                      <Icon name="x" size={13} />
                    </button>
                  </div>
                </div>
                <div className="pack-budget-line">
                  <span className="mono">
                    {pack.tokens_used} / {pack.budget} tokens
                  </span>
                  {pack.truncated && <span className="chip tiny warn">已截断</span>}
                  <span className="muted small">预算外排除 {pack.excluded} 段</span>
                  <span className="mono muted small">
                    耗时 {((pack.timing?.t_total_us ?? 0) / 1000).toFixed(1)} ms
                  </span>
                </div>
                <div className="meter">
                  <i
                    style={{
                      width: `${Math.min(100, pack.budget > 0 ? (pack.tokens_used / pack.budget) * 100 : 0)}%`,
                    }}
                  />
                </div>
                <div className="tiny-label" style={{ marginTop: 8 }}>
                  入选片段（{pack.items.length}）
                </div>
                <div className="tbl-wrap">
                  <table className="tbl">
                    <thead>
                      <tr>
                        <th>级别</th>
                        <th>出处</th>
                        <th>行区间</th>
                        <th className="right">tokens</th>
                      </tr>
                    </thead>
                    <tbody>
                      {pack.items.map((it, i) => (
                        <tr key={`${it.rel_path}-${i}`}>
                          <td>
                            <span className={`chip tiny ${it.level === "full" ? "ok" : it.level === "locator" ? "warn" : "neutral"}`}>
                              {LEVEL_LABEL[it.level] ?? it.level}
                            </span>
                          </td>
                          <td className="mono">{it.rel_path}{it.heading_path ? ` · ${it.heading_path}` : ""}</td>
                          <td className="mono">L{it.line_start}–L{it.line_end}</td>
                          <td className="mono right">{it.tokens}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
                {pack.dropped.length > 0 && (
                  <>
                    <div className="tiny-label" style={{ marginTop: 8 }}>
                      丢弃明细（{pack.dropped.length}）· 为什么不放这段
                    </div>
                    <div className="tbl-wrap">
                      <table className="tbl">
                        <tbody>
                          {pack.dropped.map((d, i) => (
                            <tr key={`${d.rel_path}-${i}`}>
                              <td className="mono">{d.rel_path}</td>
                              <td>{d.reason}</td>
                              <td className="mono right">~{d.est_tokens} tok</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  </>
                )}
                <div className="mono tiny-muted ellipsis" style={{ marginTop: 6 }} title={pack.log_path}>
                  编译日志路径：{pack.log_path}
                </div>
              </section>
            )}

            {error && (
              <div className="inline-alert danger" role="alert" style={{ margin: "12px 16px" }}>
                <Icon name="alert" size={15} /> <span>检索失败：{error}</span>
              </div>
            )}

            {result && (
              <>
                <div className="query-status-bar">
                  <div className="qsb-left">
                    <span className={`chip ${tier === "high" ? "ok" : tier === "medium" ? "warn" : "danger"}`}>
                      <i className={`dot ${tier === "high" ? "ok" : tier === "medium" ? "warn" : "danger"}`} />
                      {tierLabel}
                    </span>
                    <span className="mono small">分数 {(result.confidence?.score ?? 0).toFixed(2)}</span>
                    <span className="mono small muted">
                      覆盖率 {Math.round((result.confidence?.coverage ?? 0) * 100)}%
                    </span>
                    <button
                      className="btn xs ghost"
                      aria-expanded={showReasons}
                      onClick={() => setShowReasons((v) => !v)}
                    >
                      判断依据 {showReasons ? "▴" : "▾"}
                    </button>
                    {result.filtered_never_inject > 0 && (
                      <span className="chip tiny neutral">
                        已隐藏 {result.filtered_never_inject} 篇「永不注入」文档
                      </span>
                    )}
                  </div>
                  <div className="qsb-right mono small muted" title={timingTitle}>
                    命中 {hits.length} 块 · {(result.timing_ms ?? 0).toFixed(1)} ms
                    {timing && (
                      <span className="timing-inline" aria-hidden="true">
                        （bm25 {timing.t_bm25_us}µs / rank {timing.t_rank_us}µs）
                      </span>
                    )}
                  </div>
                </div>

                {showReasons && (
                  <div className="reasons-box">
                    {(result.confidence?.reasons ?? []).length > 0 ? (
                      <ul>
                        {result.confidence.reasons.map((r, i) => (
                          <li key={i}>{r}</li>
                        ))}
                      </ul>
                    ) : (
                      <span className="muted small">后端未给出额外判断依据说明</span>
                    )}
                  </div>
                )}

                {(!result.found || result.abstain) && (
                  <div className="abstain-card" role="note">
                    <div className="abstain-title">
                      <Icon name="info" size={17} />
                      <strong>
                        {result.abstain && result.hits.length > 0
                          ? "检索信号较弱，系统建议谨慎引用"
                          : "未找到足够可信的内容"}
                      </strong>
                    </div>
                    <p className="abstain-note">
                      {result.note || "没有找到能支撑该问题的可信证据，系统选择不编造答案。"}
                    </p>
                    {result.tried_queries.length > 0 && (
                      <div className="tried-row">
                        <span className="muted small">已尝试查询：</span>
                        {result.tried_queries.map((tq, i) => (
                          <button key={i} className="chip tiny chip-btn mono" onClick={() => onQueryChange(tq)}>
                            {tq}
                          </button>
                        ))}
                      </div>
                    )}
                    <div className="btn-row">
                      <button
                        className="btn sm"
                        onClick={() => {
                          const kw = extractKeywords(query);
                          if (kw !== query) onQueryChange(kw);
                          else setRefreshNonce((n) => n + 1);
                        }}
                      >
                        提取关键词重试
                      </button>
                      <button className="btn sm" onClick={onBrowseFiles}>
                        浏览全部文档
                      </button>
                    </div>
                  </div>
                )}
              </>
            )}

            {hits.length > 0 && (
              <div className="search-cards" aria-live="polite">
                {hits.map((h, i) => (
                  <SearchCard
                    key={`${h.file_id}-${h.chunk_hash}-${i}`}
                    hit={h}
                    maxScore={maxScore}
                    query={result?.query ?? query}
                    active={i === activeIndex}
                    onOpen={(hit) => onOpenHit(hit)}
                    onPeek={(hit) => {
                      const idx = hits.findIndex(
                        (x) => x.file_id === hit.file_id && x.chunk_hash === hit.chunk_hash,
                      );
                      openPeekAt(idx >= 0 ? idx : activeIndex);
                    }}
                    onSelect={() => setActiveIndex(i)}
                    onTagClick={(tag) => onQueryChange(query.trim() ? `${query.trim()} ${tag}` : tag)}
                    onToggleNeverInject={(hit, next) => void toggleNeverInject(hit, next)}
                    toast={toast}
                  />
                ))}
              </div>
            )}

            {!result && searching && (
              <div className="search-loading muted small">正在检索索引…</div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
