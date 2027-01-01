import { useMemo, useState } from "react";
import type { Entry, LocalGraph, LocalGraphNode } from "../types";
import { copyText } from "../utils/format";
import { Icon } from "./Icon";
import { Empty } from "./Common";

type Toast = (msg: string, isError?: boolean) => void;

const EDGE_META: Record<string, { color: string; label: string; dashed?: boolean }> = {
  mention: { color: "#8b90a0", label: "mention 引用" },
  supersede: { color: "#c95732", label: "supersede 替代" },
  synapse: { color: "#2e7a5d", label: "synapse 共召回" },
  tag: { color: "#c9a25e", label: "tag 标签" },
  synonym: { color: "#b7b2a5", label: "synonym 同义", dashed: true },
};

export function nodeBoxWidth(label: string): number {
  return Math.min(180, Math.max(80, label.length * 12 + 24));
}

export interface PositionedNode {
  node: LocalGraphNode;
  x: number;
  y: number;
  w: number;
  label: string;
}

/** 确定性同心圆局部图布局：hop 0 圆心，hop 1 内圈 r=172，hop 2 外圈 r=224 并错开半个步长避免对齐重叠。 */
export function layoutLocalGraph(graph: LocalGraph): PositionedNode[] {
  const cx = 430;
  const cy = 260;
  const mk = (node: LocalGraphNode, x: number, y: number): PositionedNode => {
    const raw = node.label || node.title || node.rel_path || node.id;
    const w = node.group === "center" || node.hop === 0 ? Math.max(120, nodeBoxWidth(raw)) : nodeBoxWidth(raw);
    const maxChars = Math.max(4, Math.floor((w - 14) / 12));
    const label = raw.length > maxChars ? `${raw.slice(0, maxChars - 1)}…` : raw;
    return { node, x, y, w, label };
  };

  const centerNode =
    graph.nodes.find((n) => n.id === graph.center) ??
    graph.nodes.find((n) => n.hop === 0 || n.group === "center");
  const inner = graph.nodes.filter((n) => n !== centerNode && n.hop === 1);
  const outer = graph.nodes.filter((n) => n !== centerNode && n.hop === 2);
  const far = graph.nodes.filter((n) => n !== centerNode && n.hop >= 3);

  const out: PositionedNode[] = [];
  if (centerNode) out.push(mk(centerNode, cx, cy));

  inner.forEach((n, i) => {
    const a = (i / Math.max(1, inner.length)) * Math.PI * 2 - Math.PI / 2;
    out.push(mk(n, cx + Math.cos(a) * 172, cy + Math.sin(a) * 172));
  });
  outer.forEach((n, i) => {
    const a = ((i + 0.5) / Math.max(1, outer.length)) * Math.PI * 2 - Math.PI / 2;
    out.push(mk(n, cx + Math.cos(a) * 222, cy + Math.sin(a) * 222));
  });
  far.forEach((n, i) => {
    const a = ((i + 0.25) / Math.max(1, far.length)) * Math.PI * 2 - Math.PI / 2;
    out.push(mk(n, cx + Math.cos(a) * 230, cy + Math.sin(a) * 230));
  });
  return out;
}

