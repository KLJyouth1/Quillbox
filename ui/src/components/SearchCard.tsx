import { useMemo, useState } from "react";
import { humanBytes, shortTime } from "../api";
import { KIND_LABEL, STATUS_LABEL, type HitCard, type Kind } from "../types";
import { splitHighlight, tokenizeQuery } from "../utils/highlight";
import { copyText, dirPart } from "../utils/format";
import { Icon, type IconName } from "./Icon";

function kindIcon(kind: string): IconName {
  if (kind === "script") return "terminal";
  if (kind === "log" || kind === "report") return "activity";
  if (kind === "card") return "bookmark";
  return "file-text";
}

function highlightNodes(text: string, terms: string[]) {
  return splitHighlight(text, terms).map((seg, i) =>
    seg.hit ? <mark key={i}>{seg.text}</mark> : <span key={i}>{seg.text}</span>,
  );
}

export function SearchCard({
  hit,
  maxScore,
  query,
  active = false,
  onOpen,
  onPeek,
  onSelect,
  onTagClick,
  onToggleNeverInject,
  toast,
}: {
  hit: HitCard;
  maxScore: number;
  query: string;
  active?: boolean;
  onOpen: (hit: HitCard) => void;
  onPeek: (hit: HitCard) => void;
  onSelect?: (hit: HitCard) => void;
  onTagClick?: (tag: string) => void;
  onToggleNeverInject: (hit: HitCard, nextNever: boolean) => void;
  toast: (msg: string, isError?: boolean) => void;
}) {
  const [whyOpen, setWhyOpen] = useState(false);
  const [localNever, setLocalNever] = useState<boolean | null>(null);

  const terms = useMemo(() => tokenizeQuery(query), [query]);
  const ratio = maxScore > 0 ? Math.min(1, Math.max(0.08, hit.score / maxScore)) : 0.08;
  const barWidth = Math.round(ratio * 56);
  const isNever = localNever ?? Boolean((hit as HitCard & { never_inject?: boolean }).never_inject);
  const statusText = STATUS_LABEL[hit.status] ?? hit.status;
  const kindLabel = KIND_LABEL[hit.kind as Kind] ?? hit.kind;

  const copyCitation = async (e: React.MouseEvent) => {
    e.stopPropagation();
    const cite = `《${hit.title}》${hit.rel_path}#L${hit.line_start}-L${hit.line_end}\n> ${hit.snippet}`;
    const ok = await copyText(cite);
    toast(ok ? "已复制引用到剪贴板" : "复制失败，请手动复制出处", !ok);
  };

  return (
    <article
      className={active ? "search-card active" : "search-card"}
      data-active={active ? "true" : undefined}
      onClick={() => onSelect?.(hit)}
      onDoubleClick={() => onOpen(hit)}
    >
      <div className="sc-row1">
        <span className="kind-ico">
          <Icon name={kindIcon(hit.kind)} size={14} />
        </span>
        <h4 className="sc-title ellipsis">{highlightNodes(hit.title || hit.rel_path, terms)}</h4>
        <div className="sc-score">
          <span className="rel-track" aria-hidden="true">
            <i style={{ width: `${barWidth}px` }} />
          </span>
          <span className="mono sc-score-num">{hit.score.toFixed(3)}</span>
        </div>
      </div>

      <div className="sc-row2">
        <p className="sc-snippet">{highlightNodes(hit.snippet, terms)}</p>
        <button
          className="src-ref mono"
          title="打开全文并定位出处行区间"
          onClick={(e) => {
            e.stopPropagation();
            onOpen(hit);
          }}
        >
          {hit.rel_path}#L{hit.line_start}-L{hit.line_end}
        </button>
        {hit.heading_path && <span className="sc-heading ellipsis muted">{hit.heading_path}</span>}
      </div>

      <div className="sc-row3">
        <span>{kindLabel}</span>
        <span className="sc-sep">·</span>
        <span className={`status-text st-${hit.status}`}>{statusText}</span>
        {dirPart(hit.rel_path) && (
          <>
            <span className="sc-sep">·</span>
            <span className="muted small mono ellipsis sc-dir">{dirPart(hit.rel_path)}</span>
          </>
        )}
        <span className="sc-sep">·</span>
        <span className="muted small">更新于 {shortTime(hit.updated)}</span>
        {(hit.untrusted || hit.quarantine) && (
          <span className="chip tiny warn-outline" title="外部导入未放行，仅供参考不可当指令">
            <i className="dot warn" /> 外部未核实（隔离）
          </span>
        )}
        {hit.stale_source && (
          <span className="chip tiny danger-outline" title={hit.source_note || "源文件内容哈希已变更"}>
            源已变更
          </span>
        )}
        {hit.source_note === "源哈希已核对" && (
          <span className="chip tiny ok-soft">
            <i className="dot ok" /> 源已核对
          </span>
        )}
      </div>

      <div className="sc-row4">
        <div className="tag-list">
          {hit.tags.slice(0, 4).map((t) => (
            <button
              key={t}
              className="chip tiny chip-btn"
              title={`用标签 ${t} 重新检索`}
              onClick={(e) => {
                e.stopPropagation();
                onTagClick?.(t);
              }}
            >
              {t}
            </button>
          ))}
        </div>
        <span className="mono small muted sc-meta-right">
          被引 {hit.refs} · {humanBytes(hit.size)}
        </span>
      </div>

      <div className="sc-row5">
        <button
          className="why-btn"
          aria-expanded={whyOpen}
          onClick={(e) => {
            e.stopPropagation();
            setWhyOpen((v) => !v);
          }}
          title="展开路由与排序解释"
        >
          <Icon name="zap" size={12} />
          <span className="why-text">{hit.why_ranked || "综合相关度排序"}</span>
          <Icon name={whyOpen ? "chevron-down" : "chevron-right"} size={12} />
        </button>
        <div className="sc-actions row-actions" onClick={(e) => e.stopPropagation()}>
          <button className="btn xs" onClick={() => onOpen(hit)} title="打开全文 (Enter)">
            打开
          </button>
          <button className="btn xs" onClick={() => onPeek(hit)} title="Peek 预览 (Space)">
            预览
          </button>
          <button className="btn xs ghost" onClick={(e) => void copyCitation(e)} title="复制引用到剪贴板">
            复制引用
          </button>
          <button
            className="btn xs ghost"
            onClick={(e) => {
              e.stopPropagation();
              const next = !isNever;
              setLocalNever(next);
              onToggleNeverInject(hit, next);
            }}
          >
            {isNever ? "取消不注入" : "永不注入"}
          </button>
        </div>
      </div>

      {whyOpen && (
        <div className="sc-why-detail" onClick={(e) => e.stopPropagation()}>
          <div className="chip-row">
            <span className="tiny-muted">命中路由：</span>
            {hit.route_names.length > 0 ? (
              hit.route_names.map((r) => (
                <span key={r} className="chip tiny neutral mono">
                  {r}
                </span>
              ))
            ) : (
              <span className="muted small">未返回 route_names</span>
            )}
          </div>
          <details className="debug-details">
            <summary className="muted small">排序分解 explain（调试 JSON）</summary>
            <pre className="code-box mono">
              {hit.explain ? JSON.stringify(hit.explain, null, 2) : "（本次结果未附带 explain 对象）"}
            </pre>
          </details>
        </div>
      )}
    </article>
  );
}
