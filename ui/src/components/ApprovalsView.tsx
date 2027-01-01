import { useCallback } from "react";
import { shortTime } from "../api";
import type { Proposal } from "../types";
import { useProposalDesk, type ProposalDesk } from "../hooks/useProposalDesk";
import { useListNav } from "../hooks/useListNav";
import { formatArgsJson, isViewedCurrent, proposalKindLabel, riskForProposal } from "../utils/proposals";
import { isCheckboxLike, isTypingTarget } from "../utils/keyboard";
import { Icon } from "./Icon";
import { Empty } from "./Common";
import { ProposalPreview } from "./ProposalPreview";
import { useEffect } from "react";

function ReadinessIcon({ status }: { status: string }) {
  if (status === "pass" || status === "ok") return <Icon name="check" size={13} />;
  if (status === "fail" || status === "error") return <Icon name="x" size={13} />;
  if (status === "warn") return <span className="ready-bang">!</span>;
  return <span className="ready-dash">–</span>;
}

export interface ApprovalsViewProps {
  desk?: ProposalDesk;
  proposals?: Proposal[];
  onRefresh?: () => Promise<void> | void;
  toast?: (msg: string, isError?: boolean) => void;
  paletteOpen?: boolean;
  onGoDiskRestore?: () => void;
}