export function GraphView({
  graph,
  loading,
  centerId,
  onCenterChange,
  hops,
  onHopsChange,
  includeSynonyms,
  onIncludeSynonyms,
  docs,
  selectedNodeId,
  onSelectNode,
  onOpenFile,
  toast,
}: {
  graph: LocalGraph | null;
  loading: boolean;
  centerId: string | null;
  onCenterChange: (id: string) => void;
  hops: number;
  onHopsChange: (h: number) => void;
  includeSynonyms: boolean;
  onIncludeSynonyms: (b: boolean) => void;
  docs: Entry[];
  selectedNodeId: string | null;
  onSelectNode: (node: LocalGraphNode | null) => void;
  onOpenFile: (idOrPath: string) => void;
  toast: Toast;
}) {
  const [hoverId, setHoverId] = useState<string | null>(null);

  const sortedDocs = useMemo(
    () => [...docs].filter((d) => d.meta.status !== "trashed").sort((a, b) => (a.title || a.rel_path).localeCompare(b.title || b.rel_path)).slice(0, 100),
    [docs],
  );

  const positioned = useMemo(() => (graph ? layoutLocalGraph(graph) : []), [graph]);
  const posMap = useMemo(() => new Map(positioned.map((p) => [p.node.id, p])), [positioned]);
  const selectedPos = selectedNodeId ? posMap.get(selectedNodeId) : undefined;

  const copyNeighborhood = async () => {
    if (!graph) return;
    const centerTitle =
      graph.nodes.find((n) => n.id === graph.center)?.title || graph.center;
    const labelOf = (id: string) => graph.nodes.find((n) => n.id === id)?.label || id;
    const lines = [
      `# 局部图谱邻域：${centerTitle}`,
      "",
      `## 节点（${graph.nodes.length}）`,
      ...graph.nodes.map((n) => `- [${n.group}${n.rel_path ? ` · ${n.rel_path}` : ""}] ${n.label || n.title}`),
      "",
      `## 边（${graph.edges.length}）`,
      ...graph.edges.map((e) => `- ${labelOf(e.src)} --${e.kind}--> ${labelOf(e.dst)}`),
    ];
    const ok = await copyText(lines.join("\n"));
    toast(ok ? "已复制邻域清单（Markdown）" : "复制失败", !ok);
  };

  return (
    <div className="panel-fill">
      <div className="sticky-top graph-controls">
        <label className="inline-label graph-center-sel">
          中心文档
          <select
            className="sel sm"
            aria-label="中心文档"
            value={centerId ?? ""}
            onChange={(e) => onCenterChange(e.target.value)}
          >
            {!centerId && <option value="">请选择一篇文档</option>}
            {centerId && !sortedDocs.some((d) => d.meta.id === centerId) && (
              <option value={centerId}>{centerId}</option>
            )}
            {sortedDocs.map((d) => (
              <option key={d.meta.id} value={d.meta.id}>
                {d.title || d.rel_path} ({d.rel_path})
              </option>
            ))}
          </select>
        </label>

        <div className="seg" aria-label="跳数">
          <button className={hops === 1 ? "on" : ""} aria-pressed={hops === 1} onClick={() => onHopsChange(1)}>
            1 跳
          </button>
          <button className={hops === 2 ? "on" : ""} aria-pressed={hops === 2} onClick={() => onHopsChange(2)}>
            2 跳
          </button>
        </div>

        <label className="check-row inline">
          <input
            type="checkbox"
            checked={includeSynonyms}
            onChange={(e) => onIncludeSynonyms(e.target.checked)}
          />
          <span>含同义标签边</span>
        </label>

        <button className="btn sm" disabled={!graph} onClick={() => void copyNeighborhood()}>
          <Icon name="copy" size={13} /> 复制邻域清单
        </button>
        <span className="mono small muted">
          显示 {graph?.stats.shown_nodes ?? positioned.length} 节点 / {graph?.stats.shown_edges ?? 0} 边 · 全库孤儿 {graph?.stats.orphan_count ?? 0}
        </span>
        {loading && <span className="chip tiny neutral">加载局部图中…</span>}
      </div>

      {selectedPos && selectedPos.node.group !== "tag" && selectedPos.node.rel_path && (
        <div className="graph-sel-bar">
          <span className="small">
            已选中：<strong>{selectedPos.node.title || selectedPos.node.label}</strong>{" "}
            <span className="mono muted">{selectedPos.node.rel_path}</span>
          </span>
          <div className="btn-row">
            {selectedPos.node.id !== graph?.center && (
              <button className="btn xs primary" onClick={() => onCenterChange(selectedPos.node.id)}>
                以此为中心
              </button>
            )}
            <button className="btn xs" onClick={() => onOpenFile(selectedPos.node.rel_path || selectedPos.node.id)}>
              打开全文
            </button>
          </div>
        </div>
      )}

      <div className="view-scroll">
        {!graph || positioned.length === 0 ? (
          <Empty
            icon="graph"
            title="选择一篇文档查看它的局部关系网"
            hint="默认只展示所选文档 1–2 跳邻域与引用、标签关系，不做全量力导抖动。可在左侧选择孤儿文档或上方下拉选择中心。"
            action={
              docs.length > 0 ? (
                <button
                  className="btn primary sm"
                  onClick={() => {
                    const first = docs.find((d) => d.meta.status === "active") ?? docs[0];
                    onCenterChange(first.meta.id);
                  }}
                >
                  以最近一篇文档为中心
                </button>
              ) : undefined
            }
          />
        ) : (
          <div className="graph-wrap-local">
            <svg viewBox="0 0 860 520" className="local-graph-svg" aria-label="局部图谱">
              <defs>
                {Object.entries(EDGE_META).map(([k, meta]) => (
                  <marker
                    key={k}
                    id={`qb-arrow-${k}`}
                    viewBox="0 0 10 10"
                    refX="8"
                    refY="5"
                    markerWidth="6"
                    markerHeight="6"
                    orient="auto-start-reverse"
                  >
                    <path d="M 0 1 L 9 5 L 0 9 z" fill={meta.color} />
                  </marker>
                ))}
              </defs>

              <circle cx={430} cy={260} r={172} fill="none" stroke="var(--line)" strokeDasharray="3 4" />
              <circle cx={430} cy={260} r={222} fill="none" stroke="var(--line)" strokeDasharray="3 4" />

              <g className="graph-edges">
                {graph.edges.map((e, i) => {
                  const s = posMap.get(e.src);
                  const t = posMap.get(e.dst);
                  if (!s || !t) return null;
                  const dx = t.x - s.x;
                  const dy = t.y - s.y;
                  const dist = Math.hypot(dx, dy) || 1;
                  const ux = dx / dist;
                  const uy = dy / dist;
                  const bound = (w: number, h: number) => {
                    const tx = Math.abs(ux) > 1e-6 ? w / Math.abs(ux) : Infinity;
                    const ty = Math.abs(uy) > 1e-6 ? h / Math.abs(uy) : Infinity;
                    return Math.min(tx, ty);
                  };
                  const sr = bound(s.w / 2 + 2, 16);
                  const tr = bound(t.w / 2 + 4, 16);
                  const x1 = s.x + ux * sr;
                  const y1 = s.y + uy * sr;
                  const x2 = t.x - ux * tr;
                  const y2 = t.y - uy * tr;

                  const meta = EDGE_META[e.kind] ?? { color: "#9a97a0", label: e.kind };
                  const incident = hoverId !== null && (e.src === hoverId || e.dst === hoverId);
                  const stroke = incident ? "#c95732" : meta.color;
                  const opacity = hoverId === null ? 0.85 : incident ? 1 : 0.12;

                  return (
                    <line
                      key={`${e.src}-${e.dst}-${e.kind}-${i}`}
                      x1={x1}
                      y1={y1}
                      x2={x2}
                      y2={y2}
                      stroke={stroke}
                      strokeWidth={incident ? 2.2 : Math.min(2, 1 + (e.weight || 1) * 0.2)}
                      strokeDasharray={meta.dashed ? "4 3" : undefined}
                      strokeOpacity={opacity}
                      markerEnd={e.kind !== "tag" && e.kind !== "synonym" ? `url(#qb-arrow-${EDGE_META[e.kind] ? e.kind : "mention"})` : undefined}
                    />
                  );
                })}
              </g>

              <g className="graph-nodes">
                {positioned.map((p) => {
                  const isCenter = p.node.group === "center" || p.node.hop === 0 || p.node.id === graph.center;
                  const isTag = p.node.group === "tag";
                  const isSel = selectedNodeId === p.node.id;
                  const dashed = !isCenter && !isTag && (p.node.status === "superseded" || p.node.status === "stale");
                  const fill = isCenter ? "var(--accent-soft)" : isTag ? "var(--paper-2)" : "var(--card)";
                  const strokeColor = isCenter || isSel ? "var(--accent)" : "var(--line-strong)";
                  const dim =
                    hoverId !== null && hoverId !== p.node.id
                      ? 0.82
                      : 1;

                  return (
                    <g
                      key={p.node.id}
                      className="graph-node"
                      opacity={dim}
                      onMouseEnter={() => setHoverId(p.node.id)}
                      onMouseLeave={() => setHoverId(null)}
                      onClick={(ev) => {
                        ev.stopPropagation();
                        onSelectNode(p.node);
                      }}
                      onDoubleClick={(ev) => {
                        ev.stopPropagation();
                        if (!isTag && p.node.rel_path) onCenterChange(p.node.id);
                      }}
                      style={{ cursor: "pointer" }}
                    >
                      <title>{`${p.node.title || p.node.label}\n${p.node.rel_path || p.node.id}\n单击选中看属性，双击设为中心`}</title>
                      <rect
                        x={p.x - p.w / 2}
                        y={p.y - 15}
                        width={p.w}
                        height={30}
                        rx={isTag ? 15 : 6}
                        fill={fill}
                        stroke={strokeColor}
                        strokeWidth={isCenter ? 2 : isSel ? 2 : 1.2}
                        strokeDasharray={dashed ? "4 3" : undefined}
                      />
                      <text
                        x={p.x}
                        y={p.y + 4}
                        textAnchor="middle"
                        fontSize={12}
                        fontWeight={isCenter ? 600 : 400}
                        fill="var(--ink)"
                      >
                        {p.label}
                      </text>
                    </g>
                  );
                })}
              </g>
            </svg>

            <div className="graph-legend-local">
              {Object.entries(EDGE_META).map(([k, m]) => (
                <span key={k} className="legend-item">
                  <i
                    className="lg-line"
                    style={{
                      background: m.dashed
                        ? "transparent"
                        : m.color,
                      borderBottom: m.dashed ? `2px dashed ${m.color}` : undefined,
                    }}
                  />
                  {m.label}
                </span>
              ))}
              <span className="muted">单击节点看右侧属性 · 双击文件节点设为中心</span>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
