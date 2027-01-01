import { useState, type ReactNode } from "react";
import type { LocalGraph, Mode, Proposal, ProjectInfo, StatusOverview } from "../types";
import type { ProposalDesk } from "../hooks/useProposalDesk";
import { proposalKindShort, riskForProposal } from "../utils/proposals";
import { ageShort } from "../utils/format";
import { Icon } from "./Icon";
import type { SavedQuery } from "../utils/storage";

export interface FilesFilterState {
  status: string | null;
  expiredOnly: boolean;
  subView: "files" | "strays" | "trash";
}

export function ProposalQueueSidebar({ desk }: { desk: ProposalDesk }) {
  const [snoozedOpen, setSnoozedOpen] = useState(true);
  const [decidedOpen, setDecidedOpen] = useState(true);

  const renderRow = (p: Proposal) => {
    const active = desk.selectedId === p.id;
    const multi = desk.selectedIds.has(p.id);
    const r = riskForProposal(p);
    return (
      <div
        key={p.id}
        className={`prop-row${active ? " active" : ""}${multi ? " multi" : ""}`}
        data-active={active ? "true" : undefined}
        onClick={() => desk.setSelectedId(p.id)}
        role="button"
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            desk.setSelectedId(p.id);
          }
        }}
        title={`${p.id} · 按 X 多选 · Space 勾选已核对`}
      >
        <div className="prop-row-top">
          <i className={`risk-dot ${r}`} title={r === "high" ? "高风险" : r === "medium" ? "中风险" : "低风险"} />
          <span className="prop-kind">{proposalKindShort(p.kind)}</span>
          <span className="prop-reason">{p.reason || "（未填写理由）"}</span>
        </div>
        <div className="prop-row-meta">
          <span className="mono">{p.id}</span>
          <span className="spacer" />
          {multi && <span className="mini-tag accent">已选</span>}
          <span>{ageShort(p.created_at)}</span>
        </div>
      </div>
    );
  };

  const totalQueue = desk.queuePending.length + desk.sessionDecided.size;
  const pct = totalQueue > 0 ? Math.round((desk.sessionDecided.size / totalQueue) * 100) : 0;

  return (
    <div className="ctx-props">
      <div className="ctx-scroll">
        <div className="ctx-section">
          <div className="section-label row-between">
            <span>待审 {desk.queuePending.length}</span>
            <span className="hint-mono">J/K</span>
          </div>
          {desk.queuePending.length === 0 ? (
            <div className="ctx-empty">没有待审提案</div>
          ) : (
            desk.queuePending.map(renderRow)
          )}
        </div>

        <div className="ctx-section">
          <button className="section-label row-between clickable" onClick={() => setSnoozedOpen((v) => !v)}>
            <span>
              <Icon name={snoozedOpen ? "chevron-down" : "chevron-right"} size={12} /> 已搁置{" "}
              {desk.snoozedPending.length}
            </span>
            <span className="hint-mono">H</span>
          </button>
          {snoozedOpen &&
            (desk.snoozedPending.length === 0 ? (
              <div className="ctx-empty">无搁置提案</div>
            ) : (
              desk.snoozedPending.map((p) => (
                <div key={p.id}>
                  {renderRow(p)}
                  <div className="snooze-until">至 {p.id && desk.snoozed[p.id] ? desk.snoozed[p.id].replace("T", " ").slice(5, 16) : "—"}</div>
                </div>
              ))
            ))}
        </div>

        <div className="ctx-section">
          <button className="section-label row-between clickable" onClick={() => setDecidedOpen((v) => !v)}>
            <span>
              <Icon name={decidedOpen ? "chevron-down" : "chevron-right"} size={12} /> 最近已裁决{" "}
              {desk.decidedList.length}
            </span>
          </button>
          {decidedOpen &&
            (desk.decidedList.length === 0 ? (
              <div className="ctx-empty">暂无裁决记录</div>
            ) : (
              desk.decidedList.map((p) => (
                <div
                  key={p.id}
                  className={`prop-row decided${desk.selectedId === p.id ? " active" : ""}`}
                  data-active={desk.selectedId === p.id ? "true" : undefined}
                  role="button"
                  tabIndex={0}
                  onClick={() => desk.setSelectedId(p.id)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") desk.setSelectedId(p.id);
                  }}
                >
                  <div className="prop-row-top">
                    <span className="prop-kind">{proposalKindShort(p.kind)}</span>
                    <span className="prop-reason">{p.reason || p.id}</span>
                    <span className={p.status === "approved" ? "chip tiny ok" : "chip tiny neutral"}>
                      {p.status === "approved" ? "已批准" : "已拒绝"}
                    </span>
                  </div>
                </div>
              ))
            ))}
        </div>
      </div>

      <div className="ctx-foot">
        <div className="row-between small">
          <span>
            已审 {desk.sessionDecided.size} / 待审队列 {desk.queuePending.length}
          </span>
          <span className="mono muted">{pct}%</span>
        </div>
        <div className="progress-thin">
          <i style={{ width: `${pct}%` }} />
        </div>
        <div className="row-between tiny-muted">
          <span>本次已裁决 {desk.sessionDecided.size} 条</span>
          <span>
            {desk.selectedIds.size > 0 ? `已选 ${desk.selectedIds.size}` : "X 多选"}
          </span>
        </div>
      </div>
    </div>
  );
}

