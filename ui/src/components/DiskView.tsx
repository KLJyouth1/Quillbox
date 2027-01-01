import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, humanBytes, shortTime } from "../api";
import type { DiskItem, DiskLedgerReport } from "../types";
import { computeTreemap, colorForItem } from "../utils/treemap";
import { isGlobalPath } from "../utils/format";
import { Icon } from "./Icon";
import { DiskBatchesPanel } from "./DiskBatchesPanel";

type Toast = (msg: string, isError?: boolean) => void;

const CATEGORY_LABEL: Record<string, string> = {
  cache: "缓存",
  deps: "依赖",
  build: "构建",
  toolchain: "工具链",
  temp: "临时文件",
  logs: "日志",
  quillbox_index: "Quillbox 索引",
  quillbox_cache: "Quillbox 缓存",
  quillbox_trash: "Quillbox 回收站",
  quillbox: "Quillbox 数据",
};

export function DiskView({
  tab,
  onTabChange,
  tierFilter,
  onTierFilter,
  projectRoot,
  onGoProposal,
  onRefreshStatus,
  toast,
}: {
  tab: "ledger" | "batches";
  onTabChange: (t: "ledger" | "batches") => void;
  tierFilter: string;
  onTierFilter: (t: string) => void;
  projectRoot: string;
  onGoProposal: (id: string) => void;
  onRefreshStatus: () => Promise<void> | void;
  toast: Toast;
}) {
  const [ledger, setLedger] = useState<DiskLedgerReport | null>(null);
  const [loading, setLoading] = useState(false);
  const [selectedPaths, setSelectedPaths] = useState<Set<string>>(new Set());
  const [includeGlobal, setIncludeGlobal] = useState(true);
  const [colorBy, setColorBy] = useState<"tier" | "age">("tier");
  const [highlightPath, setHighlightPath] = useState<string | null>(null);
  const [reason, setReason] = useState("");
  const [proposing, setProposing] = useState(false);
  const initRef = useRef(false);

  useEffect(() => {
    initRef.current = false;
  }, [projectRoot]);

  const loadLedger = useCallback(async () => {
    setLoading(true);
    try {
      const next = await api.diskLedger();
      setLedger(next);
      if (!initRef.current) {
        initRef.current = true;
        setSelectedPaths(
          new Set(next.items.filter((i) => i.default_selected && i.cleanable).map((i) => i.path)),
        );
      } else {
        // 重新扫描只剔除失效路径，不覆盖用户手动勾选
        setSelectedPaths((prev) => {
          const valid = new Set(next.items.filter((i) => i.cleanable).map((i) => i.path));
          return new Set([...prev].filter((p) => valid.has(p)));
        });
      }
    } catch (e) {
      toast(String(e), true);
    } finally {
      setLoading(false);
    }
  }, [toast]);

  useEffect(() => {
    void loadLedger();
  }, [loadLedger, projectRoot]);

  const filteredItems = useMemo(() => {
    if (!ledger) return [];
    return ledger.items.filter(
      (it) =>
        (tierFilter === "all" || it.tier === tierFilter) &&
        (includeGlobal || !isGlobalPath(it.path)),
    );
  }, [ledger, tierFilter, includeGlobal]);

  const tmEntries = useMemo(() => {
    const sorted = filteredItems
      .filter((i) => i.bytes > 0)
      .slice()
      .sort((a, b) => b.bytes - a.bytes);
    const top = sorted.slice(0, 28);
    const rest = sorted.slice(28);
    const items: Array<{ id: string; value: number; label: string; item: DiskItem | null; tier: string; age_days: number }> = top.map((it) => ({
      id: it.path,
      value: it.bytes,
      label: it.name || it.path,
      item: it as DiskItem | null,
      tier: it.tier,
      age_days: it.age_days,
    }));
    if (rest.length > 0) {
      items.push({
        id: "__others__",
        value: rest.reduce((s, r) => s + r.bytes, 0),
        label: `其他 ${rest.length} 项`,
        item: null,
        tier: "other",
        age_days: 0,
      });
    }
    return items;
  }, [filteredItems]);

  const rects = useMemo(() => computeTreemap(tmEntries, 800, 240), [tmEntries]);
  const byId = useMemo(() => new Map(tmEntries.map((e) => [e.id, e])), [tmEntries]);

  const cleanableFiltered = filteredItems.filter((i) => i.cleanable);
  const allChecked =
    cleanableFiltered.length > 0 && cleanableFiltered.every((i) => selectedPaths.has(i.path));

  const selectedSum = useMemo(() => {
    if (!ledger) return 0;
    return ledger.items
      .filter((i) => selectedPaths.has(i.path))
      .reduce((s, i) => s + i.bytes, 0);
  }, [ledger, selectedPaths]);

  const togglePath = (p: string) => {
    setSelectedPaths((prev) => {
      const next = new Set(prev);
      if (next.has(p)) next.delete(p);
      else next.add(p);
      return next;
    });
  };

  const submitProposal = async () => {
    if (selectedPaths.size === 0 || proposing) return;
    setProposing(true);
    try {
      const res = await api.diskProposeCleanup(
        Array.from(selectedPaths),
        0,
        reason.trim() || undefined,
      );
      toast(`已生成清理提案 ${res.proposal.id}（隔离到回收站，可恢复）`);
      await onRefreshStatus();
      onGoProposal(res.proposal.id);
    } catch (e) {
      toast(String(e), true);
    } finally {
      setProposing(false);
    }
  };

  const level = (ledger?.level ?? "").toLowerCase();
  const meterCls = level.includes("critical") ? "critical" : level.includes("warn") ? "warn" : "";

  return (
    <div className="panel-fill">
      <div className="sticky-top disk-sticky">
        <div className="disk-water">
          <div className="dw-main">
            <div className="row-gap wrap-sm">
              <strong>
                磁盘剩余 {ledger ? `${humanBytes(ledger.disk_free)} / ${humanBytes(ledger.disk_total)}（${ledger.free_pct.toFixed(1)}%）` : "读取中…"}
              </strong>
              {ledger && (
                <span className={`chip tiny ${level.includes("critical") ? "danger" : level.includes("warn") ? "warn" : "ok"}`}>
                  {level.includes("critical") ? "水位告急" : level.includes("warn") ? "水位偏紧" : "水位正常"}
                </span>
              )}
            </div>
            <div className={`meter ${meterCls}`}>
              <i style={{ width: `${Math.min(100, Math.max(1, ledger?.free_pct ?? 0))}%` }} />
            </div>
          </div>
          {ledger && (
            <div className="dw-nums small muted">
              <span>受管目录占用 <strong className="mono">{humanBytes(ledger.managed_bytes)}</strong></span>
              <span>
                真源文档 <strong className="mono">{humanBytes(ledger.docs_bytes)}</strong> vs 索引派生{" "}
                <strong className="mono">{humanBytes(ledger.index_bytes)}</strong>（比值 {ledger.index_ratio.toFixed(2)}）
              </span>
              <span>扫描于 {shortTime(ledger.generated_at).slice(5)}</span>
            </div>
          )}
          <button className="btn sm" disabled={loading} onClick={() => void loadLedger()}>
            <Icon name="refresh" size={13} /> {loading ? "扫描中…" : "重新扫描"}
          </button>
        </div>

        <div className="subtabs">
          <button className={tab === "ledger" ? "on" : ""} onClick={() => onTabChange("ledger")}>
            空间账本
          </button>
          <button className={tab === "batches" ? "on" : ""} onClick={() => onTabChange("batches")}>
            隔离批次恢复
          </button>
        </div>
      </div>

      {tab === "ledger" ? (
        <>
          <div className="view-scroll">
            <div className="page-pad subpanel-stack">
              <div className="chip-row wrap-sm">
                {[
                  ["all", "全部"],
                  ["safe", "safe 建议清理"],
                  ["confirm", "confirm 需确认"],
                  ["protected", "protected 受保护"],
                ].map(([v, label]) => (
                  <button
                    key={v}
                    className={tierFilter === v ? "chip chip-btn on" : "chip chip-btn"}
                    onClick={() => onTierFilter(v)}
                  >
                    {label}
                  </button>
                ))}
                <span className="chip-sep" />
                <button
                  className={includeGlobal ? "chip chip-btn on" : "chip chip-btn"}
                  aria-pressed={includeGlobal}
                  onClick={() => setIncludeGlobal((v) => !v)}
                  title="关闭后仅显示项目内目录（不含全局参考目录）"
                >
                  {includeGlobal ? "含全局参考目录" : "仅项目内目录"}
                </button>
                <span className="spacer" />
                <div className="seg">
                  <button className={colorBy === "tier" ? "on" : ""} onClick={() => setColorBy("tier")}>
                    按档位
                  </button>
                  <button className={colorBy === "age" ? "on" : ""} onClick={() => setColorBy("age")}>
                    按年龄
                  </button>
                </div>
              </div>

              <div className="card treemap-card">
                <svg viewBox="0 0 800 240" className="treemap-svg" role="img" aria-label="空间占用矩形树图">
                  <defs>
                    <pattern
                      id="qb-protected-hatch"
                      width="7"
                      height="7"
                      patternUnits="userSpaceOnUse"
                      patternTransform="rotate(45)"
                    >
                      <rect width="7" height="7" fill="transparent" />
                      <line x1="0" y1="0" x2="0" y2="7" stroke="#6f6a5e" strokeWidth="2" opacity="0.22" />
                    </pattern>
                  </defs>
                  {rects.map((r, i) => {
                    const entry = byId.get(r.id);
                    if (!entry) return null;
                    const isProtected = entry.tier === "protected";
                    const isHighlighted = highlightPath && highlightPath === r.id;
                    const item = entry.item;
                    const label = entry.label;
                    const showText = r.w >= 60 && r.h >= 28;
                    const shortLabel = label.length > 16 ? `${label.slice(0, 15)}…` : label;
                    return (
                      <g
                        key={r.id}
                        className="tm-node"
                        onClick={() => {
                          if (r.id === "__others__") return;
                          setHighlightPath(r.id);
                          if (item?.cleanable) togglePath(item.path);
                        }}
                        style={{ cursor: item?.cleanable ? "pointer" : "default" }}
                      >
                        <title>
                          {item
                            ? `${item.path} (${item.abs_path})\n档位：${item.tier}\n大小：${humanBytes(item.bytes)}\n闲置：${item.age_days.toFixed(0)} 天\n理由：${item.reason}`
                            : "其他合并目录块"}
                        </title>
                        <rect
                          x={r.x}
                          y={r.y}
                          width={r.w}
                          height={r.h}
                          rx={4}
                          fill={entry.tier === "other" ? "#d8d2c4" : colorForItem(entry, colorBy)}
                          fillOpacity={isProtected ? 0.48 : 0.92}
                          stroke={isHighlighted ? "#1f2430" : "#f6f3eb"}
                          strokeWidth={isHighlighted ? 3 : 2}
                        />
                        {isProtected && r.w > 4 && r.h > 4 && (
                          <rect
                            x={r.x}
                            y={r.y}
                            width={r.w}
                            height={r.h}
                            rx={4}
                            fill="url(#qb-protected-hatch)"
                            pointerEvents="none"
                          />
                        )}
                        {showText && (
                          <g clipPath={`url(#tm-clip-${i})`} pointerEvents="none">
                            <clipPath id={`tm-clip-${i}`}>
                              <rect x={r.x + 4} y={r.y + 4} width={Math.max(0, r.w - 8)} height={Math.max(0, r.h - 8)} />
                            </clipPath>
                            <text x={r.x + 8} y={r.y + 19} fontSize={11.5} fontWeight={600} fill="#fdfcf9">
                              {shortLabel}
                            </text>
                            {r.h >= 44 && (
                              <text x={r.x + 8} y={r.y + 35} fontSize={10.5} fill="#fdfcf9" opacity={0.9}>
                                {humanBytes(entry.value)}
                              </text>
                            )}
                          </g>
                        )}
                      </g>
                    );
                  })}
                  {rects.length === 0 && (
                    <text x={400} y={120} textAnchor="middle" fontSize={13} fill="#868c9c">
                      当前过滤下没有非零占用的目录
                    </text>
                  )}
                </svg>

                <div className="tm-legend small muted">
                  <span><i className="lg-dot" style={{ background: colorBy === "age" ? "#5b8fb9" : "#3c8c6e" }} /> {colorBy === "age" ? "≤7 天近期" : "safe 建议清理"}</span>
                  <span><i className="lg-dot" style={{ background: colorBy === "age" ? "#c9a25e" : "#c28d2b" }} /> {colorBy === "age" ? "30–90 天" : "confirm 需确认"}</span>
                  <span><i className="lg-dot" style={{ background: colorBy === "age" ? "#a8523d" : "#bdb6a8" }} /> {colorBy === "age" ? ">180 天陈积" : "protected 受保护（斜纹仅展示）"}</span>
                  <span>点击色块切换勾选（仅可清理项）或高亮查看详情</span>
                </div>

                {highlightPath && (
                  <div className="tm-highlight-info mono small">
                    当前高亮：{highlightPath}
                    {ledger?.items.find((i) => i.path === highlightPath)?.reason
                      ? ` · ${ledger.items.find((i) => i.path === highlightPath)!.reason}`
                      : ""}
                  </div>
                )}

                {ledger && ledger.notes.length > 0 && (
                  <details className="hash-details" style={{ marginTop: 6 }}>
                    <summary className="muted small">账本口径说明（{ledger.notes.length} 条）</summary>
                    <ul className="plain-list small muted">
                      {ledger.notes.map((n, i) => (
                        <li key={i}>{n}</li>
                      ))}
                    </ul>
                  </details>
                )}
              </div>

              <div className="card tbl-card">
                <div className="tbl-wrap disk-tbl-wrap">
                  <table className="tbl disk-table">
                    <thead>
                      <tr>
                        <th style={{ width: 32 }}>
                          <input
                            type="checkbox"
                            aria-label="全选可清理目录"
                            checked={allChecked}
                            onChange={() => {
                              if (allChecked) {
                                setSelectedPaths((prev) => {
                                  const next = new Set(prev);
                                  for (const i of cleanableFiltered) next.delete(i.path);
                                  return next;
                                });
                              } else {
                                setSelectedPaths((prev) => {
                                  const next = new Set(prev);
                                  for (const i of cleanableFiltered) next.add(i.path);
                                  return next;
                                });
                              }
                            }}
                          />
                        </th>
                        <th>目录 / 路径</th>
                        <th>档位</th>
                        <th>类别</th>
                        <th className="right">占用</th>
                        <th>闲置</th>
                        <th>状态与保护理由</th>
                      </tr>
                    </thead>
                    <tbody>
                      {filteredItems.map((it) => (
                        <tr
                          key={it.path}
                          className={highlightPath === it.path ? "row-selected-bg" : ""}
                          onClick={() => setHighlightPath(it.path)}
                        >
                          <td onClick={(e) => e.stopPropagation()}>
                            <input
                              type="checkbox"
                              aria-label={`选择 ${it.name || it.path}`}
                              checked={selectedPaths.has(it.path)}
                              disabled={!it.cleanable}
                              onChange={() => togglePath(it.path)}
                            />
                          </td>
                          <td>
                            <div className="strong">{it.name || it.path}</div>
                            <div className="mono tiny-muted" title={it.abs_path}>{it.path}</div>
                          </td>
                          <td>
                            {it.tier === "safe" ? (
                              <span className="chip tiny ok">safe 建议清理</span>
                            ) : it.tier === "confirm" ? (
                              <span className="chip tiny warn">confirm 需确认</span>
                            ) : (
                              <span className="chip tiny neutral">protected 仅展示保护</span>
                            )}
                          </td>
                          <td className="small">{CATEGORY_LABEL[it.category] ?? it.category}</td>
                          <td className="mono right">
                            {it.scan_capped && <span className="muted" title="扫描达上限估算">~</span>}
                            {humanBytes(it.bytes)}
                          </td>
                          <td className="mono">{it.age_days.toFixed(0)} 天</td>
                          <td>
                            {it.active && <span className="chip tiny warn" style={{ marginRight: 4 }}>活跃写入保护</span>}
                            <span className="small muted">{it.reason}</span>
                          </td>
                        </tr>
                      ))}
                      {filteredItems.length === 0 && (
                        <tr>
                          <td colSpan={7} className="muted" style={{ textAlign: "center", padding: 18 }}>
                            {loading ? "正在扫描目录…" : "当前过滤条件下没有目录"}
                          </td>
                        </tr>
                      )}
                    </tbody>
                  </table>
                </div>
              </div>
            </div>
          </div>

          <div className="view-footer-bar">
            <span>
              已选 <strong>{selectedPaths.size}</strong> 个目录 · 预计隔离{" "}
              <strong className="mono">{humanBytes(selectedSum)}</strong>
            </span>
            <span className="muted small">（以后端预演为准）</span>
            <input
              className="reason-input"
              aria-label="清理理由"
              placeholder="清理理由（选填）"
              value={reason}
              onChange={(e) => setReason(e.target.value)}
            />
            <button
              className="btn primary sm"
              disabled={selectedPaths.size === 0 || proposing}
              onClick={() => void submitProposal()}
            >
              {proposing ? "登记中…" : "登记隔离清理提案"}
            </button>
          </div>
        </>
      ) : (
        <div className="view-scroll">
          <div className="page-pad">
            <DiskBatchesPanel
              toast={toast}
              onRestored={async () => {
                await loadLedger();
                await onRefreshStatus();
              }}
            />
          </div>
        </div>
      )}
    </div>
  );
}