export function ApprovalsView(props: ApprovalsViewProps) {
  const localDesk = useProposalDesk({
    proposals: props.proposals ?? [],
    toast: props.toast ?? (() => undefined),
    onRefresh: props.onRefresh ?? (() => undefined),
    enabled: !props.desk,
    resetKey: "approvals-local",
  });
  const d = props.desk ?? localDesk;
  const paletteOpen = !!props.paletteOpen;

  const clampIndexMove = useCallback(
    (delta: number) => {
      const list = d.orderedList;
      if (list.length === 0) return;
      const idx = list.findIndex((p) => p.id === d.selectedId);
      const nextIdx = Math.max(0, Math.min(list.length - 1, (idx < 0 ? 0 : idx) + delta));
      d.setSelectedId(list[nextIdx].id);
    },
    [d],
  );

  useListNav({
    next: () => clampIndexMove(1),
    prev: () => clampIndexMove(-1),
    open: () => undefined,
    peek: () => false,
  });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (paletteOpen) return;
      if (document.querySelector('[role="dialog"][aria-label="命令面板"], [role="dialog"][aria-label="快捷键帮助"]')) {
        return;
      }
      if (isTypingTarget(e.target)) return;
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      if (isCheckboxLike(e.target) && (e.key === " " || e.key === "Enter")) return;

      if (e.key === "1") {
        e.preventDefault();
        void d.requestApprove();
      } else if (e.key === "3") {
        e.preventDefault();
        d.openReject();
      } else if (e.key === "2") {
        e.preventDefault();
        void d.mergeFromKey();
      } else if (e.key === "h" || e.key === "H") {
        e.preventDefault();
        void d.snoozeCurrent(24);
      } else if (e.key === "x" || e.key === "X") {
        if (!d.selectedId) return;
        e.preventDefault();
        d.toggleMulti(d.selectedId);
      } else if (e.key === " ") {
        if (!d.currentProposal) return;
        e.preventDefault();
        d.toggleViewedCurrent();
      } else if (e.key === "Escape") {
        if (d.confirmArmed || d.rejectOpen || d.selectedIds.size > 0) {
          d.handleEscapeLayer();
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [d, paletteOpen]);

  const pr = d.currentProposal;
  const detail = d.detail;
  const risk = detail?.risk_level ?? riskForProposal(pr ?? { kind: "" });
  const rawArgs = pr?.args ?? "{}";
  const argsFmt = formatArgsJson(rawArgs);
  const viewedChecked = detail
    ? isViewedCurrent(d.viewedMap, detail.proposal)
    : pr
      ? isViewedCurrent(d.viewedMap, pr)
      : false;
  const staleViewed =
    !!pr && d.viewedMap[pr.id] !== undefined && !viewedChecked;
  const isPending = pr?.status === "pending";

  const statusChip = !pr ? null : pr.status === "pending" ? (
    <span className="chip warn">待审 pending</span>
  ) : pr.status === "approved" ? (
    <span className="chip ok">已批准 approved</span>
  ) : (
    <span className="chip neutral">已退回 rejected</span>
  );

  return (
    <div className="approvals-main">
      {d.selectedIds.size > 1 && (
        <div className="batch-bar">
          <strong>已选 {d.selectedIds.size} 条提案</strong>
          <span className="muted small">按 X 增减 · Esc 取消</span>
          <div className="spacer" />
          <button
            className="btn sm primary"
            disabled={d.busyId !== null}
            onClick={() => void d.batchApproveLowRisk()}
          >
            批量批准低风险
          </button>
          <button
            className="btn sm"
            disabled={d.busyId !== null}
            onClick={() => void d.mergeSelected()}
            title="保留首条提案，其余以「合并至 pr-xxx」理由归档"
          >
            合并到首条
          </button>
          <button className="btn sm ghost" onClick={d.clearMulti}>
            取消多选 Esc
          </button>
        </div>
      )}

      {!pr ? (
        <div className="scroll approvals-empty-scroll">
          <Empty
            icon="triage"
            title={d.queuePending.length === 0 ? "全部审完 · 当前没有待审提案" : "选择左侧提案开始审阅"}
            hint="Agent 只能提议，批准与拒绝由人决定。所有执行前都经过参数哈希绑定与结构化预演。"
          />
          {(d.queuePending.length === 0 && (d.snoozedPending.length > 0 || d.decidedList.length > 0)) && (
            <div className="empty-below-card">
              {d.snoozedPending.length > 0 && (
                <div className="card">
                  <div className="card-head">
                    <strong>已搁置队列（{d.snoozedPending.length}）</strong>
                    <button className="btn xs" onClick={() => d.setSelectedId(d.snoozedPending[0].id)}>
                      查看首条
                    </button>
                  </div>
                </div>
              )}
              {d.decidedList.length > 0 && (
                <div className="card">
                  <div className="card-head"><strong>最近已裁决</strong></div>
                  {d.decidedList.slice(0, 10).map((p) => (
                    <button
                      key={p.id}
                      className="flat-row-btn"
                      onClick={() => d.setSelectedId(p.id)}
                    >
                      <span>{proposalKindLabel(p.kind)}</span>
                      <span className="mono muted small">{p.id}</span>
                      <span className={p.status === "approved" ? "chip tiny ok" : "chip tiny neutral"}>
                        {p.status === "approved" ? "已批准" : "已拒绝"}
                      </span>
                    </button>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>
      ) : (
        <>
          <div className="scroll approvals-scroll">
            <div className="proposal-sheet">
              <div className="proposal-head">
                <div className="proposal-head-main">
                  <h2>{proposalKindLabel(pr.kind)}</h2>
                  <span className="pr-id mono">{pr.id}</span>
                  {statusChip}
                  <span
                    className={
                      risk === "high"
                        ? "chip danger"
                        : risk === "medium"
                          ? "chip warn"
                          : "chip neutral"
                    }
                  >
                    {risk === "high" ? "高风险" : risk === "medium" ? "中风险" : "低风险"}
                  </span>
                </div>
                <div className="muted small">
                  创建于 {shortTime(pr.created_at)} · kind <span className="mono">{pr.kind}</span>
                </div>
              </div>

              {d.detailLoading && <div className="loading-line" aria-label="加载预演中" />}

              {pr.status !== "pending" && (
                <div className={`result-banner ${pr.status === "approved" ? "ok" : ""}`}>
                  <div>
                    <strong>
                      {pr.status === "approved" ? "已批准并执行" : "已退回（未执行）"}
                    </strong>
                    <span className="muted">
                      {" "}· {pr.decided_by || "human"} · {shortTime(pr.decided_at)}
                    </span>
                  </div>
                  <div className="result-text">{pr.result || "（无结果摘要）"}</div>
                  {/(batch_id|qb disk restore)/i.test(pr.result || "") && props.onGoDiskRestore && (
                    <button className="btn sm" onClick={props.onGoDiskRestore}>
                      <Icon name="hard-drive" size={13} /> 去磁盘账本恢复
                    </button>
                  )}
                </div>
              )}

              {d.detailError && (
                <div className="inline-alert danger" role="alert">
                  <Icon name="alert" size={15} />
                  <span className="grow">预演详情加载失败：{d.detailError}</span>
                  <button className="btn xs" onClick={() => void d.reloadDetail()}>
                    重试
                  </button>
                </div>
              )}

              {detail && (
                <>
                  {detail.args_integrity_ok === false && (
                    <div className="tamper-banner" role="alert">
                      <Icon name="shield" size={20} />
                      <div>
                        <strong>安全拦截：提案参数哈希与创建时不一致，疑似落盘后被篡改。</strong>
                        <div>已禁止批准，请拒绝此提案并重新发起。</div>
                      </div>
                    </div>
                  )}

                  <section className="card readiness-card">
                    <div className="card-head">
                      <span className="section-title">就绪度检查</span>
                      <div className="readiness-right">
                        <span className="mono muted small">
                          {pr.args_sha256
                            ? `参数哈希 ${pr.args_sha256.slice(0, 12)}…`
                            : "参数哈希未绑定"}
                        </span>
                        {detail.args_integrity_ok ? (
                          <span className="chip tiny ok">哈希一致</span>
                        ) : (
                          <span className="chip tiny danger">哈希不一致</span>
                        )}
                        <span
                          className={`chip tiny ${
                            detail.preflight_ok === true
                              ? "ok"
                              : detail.preflight_ok === false
                                ? "danger"
                                : "neutral"
                          }`}
                        >
                          预检：{detail.preflight_ok === true ? "通过" : detail.preflight_ok === false ? "未通过" : "未校验"}
                        </span>
                      </div>
                    </div>
                    <div className="ready-grid">
                      {(detail.readiness ?? []).map((r, i) => {
                        const st =
                          detail.preflight_ok === null && r.status === "pass"
                            ? r.status
                            : r.status;
                        return (
                          <div
                            key={`${r.label}-${i}`}
                            className={`ready-pill ${
                              st === "pass" || st === "ok"
                                ? "ok"
                                : st === "fail" || st === "error"
                                  ? "danger"
                                  : st === "warn"
                                    ? "warn"
                                    : "neutral"
                            }`}
                            title={r.detail}
                          >
                            <div className="ready-pill-top">
                              <ReadinessIcon status={st} />
                              <strong>{r.label}</strong>
                              {(st !== "pass" && st !== "ok" && st !== "warn" && st !== "fail" && st !== "error") && (
                                <span className="tiny-muted">未校验</span>
                              )}
                            </div>
                            {r.detail && <div className="ready-detail">{r.detail}</div>}
                          </div>
                        );
                      })}
                      {(detail.readiness ?? []).length === 0 && (
                        <div className="muted small">后端未返回分项就绪度，请查看下方预演与参数哈希状态。</div>
                      )}
                    </div>
                    {pr.args_sha256 && (
                      <details className="hash-details">
                        <summary className="muted small">查看完整参数绑定哈希</summary>
                        <div className="mono hash-full">args_sha256: {pr.args_sha256}</div>
                      </details>
                    )}
                  </section>

                  <section className="card">
                    <div className="section-title">提案自述与参数</div>
                    <div className="reason-text">{pr.reason || "（提案未填写理由）"}</div>
                    <div className="tiny-label">规范化 args</div>
                    {argsFmt.isDefault ? (
                      <div className="muted small">默认参数</div>
                    ) : (
                      <pre className="code-box mono">{argsFmt.text}</pre>
                    )}
                  </section>

                  <ProposalPreview
                    kind={pr.kind}
                    preview={detail.preview}
                    previewSummary={detail.preview_summary}
                  />

                  <details className="debug-details">
                    <summary>调试详情（原始 args / 完整预演 JSON）</summary>
                    <pre className="code-box mono">
                      {JSON.stringify(
                        {
                          id: pr.id,
                          kind: pr.kind,
                          raw_args: rawArgs,
                          args_sha256: pr.args_sha256 ?? null,
                          preview_summary: detail.preview_summary,
                          preview: detail.preview_full ?? detail.preview,
                          readiness: detail.readiness,
                          preflight_ok: detail.preflight_ok,
                        },
                        null,
                        2,
                      )}
                    </pre>
                  </details>
                </>
              )}

              {!detail && !d.detailLoading && !d.detailError && (
                <div className="card muted">等待预演数据…</div>
              )}
            </div>
          </div>

          {isPending && (
            <div className="viewed-bar">
              <label className="viewed-label">
                <input
                  type="checkbox"
                  checked={viewedChecked}
                  onChange={() => d.toggleViewedCurrent()}
                />
                <span>我已核对预演清单（Viewed）</span>
                <kbd>Space</kbd>
              </label>
              {staleViewed && <span className="viewed-warn">提案内容已变化，需重新核对</span>}
              {risk === "high" && (
                <span className="muted small">高风险操作需勾选后才能批准</span>
              )}
            </div>
          )}
        </>
      )}
    </div>
  );
}
