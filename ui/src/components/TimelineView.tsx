import { useMemo, useState } from "react";
import { api, shortTime } from "../api";
import { STATUS_LABEL, type TimelineResult } from "../types";
import { useListNav } from "../hooks/useListNav";
import { Icon } from "./Icon";
import { Empty } from "./Common";

type Toast = (msg: string, isError?: boolean) => void;

export function dotColorForAction(action: string): string {
  const a = action.toLowerCase();
  if (a.includes("propose") || a.includes("pending")) return "#c95732";
  if (a.includes("approv")) return "#2e7a5d";
  if (a.includes("reject") || a.includes("trash") || a.includes("purge") || a.includes("delete")) return "#b3402f";
  if (a.includes("write") || a.includes("adopt") || a.includes("edit") || a.includes("create")) return "#1f2430";
  return "#868c9c";
}

export function TimelineView({
  data,
  loading,
  laneFilter,
  onLaneFilter,
  actionFilter,
  onActionFilter,
  onOpenFileByPath,
  onRefresh,
  toast,
}: {
  data: TimelineResult | null;
  loading: boolean;
  laneFilter: string | null;
  onLaneFilter: (l: string | null) => void;
  actionFilter: string | null;
  onActionFilter: (a: string | null) => void;
  onOpenFileByPath: (rel: string) => Promise<boolean>;
  onRefresh: () => Promise<void> | void;
  toast: Toast;
}) {
  const [subTab, setSubTab] = useState<"events" | "dormant">("events");
  const [activeIdx, setActiveIdx] = useState(0);
  const [busyId, setBusyId] = useState<string | null>(null);

  const groups = useMemo(() => {
    const out: Array<{ date: string; items: NonNullable<TimelineResult["events"]> }> = [];
    for (const e of data?.events ?? []) {
      const date = (e.at || "").slice(0, 10) || "未知日期";
      const last = out[out.length - 1];
      if (last && last.date === date) last.items.push(e);
      else out.push({ date, items: [e] });
    }
    return out;
  }, [data?.events]);

  const flatEvents = data?.events ?? [];
  const dormant = data?.dormant ?? [];

  useListNav({
    next: () => {
      const len = subTab === "events" ? flatEvents.length : dormant.length;
      if (len > 0) setActiveIdx((i) => Math.min(len - 1, i + 1));
    },
    prev: () => setActiveIdx((i) => Math.max(0, i - 1)),
    open: () => {
      if (subTab === "events" && flatEvents[activeIdx]?.rel_path) {
        void onOpenFileByPath(flatEvents[activeIdx].rel_path);
      } else if (subTab === "dormant" && dormant[activeIdx]) {
        void onOpenFileByPath(dormant[activeIdx].rel_path);
      }
    },
    peek: () => false,
  });

  const archiveDormant = async (d: TimelineResult["dormant"][number]) => {
    if (busyId) return;
    setBusyId(d.id);
    try {
      await api.setStatus(d.id, "archived");
      toast(`已归档沉睡文档：${d.title}`);
      await onRefresh();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusyId(null);
    }
  };

  const laneLabel = (id: string) => data?.lanes.find((l) => l.id === id)?.label ?? id;
  let seenIdx = -1;

  return (
    <div className="panel-fill">
      <div className="sticky-top timeline-toolbar">
        <div className="seg">
          <button className={subTab === "events" ? "on" : ""} onClick={() => setSubTab("events")}>
            事件流
          </button>
          <button className={subTab === "dormant" ? "on" : ""} onClick={() => setSubTab("dormant")}>
            沉睡文档 ({data ? dormant.length : 0})
          </button>
        </div>
        <div className="chip-row grow">
          {laneFilter && (
            <button className="chip chip-btn on" onClick={() => onLaneFilter(null)} title="点击移除泳道过滤">
              泳道：{laneLabel(laneFilter)} <Icon name="x" size={11} />
            </button>
          )}
          {actionFilter && (
            <button className="chip chip-btn on" onClick={() => onActionFilter(null)} title="点击移除动作过滤">
              动作：{actionFilter} <Icon name="x" size={11} />
            </button>
          )}
          {(laneFilter || actionFilter) && (
            <button
              className="btn xs ghost"
              onClick={() => {
                onLaneFilter(null);
                onActionFilter(null);
              }}
            >
              清除过滤
            </button>
          )}
        </div>
        <span className="mono small muted">
          {subTab === "events" ? `${flatEvents.length} 条事件` : `>30 天未更新 ${dormant.length} 篇`}
        </span>
      </div>

      <div className="view-scroll">
        {subTab === "events" ? (
          <div className="page-pad tl-page">
            {loading && !data ? (
              <div className="muted small">正在读取审计时间线…</div>
            ) : flatEvents.length === 0 ? (
              <Empty icon="clock" title="没有匹配的事件" hint="可清除泳道 / 动作过滤查看全部治理与文档事件。" />
            ) : (
              groups.map((g) => (
                <div className="tl-day-group" key={g.date}>
                  <div className="tl-date mono">{g.date}</div>
                  <div className="tl-list">
                    {g.items.map((e) => {
                      seenIdx++;
                      const idx = flatEvents.indexOf(e);
                      const dotColor = dotColorForAction(e.action);
                      return (
                        <div
                          key={`${e.at}-${e.file_id}-${seenIdx}`}
                          className={`tl-item${idx === activeIdx ? " active" : ""}`}
                          data-active={idx === activeIdx ? "true" : undefined}
                        >
                          <i className="tl-dot" style={{ background: dotColor }} />
                          <div className="tl-card">
                            <div className="tl-meta">
                              <span className="mono small muted">{shortTime(e.at)}</span>
                              <span className="chip tiny neutral mono">{e.action}</span>
                              {e.lane_label && <span className="tiny-muted">{e.lane_label}</span>}
                            </div>
                            <div className="tl-title-row">
                              {e.rel_path ? (
                                <button
                                  className="link-btn strong"
                                  onClick={() => void onOpenFileByPath(e.rel_path)}
                                  title={`打开 ${e.rel_path}（若已删除会提示）`}
                                >
                                  {e.title || e.rel_path}
                                </button>
                              ) : (
                                <strong>{e.title || e.file_id || "系统事件"}</strong>
                              )}
                            </div>
                            {e.detail && <div className="small muted tl-detail">{e.detail}</div>}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </div>
              ))
            )}
          </div>
        ) : (
          <div className="page-pad">
            {dormant.length === 0 ? (
              <Empty icon="check-circle" title="没有沉睡文档" hint="超过 30 天未更新且未归档的受管文档会在这里显形。" />
            ) : (
              <div className="card tbl-card">
                <table className="tbl">
                  <thead>
                    <tr>
                      <th>标题 / 路径</th>
                      <th>未更新</th>
                      <th>被引</th>
                      <th>状态</th>
                      <th className="right">治理动作</th>
                    </tr>
                  </thead>
                  <tbody>
                    {dormant.map((d, i) => (
                      <tr key={d.id} data-active={i === activeIdx ? "true" : undefined} className={i === activeIdx ? "row-selected-bg" : ""}>
                        <td>
                          <div className="strong">{d.title || d.rel_path}</div>
                          <div className="mono tiny-muted">{d.rel_path}</div>
                        </td>
                        <td><span className="chip tiny warn">{d.days_idle} 天未更新</span></td>
                        <td className="mono">{d.refs}</td>
                        <td><span className={`chip tiny ${d.status}`}>{STATUS_LABEL[d.status] ?? d.status}</span></td>
                        <td className="right">
                          <div className="btn-row" style={{ justifyContent: "flex-end" }}>
                            <button className="btn xs" onClick={() => void onOpenFileByPath(d.rel_path)}>打开</button>
                            <button className="btn xs" disabled={busyId === d.id} onClick={() => void archiveDormant(d)}>归档</button>
                          </div>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
