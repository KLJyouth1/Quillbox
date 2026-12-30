import { useEffect, useMemo, useRef, useState } from "react";
import { api, humanBytes } from "../api";
import {
  KIND_LABEL,
  STATUS_LABEL,
  type Entry,
  type Kind,
  type LinkEdge,
  type Status,
} from "../types";

type Toast = (msg: string, isError?: boolean) => void;

const KINDS: Kind[] = ["doc", "card", "report", "script", "log"];
const STATUS_ORDER: Status[] = ["draft", "active", "stale", "archived", "superseded"];
const STATUS_COLOR: Record<string, string> = {
  draft: "#8b90a0",
  active: "#3b7d63",
  stale: "#a9761b",
  archived: "#cbc4b2",
  trashed: "#b3402f",
  superseded: "#9a86b8",
};
const GRAPH_H = 340;

function Kpi({ label, value, sub, warn }: { label: string; value: number; sub?: string; warn?: boolean }) {
  return (
    <div className="kpi">
      <div className="kpi-label">{label}</div>
      <div className={warn && value > 0 ? "kpi-value warn-text" : "kpi-value"}>{value}</div>
      {sub && <div className="kpi-sub">{sub}</div>}
    </div>
  );
}

export function Overview({
  version,
  onOpen,
  toast,
}: {
  version: number;
  onOpen: (id: string) => void;
  toast: Toast;
}) {
  const [entries, setEntries] = useState<Entry[]>([]);
  const [edges, setEdges] = useState<LinkEdge[]>([]);
  const [strayCount, setStrayCount] = useState(0);
  const [trashCount, setTrashCount] = useState(0);
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    Promise.all([api.files({}), api.links(), api.strays(), api.trashList()])
      .then(([es, ls, st, tr]) => {
        setEntries(es);
        setEdges(ls);
        setStrayCount(st.length);
        setTrashCount(tr.length);
      })
      .catch((e) => toast(String(e), true))
      .finally(() => setLoaded(true));
  }, [version, toast]);

  const stats = useMemo(() => {
    const byStatus: Record<string, number> = {};
    const byKind: Record<string, number> = {};
    let bytes = 0;
    for (const e of entries) {
      byStatus[e.meta.status] = (byStatus[e.meta.status] ?? 0) + 1;
      byKind[e.meta.kind] = (byKind[e.meta.kind] ?? 0) + 1;
      bytes += e.size;
    }
    const overdue = entries.filter(
      (e) => e.meta.status === "stale" || (e.days_left !== null && e.days_left < 0),
    ).length;
    const expiring = entries
      .filter((e) => e.days_left !== null && e.days_left <= 14)
      .sort((a, b) => (a.days_left ?? 0) - (b.days_left ?? 0))
      .slice(0, 8);
    const maxKind = Math.max(1, ...KINDS.map((k) => byKind[k] ?? 0));
    return { byStatus, byKind, bytes, overdue, expiring, maxKind };
  }, [entries]);

  const total = entries.length;

  return (
    <>
      <div className="topbar">
        <div>
          <h1>总览</h1>
          <div className="sub">
            {total} 个受管文件 · {edges.length} 条引用 · {humanBytes(stats.bytes)}
          </div>
        </div>
      </div>
      <div className="scroll">
        <div className="overview-page">
          {!loaded ? (
            <p className="muted">正在统计…</p>
          ) : (
            <>
              <div className="kpi-row">
                <Kpi label="受管文件" value={total} sub={humanBytes(stats.bytes)} />
                <Kpi label="生效" value={stats.byStatus.active ?? 0} />
                <Kpi label="超期 / 过期" value={stats.overdue} warn />
                <Kpi label="游离产物" value={strayCount} warn />
                <Kpi label="回收站" value={trashCount} />
              </div>

              <div className="ov-grid">
                <div className="card">
                  <h3>状态分布</h3>
                  {total === 0 ? (
                    <p className="muted" style={{ margin: 0 }}>
                      暂无文档
                    </p>
                  ) : (
                    <>
                      <div className="stack-bar">
                        {STATUS_ORDER.map((s) => {
                          const c = stats.byStatus[s] ?? 0;
                          return c > 0 ? (
                            <i
                              key={s}
                              style={{ width: `${(c / total) * 100}%`, background: STATUS_COLOR[s] }}
                              title={`${STATUS_LABEL[s]} ${c}`}
                            />
                          ) : null;
                        })}
                      </div>
                      <div className="legend">
                        {STATUS_ORDER.map((s) => (
                          <span key={s}>
                            <i style={{ background: STATUS_COLOR[s] }} />
                            {STATUS_LABEL[s]} {stats.byStatus[s] ?? 0}
                          </span>
                        ))}
                      </div>
                    </>
                  )}
                </div>

                <div className="card">
                  <h3>类型分布</h3>
                  {KINDS.map((k) => (
                    <div className="hbar-row" key={k}>
                      <span className="hbar-label">{KIND_LABEL[k]}</span>
                      <div className="hbar-track">
                        <i style={{ width: `${((stats.byKind[k] ?? 0) / stats.maxKind) * 100}%` }} />
                      </div>
                      <span className="hbar-val">{stats.byKind[k] ?? 0}</span>
                    </div>
                  ))}
                </div>
              </div>

              <div className="card">
                <h3>到期时间线（14 天内与已超期）</h3>
                {stats.expiring.length === 0 ? (
                  <p className="muted" style={{ margin: 0 }}>
                    没有临近到期的报告或日志。
                  </p>
                ) : (
                  stats.expiring.map((e) => (
                    <button className="ov-exp-row" key={e.meta.id} onClick={() => onOpen(e.meta.id)}>
                      <span className={`chip ${e.meta.status}`}>{STATUS_LABEL[e.meta.status]}</span>
                      <span className="ov-exp-title">{e.title}</span>
                      <span className="muted">{KIND_LABEL[e.meta.kind]}</span>
                      <span className={e.days_left !== null && e.days_left < 0 ? "warn-text" : "muted"}>
                        {e.days_left !== null && e.days_left < 0
                          ? `超期 ${-e.days_left} 天`
                          : `剩 ${e.days_left ?? 0} 天`}
                      </span>
                    </button>
                  ))
                )}
              </div>

              <div className="card">
                <h3>引用拓扑</h3>
                {edges.length === 0 ? (
                  <p className="muted" style={{ margin: 0 }}>
                    还没有文档之间的引用。在正文里写出另一篇受管文档的文件名（如 <code>接口设计规范.md</code>），再执行一次同步，就会出现连线。
                  </p>
                ) : (
                  <>
                    <GraphCanvas entries={entries} edges={edges} onOpen={onOpen} />
                    <div className="graph-legend">
                      {STATUS_ORDER.map((s) => (
                        <span key={s}>
                          <i style={{ background: STATUS_COLOR[s] }} />
                          {STATUS_LABEL[s]}
                        </span>
                      ))}
                      <span className="muted">拖动节点调整布局 · 点击节点打开文档</span>
                    </div>
                  </>
                )}
              </div>
            </>
          )}
        </div>
      </div>
    </>
  );
}