export interface ContextSidebarProps {
  mode: Mode;
  width: number;
  onResizeStart: (e: React.PointerEvent<HTMLDivElement>) => void;
  project: ProjectInfo;
  overview: StatusOverview | null;
  statusCounts: Record<string, number>;
  expiredCount: number;
  strayCount: number;
  trashCount: number;
  reviewR: number;

  filesFilter?: FilesFilterState;
  onFilesFilter?: (f: FilesFilterState) => void;

  desk?: ProposalDesk | null;

  doctorSubTab?: string;
  onDoctorSubTab?: (t: "checks" | "review" | "rules" | "hooks") => void;
  doctorSeverity?: string;
  onDoctorSeverity?: (s: string) => void;
  doctorCounts?: { all: number; error: number; warn: number; ok: number; info: number };

  diskTier?: string;
  onDiskTier?: (t: string) => void;

  timelineLanes?: Array<{ id: string; label: string; count: number }>;
  timelineActions?: Array<{ action: string; count: number }>;
  timelineLane?: string | null;
  onTimelineLane?: (l: string | null) => void;
  timelineAction?: string | null;
  onTimelineAction?: (a: string | null) => void;

  graphOrphans?: LocalGraph["orphan_files"];
  graphOrphanCount?: number;
  graphRecentDocs?: Array<{ id: string; title: string; rel_path: string }>;
  graphCenterId?: string | null;
  onGraphCenter?: (id: string) => void;
  onArchiveOrphan?: (id: string) => void;

  recentQueries?: string[];
  savedQueries?: SavedQuery[];
  onRunQuery?: (q: string) => void;
  onRemoveSavedQuery?: (label: string) => void;

  onSwitchMode?: (m: Mode) => void;
  onGoStrays?: () => void;
  onGoReview?: () => void;
}

