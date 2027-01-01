import type { Mode } from "../types";
import { Icon, type IconName } from "./Icon";

export interface ModeItem {
  mode: Mode;
  label: string;
  icon: IconName;
  chord: string;
  tip: string;
}

export const TOP_MODE_ITEMS: ModeItem[] = [
  { mode: "today", label: "今日", icon: "inbox", chord: "G H", tip: "今日 (G H)" },
  { mode: "approvals", label: "审批", icon: "triage", chord: "G A", tip: "审批 (G A)" },
  { mode: "search", label: "检索", icon: "search", chord: "G S", tip: "检索 (G S)" },
  { mode: "files", label: "文档", icon: "files", chord: "G F", tip: "文档 (G F)" },
  { mode: "doctor", label: "Doctor", icon: "activity", chord: "G D", tip: "Doctor (G D)" },
  { mode: "disk", label: "磁盘账本", icon: "hard-drive", chord: "G L", tip: "磁盘账本 (G L)" },
  { mode: "timeline", label: "时间线", icon: "clock", chord: "G T", tip: "时间线 (G T)" },
];

export const BOTTOM_MODE_ITEMS: ModeItem[] = [
  { mode: "graph", label: "局部图谱", icon: "graph", chord: "G G", tip: "局部图谱 (G G)" },
  { mode: "settings", label: "设置", icon: "settings", chord: "G P", tip: "设置 (G P)" },
];

export function ActivityBar({
  mode,
  onSelect,
  todayBadge,
  pendingCount,
  doctorErrors,
}: {
  mode: Mode;
  onSelect: (mode: Mode) => void;
  todayBadge: number;
  pendingCount: number;
  /** null 表示本次会话尚未跑过 Doctor */
  doctorErrors: number | null;
}) {
  const renderBtn = (item: ModeItem) => {
    const active = mode === item.mode;
    return (
      <button
        key={item.mode}
        className={active ? "ab-btn active" : "ab-btn"}
        title={item.tip}
        aria-label={item.tip}
        aria-current={active ? "page" : undefined}
        onClick={() => onSelect(item.mode)}
      >
        <Icon name={item.icon} size={19} />
        <span className="ab-label">{item.label}</span>
        {item.mode === "today" && todayBadge > 0 && (
          <span className="ab-badge neutral">{todayBadge > 99 ? "99+" : todayBadge}</span>
        )}
        {item.mode === "approvals" && pendingCount > 0 && (
          <span className="ab-badge warn">{pendingCount > 99 ? "99+" : pendingCount}</span>
        )}
        {item.mode === "doctor" && doctorErrors !== null && doctorErrors > 0 && (
          <span className="ab-dot danger" />
        )}
      </button>
    );
  };

  return (
    <nav className="activitybar" aria-label="主导航">
      <div className="ab-group">{TOP_MODE_ITEMS.map(renderBtn)}</div>
      <div className="ab-group ab-bottom">{BOTTOM_MODE_ITEMS.map(renderBtn)}</div>
    </nav>
  );
}
