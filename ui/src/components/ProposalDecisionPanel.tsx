import { useEffect, useState } from "react";
import { shortTime } from "../api";
import type { ProposalDesk } from "../hooks/useProposalDesk";
import { isSnoozedActive, proposalKindLabel } from "../utils/proposals";
import { copyText } from "../utils/format";
import { Icon } from "./Icon";

const QUICK_REASONS = ["暂时保留", "清单需要调整", "参数有误", "先观察一段时间"];

export function ProposalDecisionPanel({
  desk,
  toast,
}: {
  desk: ProposalDesk;
  toast: (msg: string, isError?: boolean) => void;
}) {
  const d = desk;
  const pr = d.currentProposal;
  const [confirmLeft, setConfirmLeft] = useState(3);

  useEffect(() => {
    if (!d.confirmArmed) {
      setConfirmLeft(3);
      return;
    }
    const started = Date.now();
    const t = setInterval(() => {
      const left = Math.max(1, Math.ceil((3000 - (Date.now() - started)) / 1000));
      setConfirmLeft(left);
    }, 250);
    return () => clearInterval(t);
  }, [d.confirmArmed]);

  if (!pr) {
    return (
      <div className="insp-top">
        <div className="ctx-section">
          <div className="section-label">裁决面板</div>
          <p className="muted small">选择提案后，批准、退回与搁置都固定停靠在这里，无需打开弹窗。</p>
        </div>
      </div>
    );
  }

  const snoozedNow = isSnoozedActive(d.snoozed, pr.id);
  const effCount = d.effectiveMultiIds().length;
  const blockedReason = d.approveBlockedReason();

  return (
    <>
      <div className="insp-top">
        <div className="ctx-section">
          <div className="row-between">
            <span className="section-label">提案属性</span>
            {pr.status === "pending" ? (
              <span className="chip tiny warn">待审</span>
            ) : pr.status === "approved" ? (
              <span className="chip tiny ok">已批准</span>
            ) : (
              <span className="chip tiny neutral">已退回</span>
            )}
          </div>
          <dl className="kv">
            <dt>提案 ID</dt>
            <dd className="row-gap">
              <span className="mono">{pr.id}</span>
              <button
                className="icon-btn tiny"
                aria-label="复制提案 ID"
                title="复制提案 ID"
                onClick={() => {
                  void copyText(pr.id).then(() => toast("已复制提案 ID"));
                }}
              >
                <Icon name="copy" size={13} />
              </button>
            </dd>
            <dt>类型</dt>
            <dd>{proposalKindLabel(pr.kind)}</dd>
            <dt>创建时间</dt>
            <dd>{shortTime(pr.created_at)}</dd>
            <dt>当前状态</dt>
            <dd className="mono">{pr.status}</dd>
            <dt>风险等级</dt>
            <dd>
              <span
                className={
                  d.riskLevel === "high"
                    ? "chip tiny danger"
                    : d.riskLevel === "medium"
                      ? "chip tiny warn"
                      : "chip tiny neutral"
                }
              >
                {d.riskLevel === "high" ? "高风险" : d.riskLevel === "medium" ? "中风险" : "低风险"}
              </span>
            </dd>
          </dl>
          <div className="honest-box">
            <Icon name="shield" size={14} />
            <span>Agent 只能提议，批准只能由人。执行绑定创建时的参数哈希，防止「批 A 执行 B」。</span>
          </div>
          {snoozedNow && (
            <div className="inline-alert warn" style={{ marginTop: 8 }}>
              <Icon name="clock" size={14} />
              <span>当前已搁置至 {d.snoozed[pr.id]?.replace("T", " ").slice(0, 16)}</span>
            </div>
          )}
        </div>
      </div>

      <div className="insp-dock">
        {pr.status !== "pending" ? (
          <div className="decided-card">
            <div className="row-between">
              <strong>{pr.status === "approved" ? "裁决结果：已批准" : "裁决结果：已退回"}</strong>
              <span className="chip tiny neutral">{pr.decided_by || "human"}</span>
            </div>
            <div className="tiny-muted" style={{ margin: "4px 0" }}>{shortTime(pr.decided_at)}</div>
            <div className="decided-result">{pr.result || "（无附加说明）"}</div>
            {d.queuePending.length > 0 && (
              <button
                className="btn sm block"
                style={{ marginTop: 8 }}
                onClick={() => d.setSelectedId(d.queuePending[0].id)}
              >
                审阅下一条待审（{d.queuePending.length}）
              </button>
            )}
          </div>
        ) : d.rejectOpen ? (
          <div className="inline-reject">
            <div className="row-between">
              <label className="section-label" htmlFor="qb-reject-reason">
                退回理由（随裁决写入审计）
              </label>
              <span className="mono tiny-muted">{pr.id}</span>
            </div>
            <div className="chip-row">
              {QUICK_REASONS.map((chip) => (
                <button
                  key={chip}
                  type="button"
                  className="chip chip-btn"
                  onClick={() =>
                    d.setRejectReason((prev) => {
                      const cur = prev.trim();
                      if (!cur) return chip;
                      return cur.includes(chip) ? cur : `${cur}；${chip}`;
                    })
                  }
                >
                  {chip}
                </button>
              ))}
            </div>
            <textarea
              id="qb-reject-reason"
              ref={d.rejectRef}
              aria-label="退回理由"
              rows={3}
              placeholder="说明退回原因（可写多行批注），例如：这批目录下周还要用，先别清理"
              value={d.rejectReason}
              onChange={(e) => d.setRejectReason(e.target.value)}
              onKeyDown={(e) => {
                if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
                  e.preventDefault();
                  e.stopPropagation();
                  void d.submitReject();
                } else if (e.key === "Escape") {
                  e.preventDefault();
                  e.stopPropagation();
                  d.setRejectOpen(false);
                }
              }}
            />
            <div className="btn-row">
              <button
                className="btn sm danger"
                disabled={d.busyId !== null}
                onClick={() => void d.submitReject()}
              >
                确认退回 <kbd>Ctrl+Enter</kbd>
              </button>
              <button className="btn sm ghost" onClick={() => d.setRejectOpen(false)}>
                取消 <kbd>Esc</kbd>
              </button>
            </div>
          </div>
        ) : (
          <div className="decision-actions">
            {d.riskLevel === "high" && (
              <label className="viewed-inline">
                <input
                  type="checkbox"
                  checked={d.viewedCurrent}
                  onChange={() => d.toggleViewedCurrent()}
                />
                <span>我已核对预演清单（Viewed）</span>
              </label>
            )}
            <button
              className={d.confirmArmed ? "btn danger-solid block lg-btn" : "btn accent block lg-btn"}
              disabled={!d.canApprove || d.busyId !== null}
              onClick={() => void d.requestApprove()}
              title={blockedReason ?? "批准并执行当前提案 (1)"}
            >
              {d.busyId === pr.id
                ? "执行中…"
                : d.confirmArmed
                  ? `再次点击确认执行（${confirmLeft}s）`
                  : "批准并执行"}
              {!d.confirmArmed && d.busyId !== pr.id && <kbd className="btn-kbd">1</kbd>}
            </button>
            {!d.canApprove && blockedReason && (
              <div className="dock-hint">{blockedReason}</div>
            )}
            <button
              className="btn sm block"
              disabled={d.busyId !== null}
              onClick={() => d.openReject()}
            >
              退回 / 拒绝 <span className="spacer" /> <kbd>3</kbd>
            </button>

            <div className="dock-divider" />

            <div className="snooze-row">
              <button
                className="btn xs"
                disabled={d.busyId !== null}
                onClick={() => void d.snoozeCurrent(24)}
                title="搁置 24 小时并前进下一条 (H)"
              >
                搁置 H
              </button>
              <button className="btn xs" disabled={d.busyId !== null} onClick={() => void d.snooze([pr.id], 1)}>
                1小时
              </button>
              <button className="btn xs" disabled={d.busyId !== null} onClick={() => void d.snooze([pr.id], 24)}>
                24小时
              </button>
              <button className="btn xs" disabled={d.busyId !== null} onClick={() => void d.snooze([pr.id], 168)}>
                7天
              </button>
            </div>
            {snoozedNow && (
              <button
                className="btn xs ghost block"
                disabled={d.busyId !== null}
                onClick={() => void d.snooze([pr.id], 0)}
              >
                取消搁置（回到待审队列）
              </button>
            )}

            <button
              className="btn xs ghost block"
              disabled={effCount < 2 || d.busyId !== null}
              onClick={() => void d.mergeFromKey()}
              title="保留当前/首条提案，将所选其余提案以「合并至 pr-xxx」理由归档（审计留痕）"
            >
              <Icon name="merge" size={12} /> 合并重复 (2)
              <span className="muted"> · {effCount >= 2 ? `已选 ${effCount}` : "X 多选 ≥2"}</span>
            </button>
          </div>
        )}
      </div>
    </>
  );
}