interface GNode {
  id: string;
  title: string;
  status: Status;
  degree: number;
  x: number;
  y: number;
  vx: number;
  vy: number;
  fixed: boolean;
}

function GraphCanvas({
  entries,
  edges,
  onOpen,
}: {
  entries: Entry[];
  edges: LinkEdge[];
  onOpen: (id: string) => void;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const openRef = useRef(onOpen);
  openRef.current = onOpen;
  const [width, setWidth] = useState(0);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const measure = () => setWidth(Math.max(320, el.clientWidth));
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || width === 0) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const W = width;
    const H = GRAPH_H;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(W * dpr);
    canvas.height = Math.round(H * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    // 构图：只纳入有边的节点，最多 48 个防止爆炸
    const byId = new Map(entries.map((e) => [e.meta.id, e] as const));
    const degree = new Map<string, number>();
    const pairs: { src: string; dst: string }[] = [];
    for (const e of edges) {
      if (e.src === e.dst || !byId.has(e.src) || !byId.has(e.dst)) continue;
      pairs.push(e);
      degree.set(e.src, (degree.get(e.src) ?? 0) + 1);
      degree.set(e.dst, (degree.get(e.dst) ?? 0) + 1);
    }
    const ids = [...degree.keys()].slice(0, 48);
    const idSet = new Set(ids);
    const r0 = Math.min(W, H) * 0.3;
    const nodes: GNode[] = ids.map((id, i) => {
      const e = byId.get(id)!;
      const a = (i / Math.max(1, ids.length)) * Math.PI * 2;
      return {
        id,
        title: e.title || e.rel_path,
        status: e.meta.status,
        degree: degree.get(id) ?? 0,
        x: W / 2 + Math.cos(a) * r0 + (Math.random() - 0.5) * 14,
        y: H / 2 + Math.sin(a) * r0 + (Math.random() - 0.5) * 14,
        vx: 0,
        vy: 0,
        fixed: false,
      };
    });
    const nodeMap = new Map(nodes.map((n) => [n.id, n] as const));
    const links: { a: GNode; b: GNode }[] = [];
    for (const p of pairs) {
      if (!idSet.has(p.src) || !idSet.has(p.dst)) continue;
      links.push({ a: nodeMap.get(p.src)!, b: nodeMap.get(p.dst)! });
    }

    let alpha = 1;
    let raf = 0;
    let hover: GNode | null = null;
    let drag: GNode | null = null;
    let downAt: { x: number; y: number } | null = null;
    let moved = false;

    const step = () => {
      for (let i = 0; i < nodes.length; i++) {
        for (let j = i + 1; j < nodes.length; j++) {
          const a = nodes[i];
          const b = nodes[j];
          let dx = b.x - a.x;
          let dy = b.y - a.y;
          let d2 = dx * dx + dy * dy;
          if (d2 < 1) {
            dx = Math.random() - 0.5;
            dy = Math.random() - 0.5;
            d2 = 1;
          }
          const d = Math.sqrt(d2);
          const f = 2400 / d2;
          const fx = (dx / d) * f;
          const fy = (dy / d) * f;
          a.vx -= fx;
          a.vy -= fy;
          b.vx += fx;
          b.vy += fy;
        }
      }
      for (const l of links) {
        const dx = l.b.x - l.a.x;
        const dy = l.b.y - l.a.y;
        const d = Math.sqrt(dx * dx + dy * dy) || 1;
        const k = (d - 120) * 0.02;
        const fx = (dx / d) * k;
        const fy = (dy / d) * k;
        l.a.vx += fx;
        l.a.vy += fy;
        l.b.vx -= fx;
        l.b.vy -= fy;
      }
      for (const n of nodes) {
        n.vx += (W / 2 - n.x) * 0.006;
        n.vy += (H / 2 - n.y) * 0.006;
        if (!n.fixed) {
          n.x += n.vx * alpha;
          n.y += n.vy * alpha;
        }
        n.vx *= 0.78;
        n.vy *= 0.78;
        n.x = Math.max(26, Math.min(W - 64, n.x));
        n.y = Math.max(18, Math.min(H - 18, n.y));
      }
      alpha = Math.max(0.02, alpha * 0.985);
    };

    const draw = () => {
      ctx.clearRect(0, 0, W, H);
      ctx.strokeStyle = "rgba(31,36,48,0.15)";
      ctx.lineWidth = 1;
      ctx.beginPath();
      for (const l of links) {
        ctx.moveTo(l.a.x, l.a.y);
        ctx.lineTo(l.b.x, l.b.y);
      }
      ctx.stroke();

      ctx.font = "11px -apple-system, 'Segoe UI', 'Microsoft YaHei', sans-serif";
      ctx.textBaseline = "middle";
      for (const n of nodes) {
        const r = 5 + Math.min(n.degree, 5) * 1.5;
        const isHover = hover === n || drag === n;
        ctx.beginPath();
        ctx.arc(n.x, n.y, isHover ? r + 2 : r, 0, Math.PI * 2);
        ctx.fillStyle = STATUS_COLOR[n.status] ?? "#8b90a0";
        ctx.fill();
        ctx.lineWidth = isHover ? 2 : 1.5;
        ctx.strokeStyle = isHover ? "#1f2430" : "#f7f4ec";
        ctx.stroke();

        ctx.fillStyle = isHover ? "#1f2430" : "rgba(31,36,48,0.62)";
        const label = n.title.length > 12 ? `${n.title.slice(0, 11)}…` : n.title;
        ctx.fillText(label, n.x + r + 5, n.y + 1);
      }
    };

    const loop = () => {
      step();
      draw();
      if (alpha > 0.03 || drag) {
        raf = requestAnimationFrame(loop);
      } else {
        raf = 0;
      }
    };
    const kick = () => {
      alpha = Math.max(alpha, 0.35);
      if (!raf) loop();
    };

    const pos = (ev: MouseEvent) => {
      const rect = canvas.getBoundingClientRect();
      return { x: ev.clientX - rect.left, y: ev.clientY - rect.top };
    };
    const hit = (x: number, y: number): GNode | null => {
      let best: GNode | null = null;
      let bestD = Infinity;
      for (const n of nodes) {
        const d = Math.hypot(n.x - x, n.y - y);
        if (d <= 14 + Math.min(n.degree, 5) * 1.5 && d < bestD) {
          bestD = d;
          best = n;
        }
      }
      return best;
    };

    const onDown = (ev: MouseEvent) => {
      const { x, y } = pos(ev);
      const n = hit(x, y);
      downAt = { x, y };
      moved = false;
      if (n) {
        drag = n;
        n.fixed = true;
        canvas.style.cursor = "grabbing";
      }
    };
    const onMove = (ev: MouseEvent) => {
      const { x, y } = pos(ev);
      if (downAt && Math.hypot(x - downAt.x, y - downAt.y) > 4) moved = true;
      if (drag) {
        drag.x = x;
        drag.y = y;
        drag.vx = 0;
        drag.vy = 0;
        kick();
        return;
      }
      hover = hit(x, y);
      canvas.style.cursor = hover ? "pointer" : "default";
      draw();
    };
    const onUp = () => {
      if (drag && !moved) openRef.current(drag.id);
      if (drag) drag.fixed = false;
      drag = null;
      downAt = null;
      canvas.style.cursor = hover ? "pointer" : "default";
    };
    const onLeave = () => {
      if (drag) drag.fixed = false;
      drag = null;
      hover = null;
      draw();
    };

    canvas.addEventListener("mousedown", onDown);
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    canvas.addEventListener("mouseleave", onLeave);

    loop();

    return () => {
      if (raf) cancelAnimationFrame(raf);
      canvas.removeEventListener("mousedown", onDown);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      canvas.removeEventListener("mouseleave", onLeave);
    };
  }, [entries, edges, width]);

  return (
    <div className="graph-wrap" ref={wrapRef}>
      <canvas ref={canvasRef} className="graph-canvas" />
    </div>
  );
}