export function ContextSidebar(props: ContextSidebarProps) {
  const {
    mode,
    width,
    onResizeStart,
    project,
    statusCounts,
    expiredCount,
    strayCount,
    trashCount,
    reviewR,
  } = props;

  const totalDocs = Object.values(statusCounts).reduce((a, b) => a + b, 0);

  const navBtn = (active: boolean, label: string, onClick: () => void, count?: number, extra?: ReactNode) => (
    <button className={active ? "ctx-nav active" : "ctx-nav"} onClick={onClick}>
      <span className="ctx-nav-label">{label}</span>
      {extra}
      {count !== undefined && <span className="ctx-nav-count">{count}</span>}
    </button>
  );

  let body: ReactNode = null;

  if (mode === "approvals" && props.desk) {
    body = <ProposalQueueSidebar desk={props.desk} />;
  } else if (mode === "files" && props.filesFilter && props.onFilesFilter) {
    const f = props.filesFilter;
    const setFiles = (status: string | null, expiredOnly = false) =>
      props.onFilesFilter!({ status, expiredOnly, subView: "files" });
    body = (
      <div className="ctx-scroll">
        <div className="ctx-section">
          <div className="section-label">状态</div>
          {navBtn(f.subView === "files" && !f.status && !f.expiredOnly, "全部", () => setFiles(null), totalDocs)}
          {navBtn(f.subView === "files" && f.status === "draft" && !f.expiredOnly, "草稿", () => setFiles("draft"), statusCounts.draft ?? 0)}
          {navBtn(f.subView === "files" && f.status === "active" && !f.expiredOnly, "生效", () => setFiles("active"), statusCounts.active ?? 0)}
          {navBtn(f.subView === "files" && f.expiredOnly, "已过期", () => setFiles(null, true), expiredCount)}
          {navBtn(f.subView === "files" && f.status === "archived" && !f.expiredOnly, "已归档", () => setFiles("archived"), statusCounts.archived ?? 0)}
          {navBtn(f.subView === "files" && f.status === "superseded" && !f.expiredOnly, "已替代", () => setFiles("superseded"), statusCounts.superseded ?? 0)}
        </div>
        <div className="ctx-section">
          <div className="section-label">收容</div>
          {navBtn(f.subView === "strays", "游离产物", () => props.onFilesFilter!({ ...f, subView: "strays" }), strayCount)}
          {navBtn(f.subView === "trash", "回收站", () => props.onFilesFilter!({ ...f, subView: "trash" }), trashCount)}
        </div>
        <div className="ctx-foot">
          <div className="tiny-muted">项目：{project.name}</div>
          <div className="mono tiny-muted ellipsis" title={project.root}>{project.root}</div>
        </div>
      </div>
    );
  } else if (mode === "today") {
    body = (
      <div className="ctx-scroll">
        <div className="ctx-section">
          <div className="section-label">治理收件箱</div>
          {props.onSwitchMode && navBtn(false, "待审提案（去审批）", () => props.onSwitchMode!("approvals"))}
          {props.onGoReview && navBtn(false, "待复核与隔离", () => props.onGoReview!(), reviewR)}
          {props.onGoStrays && navBtn(false, "游离产物（去收编）", () => props.onGoStrays!(), strayCount)}
        </div>
        <div className="ctx-section">
          <div className="section-label">审 · 找 · 清 · 追溯</div>
          <div className="ctx-note">
            这里只汇总等你拍板的事项。Agent 写的提案、外部导入、过期文档在确认前都不会擅自生效或删除。
          </div>
        </div>
      </div>
    );
  } else if (mode === "search") {
    const saved = props.savedQueries ?? [];
    const recent = props.recentQueries ?? [];
    body = (
      <div className="ctx-scroll">
        <div className="ctx-section">
          <div className="section-label">已保存查询 {saved.length}</div>
          {saved.length === 0 && <div className="ctx-empty">点检索框下方「收藏当前查询」保存</div>}
          {saved.map((s) => (
            <div className="ctx-item-row" key={s.label}>
              <button className="ctx-nav" onClick={() => props.onRunQuery?.(s.query)} title={s.query}>
                <span className="ctx-nav-label ellipsis">{s.label}</span>
              </button>
              <button
                className="icon-btn tiny"
                title="删除已保存查询"
                aria-label={`删除查询 ${s.label}`}
                onClick={() => props.onRemoveSavedQuery?.(s.label)}
              >
                <Icon name="x" size={12} />
              </button>
            </div>
          ))}
        </div>
        <div className="ctx-section">
          <div className="section-label">最近检索</div>
          {recent.length === 0 && <div className="ctx-empty">暂无检索记录</div>}
          {recent.map((q) => (
            <button key={q} className="ctx-nav" onClick={() => props.onRunQuery?.(q)} title={q}>
              <Icon name="clock" size={12} />
              <span className="ctx-nav-label ellipsis mono">{q}</span>
            </button>
          ))}
        </div>
      </div>
    );
  } else if (mode === "doctor") {
    const c = props.doctorCounts ?? { all: 0, error: 0, warn: 0, ok: 0, info: 0 };
    const sev = props.doctorSeverity ?? "all";
    body = (
      <div className="ctx-scroll">
        <div className="ctx-section">
          <div className="section-label">工作台</div>
          {props.onDoctorSubTab &&
            navBtn(props.doctorSubTab === "checks", "体检报告", () => props.onDoctorSubTab!("checks"), c.error + c.warn > 0 ? c.error + c.warn : undefined)}
          {props.onDoctorSubTab &&
            navBtn(props.doctorSubTab === "review", "待复核队列", () => props.onDoctorSubTab!("review"), reviewR)}
          {props.onDoctorSubTab &&
            navBtn(props.doctorSubTab === "rules", "规则加载矩阵", () => props.onDoctorSubTab!("rules"))}
          {props.onDoctorSubTab &&
            navBtn(props.doctorSubTab === "hooks", "Hook 审计与试跑", () => props.onDoctorSubTab!("hooks"))}
        </div>
        <div className="ctx-section">
          <div className="section-label">严重度过滤（体检报告）</div>
          {props.onDoctorSeverity && navBtn(props.doctorSubTab === "checks" && sev === "all", "全部检查", () => { props.onDoctorSubTab?.("checks"); props.onDoctorSeverity!("all"); }, c.all)}
          {props.onDoctorSeverity && navBtn(props.doctorSubTab === "checks" && sev === "error", "异常 error", () => { props.onDoctorSubTab?.("checks"); props.onDoctorSeverity!("error"); }, c.error)}
          {props.onDoctorSeverity && navBtn(props.doctorSubTab === "checks" && sev === "warn", "警告 warn", () => { props.onDoctorSubTab?.("checks"); props.onDoctorSeverity!("warn"); }, c.warn)}
          {props.onDoctorSeverity && navBtn(props.doctorSubTab === "checks" && sev === "ok", "通过 ok", () => { props.onDoctorSubTab?.("checks"); props.onDoctorSeverity!("ok"); }, c.ok)}
          {props.onDoctorSeverity && navBtn(props.doctorSubTab === "checks" && sev === "info", "提示 info", () => { props.onDoctorSubTab?.("checks"); props.onDoctorSeverity!("info"); }, c.info)}
        </div>
      </div>
    );
  } else if (mode === "disk") {
    const tier = props.diskTier ?? "all";
    body = (
      <div className="ctx-scroll">
        <div className="ctx-section">
          <div className="section-label">空间账本档位</div>
          {props.onDiskTier && navBtn(tier === "all", "全部目录", () => props.onDiskTier!("all"))}
          {props.onDiskTier && navBtn(tier === "safe", "safe 建议清理", () => props.onDiskTier!("safe"))}
          {props.onDiskTier && navBtn(tier === "confirm", "confirm 需确认", () => props.onDiskTier!("confirm"))}
          {props.onDiskTier && navBtn(tier === "protected", "protected 受保护", () => props.onDiskTier!("protected"))}
        </div>
        <div className="ctx-section">
          <div className="ctx-note">
            清理不会直接删除目录：批准后只做同盘 rename 移入 <code>.quillbox/trash/env-*</code> 隔离区，可随时一键恢复。
          </div>
        </div>
      </div>
    );
  } else if (mode === "timeline") {
    const lanes = props.timelineLanes ?? [];
    const actions = (props.timelineActions ?? []).slice(0, 12);
    body = (
      <div className="ctx-scroll">
        <div className="ctx-section">
          <div className="section-label">泳道（lane）</div>
          {navBtn(!props.timelineLane, "全部泳道", () => props.onTimelineLane?.(null))}
          {lanes.map((l) =>
            navBtn(props.timelineLane === l.id, l.label || l.id, () =>
              props.onTimelineLane?.(props.timelineLane === l.id ? null : l.id), l.count),
          )}
        </div>
        <div className="ctx-section">
          <div className="section-label">动作类型</div>
          {actions.map((a) =>
            navBtn(props.timelineAction === a.action, a.action, () =>
              props.onTimelineAction?.(props.timelineAction === a.action ? null : a.action), a.count),
          )}
        </div>
      </div>
    );
  } else if (mode === "graph") {
    const orphans = props.graphOrphans ?? [];
    const recent = props.graphRecentDocs ?? [];
    body = (
      <div className="ctx-scroll">
        <div className="ctx-section">
          <div className="section-label">快速选中心文档</div>
          {recent.slice(0, 12).map((d) =>
            navBtn(props.graphCenterId === d.id, d.title || d.rel_path, () => props.onGraphCenter?.(d.id)),
          )}
        </div>
        <div className="ctx-section">
          <div className="section-label">孤儿文档 {props.graphOrphanCount ?? orphans.length}</div>
          {orphans.length === 0 && <div className="ctx-empty">当前图谱视野内没有孤儿文档</div>}
          {orphans.slice(0, 40).map((o) => (
            <div key={o.id} className="orphan-row">
              <div className="orphan-title ellipsis" title={o.rel_path}>{o.title || o.rel_path}</div>
              <div className="btn-row">
                <button className="btn xs" onClick={() => props.onGraphCenter?.(o.id)}>中心</button>
                <button className="btn xs ghost" onClick={() => props.onArchiveOrphan?.(o.id)}>归档</button>
              </div>
            </div>
          ))}
        </div>
      </div>
    );
  } else {
    body = (
      <div className="ctx-scroll">
        <div className="ctx-section">
          <div className="section-label">设置导航</div>
          <a className="ctx-nav" href="#settings-mcp">MCP 工具与 Schema 账本</a>
          <a className="ctx-nav" href="#settings-privacy">隐私与出境边界</a>
          <a className="ctx-nav" href="#settings-appearance">外观与键盘</a>
        </div>
      </div>
    );
  }

  return (
    <aside className="context-sidebar" style={{ width }} aria-label="上下文侧栏">
      {body}
      <div
        className="ctx-resizer"
        onPointerDown={onResizeStart}
        title="拖动调整侧栏宽度"
        role="separator"
        aria-orientation="vertical"
        aria-label="调整侧栏宽度"
      />
    </aside>
  );
}
