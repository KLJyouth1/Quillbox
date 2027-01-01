import { useCallback, useEffect, useRef, useState } from "react";
import { api, shortTime } from "../api";
import type {
  DoctorCheck,
  DoctorReport,
  ReviewItem,
  ReviewQueue,
  SchemaLedger,
} from "../types";
import { runDoctorAction, doctorCategoryLabel } from "../utils/doctorActions";
import { copyText } from "../utils/format";
import { Icon } from "./Icon";
import { RulesMatrixPanel, HooksPanel } from "./DoctorSubPanels";

type Toast = (msg: string, isError?: boolean) => void;
export type DoctorSubTab = "checks" | "review" | "rules" | "hooks";

const SCOPES: Array<{ value: string; label: string }> = [
  { value: "all", label: "全部" },
  { value: "index", label: "索引" },
  { value: "rules", label: "规则" },
  { value: "hooks", label: "Hook" },
  { value: "mcp", label: "MCP" },
  { value: "privacy", label: "安全隐私" },
  { value: "disk", label: "磁盘" },
];

const FLAG_LABEL: Record<string, string> = {
  quarantine: "外部隔离",
  stale_source: "源已变更",
  expired: "已过期",
  long_draft: "长期草稿",
  never_inject: "永不注入",
};

export function DoctorView({
  report,
  onReportChange,
  subTab,
  onSubTabChange,
  severityFilter,
  onSeverityFilterChange,
  focusCheckId,
  scope,
  onScopeChange,
  doctorBusy,
  onRunDoctor,
  reviewRBadge,
  onRefreshStatus,
  onOpenFileByPath,
  onGoFilesFilter,
  onGoProposal,
  toast,
}: {
  report: DoctorReport | null;
  onReportChange: (r: DoctorReport) => void;
  subTab: DoctorSubTab;
  onSubTabChange: (t: DoctorSubTab) => void;
  severityFilter: string;
  onSeverityFilterChange: (s: string) => void;
  focusCheckId?: string | null;
  scope: string;
  onScopeChange: (s: string) => void;
  doctorBusy: boolean;
  onRunDoctor: (scope?: string) => Promise<DoctorReport | null>;
  reviewRBadge: number;
  onRefreshStatus: () => Promise<void> | void;
  onOpenFileByPath: (rel: string) => Promise<boolean>;
  onGoFilesFilter: (f: { status?: string | null; expiredOnly?: boolean; query?: string }) => void;
  onGoProposal: (id: string) => void;
  toast: Toast;
}) {
  const [mcpOpen, setMcpOpen] = useState(false);
  const [expandedChecks, setExpandedChecks] = useState<Set<string>>(new Set());
  const [actionBusyId, setActionBusyId] = useState<string | null>(null);

  const [reviewFilter, setReviewFilter] = useState<string | null>(null);
  const [reviewQueue, setReviewQueue] = useState<ReviewQueue | null>(null);
  const [reviewLoading, setReviewLoading] = useState(false);
  const [reviewActionId, setReviewActionId] = useState<string | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);

  const loadReview = useCallback(async (filter: string | null) => {
    setReviewLoading(true);
    try {
      const q = await api.reviewQueue(filter);
      setReviewQueue(q);
    } catch (e) {
      toast(String(e), true);
    } finally {
      setReviewLoading(false);
    }
  }, [toast]);

  useEffect(() => {
    if (subTab === "review") void loadReview(reviewFilter);
  }, [subTab, reviewFilter, loadReview]);

  useEffect(() => {
    if (!focusCheckId || !report || subTab !== "checks") return;
    const target = report.checks.find((c) => c.id === focusCheckId);
    if (!target) return;
    setExpandedChecks((prev) => new Set(prev).add(target.id));
    if (severityFilter !== "all" && target.severity !== severityFilter) {
      onSeverityFilterChange("all");
    }
    const t = setTimeout(() => {
      const el = scrollRef.current?.querySelector(`[data-check-id="${CSS.escape(target.id)}"]`);
      (el as HTMLElement | null)?.scrollIntoView?.({ block: "center" });
    }, 50);
    return () => clearTimeout(t);
  }, [focusCheckId, report, subTab, severityFilter, onSeverityFilterChange]);

  const runCheckAction = async (check: DoctorCheck) => {
    if (actionBusyId) return;
    setActionBusyId(check.id);
    try {
      await runDoctorAction(check, {
        scope,
        runSync: () => api.sync(),
        runDoctor: (sc) => api.doctor(sc),
        applyDoctorReport: (r) => {
          onReportChange(r);
          void onRefreshStatus();
        },
        proposeAction: (kind, args, reason) => api.proposeAction(kind, args, reason),
        copyText: (t) => copyText(t),
        openFile: async (rel) => {
          await onOpenFileByPath(rel);
        },
        goFiles: (f) => onGoFilesFilter(f),
        goReviewQueue: () => {
          onSubTabChange("review");
          if (scrollRef.current) scrollRef.current.scrollTop = 0;
        },
        goProposal: (id) => onGoProposal(id),
        toast,
      });
    } finally {
      setActionBusyId(null);
    }
  };

  const releaseReview = async (
    item: ReviewItem,
    opts: Parameters<typeof api.reviewRelease>[1],
    okMsg: string,
  ) => {
    if (reviewActionId) return;
    setReviewActionId(item.id);
    try {
      await api.reviewRelease(item.id, opts);
      toast(`${okMsg}：${item.title}`);
      await loadReview(reviewFilter);
      await onRefreshStatus();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setReviewActionId(null);
    }
  };

  const archiveReviewItem = async (item: ReviewItem) => {
    if (reviewActionId) return;
    setReviewActionId(item.id);
    try {
      await api.setStatus(item.id, "archived");
      toast(`已归档：${item.title}`);
      await loadReview(reviewFilter);
      await onRefreshStatus();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setReviewActionId(null);
    }
  };

  const score = report ? Math.round(report.score) : null;
  const ringColor =
    score === null
      ? "#868c9c"
      : score >= 85
        ? "#2e7a5d"
        : score >= 60
          ? "#9e6b12"
          : "#b33b2d";
  const radius = 21;
  const circumference = 2 * Math.PI * radius;

  const filteredChecks = report
    ? report.checks.filter((c) => severityFilter === "all" || c.severity === severityFilter)
    : [];

  const counts = reviewQueue?.counts;
  const sevSum = report ? report.summary : { errors: 0, warns: 0, infos: 0, oks: 0 };

  return (
    <div className="panel-fill">
      <div className="sticky-top doctor-sticky">
        <div className="doctor-top">
          <svg width={52} height={52} viewBox="0 0 52 52" className="score-ring" aria-label={`健康分 ${score ?? "未体检"}`}>
            <circle cx={26} cy={26} r={radius} fill="none" stroke="var(--line)" strokeWidth={5} />
            {score !== null && (
              <circle
                cx={26}
                cy={26}
                r={radius}
                fill="none"
                stroke={ringColor}
                strokeWidth={5}
                strokeLinecap="round"
                strokeDasharray={`${(Math.max(0, Math.min(100, score)) / 100) * circumference} ${circumference}`}
                transform="rotate(-90 26 26)"
              />
            )}
            <text x={26} y={30} textAnchor="middle" fontSize={14} fontWeight={600} fill={ringColor}>
              {score ?? "—"}
            </text>
          </svg>
          <div className="doctor-top-text">
            <div className="row-gap">
              <h2>Doctor 体检</h2>
              {report && (
                <span className={report.ok ? "chip tiny ok" : "chip tiny warn"}>
                  {report.ok ? "整体通过" : "存在待处理项"}
                </span>
              )}
            </div>
            <div className="tiny-muted">
              {report
                ? `耗时 ${report.duration_ms} ms · 上次体检 ${shortTime(report.generated_at)} · 异常 ${report.summary.errors} / 警告 ${report.summary.warns}`
                : "尚未体检 · 只读检查索引、规则、Hook、MCP 账本与隐私边界"}
            </div>
          </div>
          <span className="spacer" />
          <label className="inline-label">
            范围
            <select
              className="sel sm"
              aria-label="体检范围"
              value={scope}
              onChange={(e) => onScopeChange(e.target.value)}
            >
              {SCOPES.map((s) => (
                <option key={s.value} value={s.value}>{s.label}</option>
              ))}
            </select>
          </label>
          <button
            className="btn primary sm"
            disabled={doctorBusy}
            onClick={() => void onRunDoctor(scope)}
          >
            <Icon name="refresh" size={13} />
            {doctorBusy ? "体检中…" : report ? "重新体检" : "运行只读体检"}
          </button>
        </div>

        <div className="subtabs">
          <button className={subTab === "checks" ? "on" : ""} onClick={() => onSubTabChange("checks")}>
            体检报告
            {report && sevSum.errors + sevSum.warns > 0 && (
              <span className="chip tiny warn">{sevSum.errors + sevSum.warns}</span>
            )}
          </button>
          <button className={subTab === "review" ? "on" : ""} onClick={() => onSubTabChange("review")}>
            待复核队列
            {reviewRBadge > 0 && <span className="chip tiny warn">{reviewRBadge}</span>}
          </button>
          <button className={subTab === "rules" ? "on" : ""} onClick={() => onSubTabChange("rules")}>
            规则加载矩阵
          </button>
          <button className={subTab === "hooks" ? "on" : ""} onClick={() => onSubTabChange("hooks")}>
            Hook 审计与试跑
          </button>
        </div>
      </div>

      <div className="view-scroll" ref={scrollRef}>
        {subTab === "checks" && (
          <div className="page-pad subpanel-stack">
            {!report ? (
              <div className="card">
                <p className="muted" style={{ margin: 0 }}>
                  点击上方「运行只读体检」开始检查。Doctor 只读取索引、规则与配置，不会修改你的文档。
                </p>
              </div>
            ) : (
              <>
                {report.mcp_self?.profiles && (
                  <div className="card mcp-self-card">
                    <div className="row-between wrap-sm">
                      <div className="small">
                        <strong>先自律再管人 · Quillbox 自带 MCP：</strong>
                        {`readonly ${report.mcp_self.profiles.readonly.tool_count} 工具 ~${report.mcp_self.profiles.readonly.total_tokens} tok · core ${report.mcp_self.profiles.core.tool_count} 工具 ~${report.mcp_self.profiles.core.total_tokens} tok · full ${report.mcp_self.profiles.full.tool_count} 工具 ~${report.mcp_self.profiles.full.total_tokens} tok（占 200k 窗口分别为 ${report.mcp_self.profiles.readonly.context_200k_pct}% / ${report.mcp_self.profiles.core.context_200k_pct}% / ${report.mcp_self.profiles.full.context_200k_pct}%）`}
                      </div>
                      <button className="btn xs" onClick={() => setMcpOpen((v) => !v)}>
                        {mcpOpen ? "收起明细" : "查看工具明细"}
                      </button>
                    </div>
                    {mcpOpen && (
                      <div className="mcp-three-col">
                        {(["readonly", "core", "full"] as const).map((k) => (
                          <SchemaToolTable key={k} ledger={report.mcp_self!.profiles[k]} />
                        ))}
                      </div>
                    )}
                  </div>
                )}

                <div className="chip-row">
                  <button
                    className={severityFilter === "all" ? "chip chip-btn on" : "chip chip-btn"}
                    onClick={() => onSeverityFilterChange("all")}
                  >
                    全部 {report.checks.length}
                  </button>
                  <button
                    className={severityFilter === "error" ? "chip chip-btn on" : "chip chip-btn"}
                    onClick={() => onSeverityFilterChange("error")}
                  >
                    异常 error {sevSum.errors}
                  </button>
                  <button
                    className={severityFilter === "warn" ? "chip chip-btn on" : "chip chip-btn"}
                    onClick={() => onSeverityFilterChange("warn")}
                  >
                    警告 warn {sevSum.warns}
                  </button>
                  <button
                    className={severityFilter === "ok" ? "chip chip-btn on" : "chip chip-btn"}
                    onClick={() => onSeverityFilterChange("ok")}
                  >
                    通过 ok {sevSum.oks}
                  </button>
                  {sevSum.infos > 0 && (
                    <button
                      className={severityFilter === "info" ? "chip chip-btn on" : "chip chip-btn"}
                      onClick={() => onSeverityFilterChange("info")}
                    >
                      提示 info {sevSum.infos}
                    </button>
                  )}
                </div>

                {filteredChecks.length === 0 && (
                  <div className="card muted">该严重度过滤下没有检查项。</div>
                )}

                {filteredChecks.map((c) => {
                  const open = expandedChecks.has(c.id);
                  const iconName =
                    c.severity === "error"
                      ? "alert"
                      : c.severity === "warn"
                        ? "alert"
                        : c.severity === "ok"
                          ? "check-circle"
                          : "info";
                  return (
                    <div
                      className="card check-card"
                      key={c.id}
                      data-check-id={c.id}
                    >
                      <div className="check-main">
                        <span className={`check-ico ${c.severity}`}>
                          <Icon name={iconName} size={18} />
                        </span>
                        <div className="grow" style={{ minWidth: 0 }}>
                          <div className="row-gap wrap-sm">
                            <strong>{c.title}</strong>
                            <span className="chip tiny neutral">{doctorCategoryLabel(c.category)}</span>
                          </div>
                          <div className="check-line">
                            <span className="check-k">结论：</span>
                            <span>{c.conclusion}</span>
                          </div>
                          <div className="check-line muted">
                            <span className="check-k">影响：</span>
                            <span>{c.impact || "—"}</span>
                          </div>
                        </div>
                        <div className="check-actions">
                          {c.action_label && (
                            <button
                              className="btn sm primary-soft"
                              disabled={actionBusyId === c.id}
                              onClick={() => void runCheckAction(c)}
                            >
                              {actionBusyId === c.id ? "处理中…" : c.action_label}
                            </button>
                          )}
                          <button
                            className="btn sm ghost"
                            aria-expanded={open}
                            onClick={() =>
                              setExpandedChecks((prev) => {
                                const next = new Set(prev);
                                if (next.has(c.id)) next.delete(c.id);
                                else next.add(c.id);
                                return next;
                              })
                            }
                          >
                            详情 <Icon name={open ? "chevron-down" : "chevron-right"} size={12} />
                          </button>
                        </div>
                      </div>
                      {open && (
                        <div className="check-detail">
                          <div className="tiny-label">证据 evidence</div>
                          {c.evidence.length > 0 ? (
                            <ul className="evidence-list mono">
                              {c.evidence.map((ev, i) => (
                                <li key={i}>{ev}</li>
                              ))}
                            </ul>
                          ) : (
                            <div className="muted small">无额外证据条目</div>
                          )}
                          {c.fix_command && (
                            <div className="fix-cmd-box">
                              <code className="mono">{c.fix_command}</code>
                              <button
                                className="btn xs"
                                onClick={() => {
                                  void copyText(c.fix_command!).then(() => toast("已复制修复命令"));
                                }}
                              >
                                复制命令
                              </button>
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                  );
                })}
              </>
            )}
          </div>
        )}

        {subTab === "review" && (
          <div className="page-pad subpanel-stack">
            <div className="chip-row">
              <button
                className={reviewFilter === null ? "chip chip-btn on" : "chip chip-btn"}
                onClick={() => setReviewFilter(null)}
              >
                全部 {reviewQueue?.total ?? reviewRBadge}
              </button>
              {(["quarantine", "stale_source", "expired", "long_draft", "never_inject"] as const).map((f) => (
                <button
                  key={f}
                  className={reviewFilter === f ? "chip chip-btn on" : "chip chip-btn"}
                  onClick={() => setReviewFilter(reviewFilter === f ? null : f)}
                >
                  {FLAG_LABEL[f]} {counts ? counts[f] : 0}
                </button>
              ))}
            </div>

            {reviewLoading && !reviewQueue ? (
              <div className="muted small">正在加载待复核队列…</div>
            ) : reviewQueue && reviewQueue.items.length === 0 ? (
              <div className="card clean-mini">
                <Icon name="check-circle" size={18} />
                <span>该分类下没有待复核条目</span>
              </div>
            ) : (
              reviewQueue?.items.map((it) => (
                <div className="card review-item-card" key={it.id}>
                  <div className="review-item-top">
                    <div className="grow" style={{ minWidth: 0 }}>
                      <div className="row-gap wrap-sm">
                        <button
                          className="link-btn strong"
                          onClick={() => void onOpenFileByPath(it.rel_path)}
                          title="打开全文阅读后再决定是否放行"
                        >
                          {it.title}
                        </button>
                        {it.flags.map((f) => (
                          <span
                            key={f}
                            className={`chip tiny ${f === "expired" ? "danger" : f === "never_inject" || f === "long_draft" ? "neutral" : "warn"}`}
                          >
                            {FLAG_LABEL[f] ?? f}
                          </span>
                        ))}
                        {it.days_left !== null && (
                          <span className={`mono small ${it.days_left < 0 ? "warn-text" : "muted"}`}>
                            {it.days_left < 0 ? `已过期 ${Math.abs(it.days_left)} 天` : `剩 ${it.days_left} 天`}
                          </span>
                        )}
                      </div>
                      <div className="mono tiny-muted ellipsis">{it.rel_path}</div>
                      {it.reasons.length > 0 && (
                        <div className="small muted">{it.reasons.join("；")}</div>
                      )}
                    </div>
                    <div className="btn-row review-actions">
                      {(it.quarantine || it.flags.includes("quarantine")) && (
                        <button
                          className="btn xs primary"
                          disabled={reviewActionId === it.id}
                          onClick={() =>
                            void releaseReview(
                              it,
                              { clearQuarantine: true, verifySource: true, extendTtl: true },
                              "已人工核对放行",
                            )
                          }
                        >
                          放行出隔离区
                        </button>
                      )}
                      {(it.flags.includes("stale_source") || it.flags.includes("expired")) && (
                        <button
                          className="btn xs primary-soft"
                          disabled={reviewActionId === it.id}
                          onClick={() =>
                            void releaseReview(
                              it,
                              { verifySource: true, extendTtl: true },
                              "已核对源并续期",
                            )
                          }
                        >
                          已核对·续期
                        </button>
                      )}
                      <button
                        className="btn xs"
                        disabled={reviewActionId === it.id}
                        onClick={() =>
                          void releaseReview(
                            it,
                            { neverInject: !it.never_inject, verifySource: false },
                            it.never_inject ? "已取消不注入" : "已设为永不注入",
                          )
                        }
                      >
                        {it.never_inject ? "取消不注入" : "永不注入"}
                      </button>
                      <button
                        className="btn xs ghost"
                        disabled={reviewActionId === it.id}
                        onClick={() => void archiveReviewItem(it)}
                      >
                        归档
                      </button>
                    </div>
                  </div>
                </div>
              ))
            )}
          </div>
        )}

        {subTab === "rules" && <RulesMatrixPanel toast={toast} />}
        {subTab === "hooks" && <HooksPanel toast={toast} />}
      </div>
    </div>
  );
}

function SchemaToolTable({ ledger }: { ledger: SchemaLedger }) {
  return (
    <div className="schema-mini-tbl">
      <div className="tiny-label">
        {ledger.profile} · {ledger.tool_count} 工具 / {ledger.total_tokens} tok
      </div>
      <table className="tbl">
        <thead>
          <tr>
            <th>工具</th>
            <th>组</th>
            <th className="right">tokens</th>
          </tr>
        </thead>
        <tbody>
          {(ledger.tools ?? []).map((t) => (
            <tr key={t.name}>
              <td className="mono small">{t.name}</td>
              <td className="small muted">{t.group}</td>
              <td className="mono small right">{t.tokens}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
