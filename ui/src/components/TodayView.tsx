import { useEffect, useState } from "react";
import { api, humanBytes, shortTime } from "../api";
import type {
  DoctorReport,
  EventItem,
  Proposal,
  ReviewItem,
  StatusOverview,
  Stray,
} from "../types";
import { proposalKindShort, riskForProposal, sortProposalsByRisk } from "../utils/proposals";
import { ageShort } from "../utils/format";
import { Icon } from "./Icon";

type Toast = (msg: string, isError?: boolean) => void;

const FLAG_LABEL: Record<string, string> = {
  quarantine: "外部隔离",
  stale_source: "源已变更",
  expired: "已过期",
  long_draft: "长期草稿",
  never_inject: "永不注入",
};

const ACTIONABLE_FLAGS = new Set(["quarantine", "stale_source", "expired"]);

export function TodayView({
  overview,
  proposals,
  reviewItems,
  strays,
  doctor,
  doctorBusy,
  onRunDoctor,
  onGoApprovals,
  onGoDoctorCheck,
  onGoDoctor,
  onGoFilesStrays,
  onOpenFile,
  onChanged,
  sevenDayUpdated,
  toast,
}: {
  overview: StatusOverview | null;
  proposals: Proposal[];
  reviewItems: ReviewItem[];
  strays: Stray[];
  doctor: DoctorReport | null;
  doctorBusy?: boolean;
  onRunDoctor: () => Promise<unknown> | void;
  onGoApprovals: (id: string) => void;
  onGoDoctorCheck: (checkId?: string) => void;
  onGoDoctor: () => void;
  onGoFilesStrays: () => void;
  onOpenFile: (id: string) => void;
  onChanged: () => Promise<void> | void;
  sevenDayUpdated: number;
  toast: Toast;
}) {
  const [events, setEvents] = useState<EventItem[]>([]);
  const [busyId, setBusyId] = useState<string | null>(null);

  const pendingSorted = sortProposalsByRisk(proposals.filter((p) => p.status === "pending"));
  const pendingCount = overview ? overview.pending_proposals : pendingSorted.length;
  const reviewR = overview
    ? overview.quarantine_count + overview.stale_source_count + overview.expired_count
    : reviewItems.filter((it) => it.flags.some((f) => ACTIONABLE_FLAGS.has(f))).length;
  const strayCount = overview ? overview.strays : strays.length;

  const nothingToDecide = pendingSorted.length === 0 && reviewR === 0 && strayCount === 0;
  const alerts = doctor
    ? doctor.checks
        .filter((c) => c.severity === "error" || c.severity === "warn")
        .sort((a, b) => (a.severity === "error" ? 0 : 1) - (b.severity === "error" ? 0 : 1))
        .slice(0, 5)
    : [];

  useEffect(() => {
    let alive = true;
    if (!nothingToDecide) return;
    api
      .events(null, 6)
      .then((es) => {
        if (alive) setEvents(es);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [nothingToDecide, overview?.quarantine_count, overview?.expired_count]);

  const doRelease = async (item: ReviewItem, mode: "release" | "never") => {
    if (busyId) return;
    setBusyId(item.id);
    try {
      if (mode === "release") {
        await api.reviewRelease(item.id, {
          verifySource: true,
          clearQuarantine: true,
          extendTtl: true,
        });
        toast(`已核对并放行：${item.title}`);
      } else {
        await api.reviewRelease(item.id, { neverInject: !item.never_inject });
        toast(item.never_inject ? `已取消永不注入：${item.title}` : `已设为永不注入：${item.title}`);
      }
      await onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="page-pad today-page">
      <div className="inbox-strip">
        <div className="inbox-line">
          <span className="strong">需要你决定：</span>
          <span className={pendingCount > 0 ? "warn-text" : ""}>待审提案 {pendingCount}</span>
          <span className="muted"> · </span>
          <span className={reviewR > 0 ? "warn-text" : ""}>待复核 {reviewR}</span>
          <span className="muted"> · </span>
          <span className={strayCount > 0 ? "warn-text" : ""}>游离产物 {strayCount}</span>
        </div>
        <div className="inbox-right muted" title="口径：受管文档中 created 或 updated 落在近 7 天内的条目数">
          近 7 天更新 <strong className="mono">{sevenDayUpdated}</strong>
        </div>
      </div>

      {nothingToDecide && (
        <div className="card clean-state-card">
          <div className="clean-icon">
            <Icon name="check-circle" size={30} />
          </div>
          <h2>当前没有待你裁决的事项</h2>
          <p className="muted">Agent 的提案与外部导入都在等你确认后才会生效</p>
          <div className="clean-events">
            <div className="section-label">最近审计事件</div>
            {events.length === 0 ? (
              <div className="muted small">暂无审计事件</div>
            ) : (
              events.map((e, i) => (
                <div className="flat-row" key={`${e.at}-${i}`}>
                  <span className="mono muted small">{shortTime(e.at)}</span>
                  <span className="chip tiny neutral">{e.action}</span>
                  <span className="ellipsis small">{e.detail}</span>
                </div>
              ))
            )}
          </div>
        </div>
      )}

      {pendingSorted.length > 0 && (
        <section className="card">
          <div className="card-head">
            <h3>待审提案 <span className="chip tiny warn">{pendingCount}</span></h3>
            <button className="btn xs ghost" onClick={() => onGoApprovals(pendingSorted[0].id)}>
              进入审批台 →
            </button>
          </div>
          <div className="inbox-list">
            {pendingSorted.slice(0, 5).map((p) => (
              <div
                key={p.id}
                className="inbox-row row-hover-wrap"
                onClick={() => onGoApprovals(p.id)}
                role="button"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.key === "Enter") onGoApprovals(p.id);
                }}
              >
                <i className={`risk-dot ${riskForProposal(p)}`} />
                <span className="chip tiny neutral">{proposalKindShort(p.kind)}</span>
                <div className="inbox-main">
                  <div className="ellipsis strong">{p.reason || proposalKindLabelSafe(p.kind)}</div>
                  <div className="mono tiny-muted ellipsis">
                    {p.id} · {ageShort(p.created_at)}
                  </div>
                </div>
                <button
                  className="btn xs row-actions"
                  onClick={(e) => {
                    e.stopPropagation();
                    onGoApprovals(p.id);
                  }}
                >
                  去审 →
                </button>
              </div>
            ))}
          </div>
        </section>
      )}

      <section className="card">
        <div className="card-head">
          <h3>Doctor 告警</h3>
          {doctor && (
            <button className="btn xs ghost" onClick={onGoDoctor}>
              查看完整体检 →
            </button>
          )}
        </div>
        {!doctor ? (
          <div className="inbox-row">
            <Icon name="activity" size={16} />
            <div className="inbox-main">
              <div>尚未运行 Doctor 体检</div>
              <div className="tiny-muted">覆盖索引、规则加载、Hook 六坑、MCP schema 账本与隐私边界</div>
            </div>
            <button className="btn sm" disabled={doctorBusy} onClick={() => void onRunDoctor()}>
              {doctorBusy ? "体检中…" : "运行只读体检"}
            </button>
          </div>
        ) : alerts.length === 0 ? (
          <div className="inbox-row ok-text">
            <Icon name="check-circle" size={16} />
            <div className="inbox-main">Doctor 体检无异常或警告项（健康分 {doctor.score}）</div>
          </div>
        ) : (
          <div className="inbox-list">
            {alerts.map((c) => (
              <div key={c.id} className="inbox-row">
                <i className={`dot ${c.severity === "error" ? "danger" : "warn"}`} />
                <div className="inbox-main">
                  <div className="ellipsis strong">{c.title}</div>
                  <div className="muted small ellipsis">{c.conclusion}</div>
                </div>
                <button className="btn xs row-actions" onClick={() => onGoDoctorCheck(c.id)}>
                  去处理
                </button>
              </div>
            ))}
          </div>
        )}
      </section>

      {reviewItems.length > 0 && (
        <section className="card">
          <div className="card-head">
            <h3>待复核与隔离队列</h3>
            <span className="muted small">人确认后才会放行出隔离 / 续期</span>
          </div>
          <div className="inbox-list">
            {reviewItems.slice(0, 5).map((it) => {
              const canRelease =
                it.quarantine || it.flags.some((f) => ACTIONABLE_FLAGS.has(f));
              return (
                <div key={it.id} className="inbox-row wrap-sm row-hover-wrap">
                  <div className="inbox-main">
                    <div className="inbox-title-line">
                      <button className="link-btn strong" onClick={() => onOpenFile(it.id)}>
                        {it.title}
                      </button>
                      {it.flags.map((f) => (
                        <span key={f} className={`chip tiny ${f === "expired" ? "danger" : "warn"}`}>
                          {FLAG_LABEL[f] ?? f}
                        </span>
                      ))}
                    </div>
                    <div className="mono tiny-muted ellipsis">
                      {it.rel_path}
                      {it.reasons.length > 0 ? ` · ${it.reasons.join("；")}` : ""}
                    </div>
                  </div>
                  <div className="btn-row row-actions">
                    {canRelease && (
                      <button
                        className="btn xs primary"
                        disabled={busyId === it.id}
                        onClick={() => void doRelease(it, "release")}
                      >
                        核对并放行
                      </button>
                    )}
                    <button
                      className="btn xs"
                      disabled={busyId === it.id}
                      onClick={() => void doRelease(it, "never")}
                    >
                      {it.never_inject ? "取消不注入" : "永不注入"}
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      )}

      {strays.length > 0 && (
        <section className="card">
          <div className="card-head">
            <h3>游离产物提醒 <span className="chip tiny warn">{strayCount}</span></h3>
            <button className="btn xs primary" onClick={onGoFilesStrays}>
              去收编
            </button>
          </div>
          <div className="inbox-list">
            {strays.slice(0, 5).map((s) => (
              <div key={s.rel_path} className="inbox-row">
                <Icon name="file-text" size={14} />
                <div className="inbox-main">
                  <div className="mono ellipsis">{s.rel_path}</div>
                  <div className="tiny-muted ellipsis">{s.reason}</div>
                </div>
                <span className="mono small muted">{humanBytes(s.size)}</span>
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}

function proposalKindLabelSafe(kind: string): string {
  const map: Record<string, string> = {
    gc: "清理过期文件提案",
    trash_purge: "清空回收站提案",
    adopt_all: "收编游离产物提案",
    cache_clean: "清理缓存提案",
    clean_dirs: "隔离清理目录提案",
  };
  return map[kind] ?? `${kind} 提案`;
}
