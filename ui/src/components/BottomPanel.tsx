import { useEffect, useState } from "react";
import { api, shortTime } from "../api";
import type { CompileLogEntry, EventItem } from "../types";
import { Icon } from "./Icon";

export function BottomPanel({
  open,
  tab,
  onTabChange,
  onClose,
  refreshKey,
}: {
  open: boolean;
  tab: "compile" | "audit";
  onTabChange: (t: "compile" | "audit") => void;
  onClose: () => void;
  refreshKey: number;
}) {
  const [logs, setLogs] = useState<CompileLogEntry[]>([]);
  const [events, setEvents] = useState<EventItem[]>([]);
  const [expanded, setExpanded] = useState<number | null>(null);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!open) return;
    let alive = true;
    setLoading(true);
    if (tab === "compile") {
      api
        .compileLogs(30)
        .then((r) => {
          if (!alive) return;
          setLogs((r.logs ?? []) as CompileLogEntry[]);
          setLoading(false);
        })
        .catch(() => {
          if (alive) setLoading(false);
        });
    } else {
      api
        .events(null, 50)
        .then((es) => {
          if (!alive) return;
          setEvents(es);
          setLoading(false);
        })
        .catch(() => {
          if (alive) setLoading(false);
        });
    }
    return () => {
      alive = false;
    };
  }, [open, tab, refreshKey]);

  if (!open) return null;

  return (
    <section className="bottom-panel" aria-label="底部面板">
      <div className="bp-head">
        <div className="bp-tabs">
          <button className={tab === "compile" ? "on" : ""} onClick={() => onTabChange("compile")}>
            编译记录
          </button>
          <button className={tab === "audit" ? "on" : ""} onClick={() => onTabChange("audit")}>
            审计日志
          </button>
        </div>
        <span className="bp-hint">上下文组装预算与取舍可审计 · 每条都有编译日志落盘</span>
        <button className="btn xs ghost" onClick={onClose}>
          <Icon name="chevron-down" size={12} /> 收起
        </button>
      </div>
      <div className="bp-body">
        {loading && <div className="bp-empty">正在读取…</div>}
        {!loading && tab === "compile" && logs.length === 0 && (
          <div className="bp-empty">还没有上下文编译记录。在「检索」页点击「组装上下文」后会出现在这里。</div>
        )}
        {!loading &&
          tab === "compile" &&
          logs.map((l, i) => {
            const sel = l.selected ?? [];
            const drop = l.dropped ?? [];
            const totalUs = l.timing_us?.t_total_us ?? 0;
            const isOpen = expanded === i;
            return (
              <div className="bp-row-wrap" key={`${l.ts ?? i}-${i}`}>
                <button className="bp-row" onClick={() => setExpanded(isOpen ? null : i)}>
                  <Icon name={isOpen ? "chevron-down" : "chevron-right"} size={12} />
                  <span className="mono muted bp-time">{shortTime(l.ts ?? "").slice(5) || "—"}</span>
                  <span className="bp-query ellipsis">{l.query ?? "（空查询）"}</span>
                  <span className="mono bp-budget">
                    {l.tokens_used ?? 0}/{l.budget ?? 0} tok
                  </span>
                  <span className="bp-count">选中 {sel.length} / 丢弃 {drop.length}</span>
                  <span className="mono muted">{(totalUs / 1000).toFixed(1)} ms</span>
                </button>
                {isOpen && (
                  <div className="bp-detail">
                    <div>
                      <div className="tiny-label">选中片段（{sel.length}）</div>
                      {sel.map((s, j) => (
                        <div className="mono bp-subrow" key={j}>
                          {s.rel_path ?? "—"} · L{s.line_start ?? "?"}–L{s.line_end ?? "?"} ·{" "}
                          {s.level ?? "full"} · {s.tokens ?? 0} tok
                        </div>
                      ))}
                    </div>
                    <div>
                      <div className="tiny-label">丢弃片段（{drop.length}）</div>
                      {drop.map((d, j) => (
                        <div className="mono bp-subrow" key={j}>
                          {d.rel_path ?? "—"} · {d.reason ?? "超预算"} · ~{d.est_tokens ?? 0} tok
                        </div>
                      ))}
                    </div>
                  </div>
                )}
              </div>
            );
          })}
        {!loading && tab === "audit" && events.length === 0 && (
          <div className="bp-empty">暂无审计事件</div>
        )}
        {!loading &&
          tab === "audit" &&
          events.map((e, i) => (
            <div className="bp-row audit-row" key={`${e.at}-${i}`}>
              <span className="mono muted bp-time">{shortTime(e.at).slice(5)}</span>
              <span className="chip tiny neutral">{e.action}</span>
              <span className="mono bp-fileid ellipsis">{e.file_id}</span>
              <span className="bp-detail-text ellipsis">{e.detail}</span>
            </div>
          ))}
      </div>
    </section>
  );
}
