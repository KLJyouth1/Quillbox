import { useState } from "react";
import { api, shortTime } from "../api";
import type { Proposal } from "../types";
import { Empty, Modal } from "./Common";

const KIND_LABEL: Record<string, string> = {
  gc: "清理过期文件（移入回收站，可恢复）",
  trash_purge: "永久清空回收站",
  adopt_all: "收编根目录游离产物",
  cache_clean: "清理 .quillbox/cache 缓存",
};

const STATUS_TEXT: Record<string, string> = {
  pending: "待批准",
  approved: "已批准",
  rejected: "已拒绝",
};

type Toast = (msg: string, isError?: boolean) => void;

function kindLabel(kind: string): string {
  return KIND_LABEL[kind] ?? kind;
}

export function ProposalsPanel({
  proposals,
  onChanged,
  toast,
}: {
  proposals: Proposal[];
  onChanged: () => void;
  toast: Toast;
}) {
  const [busyId, setBusyId] = useState<string | null>(null);
  const [approving, setApproving] = useState<Proposal | null>(null);
  const [rejecting, setRejecting] = useState<Proposal | null>(null);
  const [reason, setReason] = useState("");

  const pending = proposals.filter((p) => p.status === "pending");
  const decided = proposals.filter((p) => p.status !== "pending");

  const approve = async (p: Proposal) => {
    setApproving(null);
    setBusyId(p.id);
    try {
      const done = await api.proposalApprove(p.id);
      toast(`已批准并执行：${done.result || p.id}`);
      onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusyId(null);
    }
  };

  const reject = async (p: Proposal) => {
    setRejecting(null);
    setBusyId(p.id);
    try {
      await api.proposalReject(p.id, reason.trim());
      toast(`已拒绝提案 ${p.id}`);
      setReason("");
      onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusyId(null);
    }
  };

  if (proposals.length === 0) {
    return (
      <Empty
        title="没有待批准的提案"
        hint="Agent 只能通过 quillbox_propose 登记清理提案；批准与拒绝由你在这里（或 qb approve）执行。"
      />
    );
  }

  return (
    <>
      <div className="toolbar">
        <span className="grow">
          {pending.length} 条待批准 · {decided.length} 条已裁决 · <b>Agent 只能提议，批准/拒绝由人决定</b>
        </span>
      </div>
      <div className="scroll">
        {pending.length > 0 && (
          <>
            <div className="list-head" style={{ gridTemplateColumns: "minmax(0, 1fr) auto auto" }}>
              <span>待批准提案</span>
              <span />
              <span />
            </div>
            <div className="list">
              {pending.map((p) => (
                <div
                  key={p.id}
                  className="row"
                  style={{ gridTemplateColumns: "minmax(0, 1fr) auto auto", cursor: "default" }}
                >
                  <div style={{ minWidth: 0 }}>
                    <div className="row-title">{kindLabel(p.kind)}</div>
                    <div className="row-sub">
                      {p.id} · {p.reason || "（未填写理由）"} · {shortTime(p.created_at)}
                      {p.args && p.args !== "{}" ? ` · ${p.args}` : ""}
                    </div>
                  </div>
                  <button
                    className="btn sm danger"
                    disabled={busyId === p.id}
                    onClick={() => setRejecting(p)}
                  >
                    拒绝
                  </button>
                  <button
                    className="btn sm primary"
                    disabled={busyId === p.id}
                    onClick={() => setApproving(p)}
                  >
                    批准…
                  </button>
                </div>
              ))}
            </div>
          </>
        )}

        {decided.length > 0 && (
          <>
            <div className="list-head" style={{ gridTemplateColumns: "minmax(0, 1fr) 80px" }}>
              <span>已裁决</span>
              <span>结果</span>
            </div>
            <div className="list">
              {decided.map((p) => (
                <div
                  key={p.id}
                  className="row"
                  style={{ gridTemplateColumns: "minmax(0, 1fr) 80px", cursor: "default" }}
                >
                  <div style={{ minWidth: 0 }}>
                    <div className="row-title">{kindLabel(p.kind)}</div>
                    <div className="row-sub">
                      {p.id} · {p.reason || "（未填写理由）"} · {p.decided_by || "—"} ·{" "}
                      {shortTime(p.decided_at)} · {p.result || "—"}
                    </div>
                  </div>
                  <span className={`chip ${p.status === "approved" ? "active" : "archived"}`}>
                    {STATUS_TEXT[p.status] ?? p.status}
                  </span>
                </div>
              ))}
            </div>
          </>
        )}
      </div>

      {approving && (
        <Modal
          title="批准并执行提案"
          danger
          okLabel="批准并执行"
          onOk={() => void approve(approving)}
          onCancel={() => setApproving(null)}
        >
          <p style={{ margin: "0 0 8px", fontSize: 13, color: "var(--ink-2)" }}>
            将立即执行：<b>{kindLabel(approving.kind)}</b>
          </p>
          <p style={{ margin: "0 0 8px", fontSize: 13, color: "var(--ink-2)" }}>
            提案理由：{approving.reason || "（未填写）"}
          </p>
          <p style={{ margin: 0, fontSize: 12, color: "var(--ink-3)" }}>
            批准会写入审计事件；移除类操作进入回收站（可恢复），永久清空回收站不可恢复。执行前如不放心，可先在 CLI 用 <code>qb gc</code> 预演核对。
          </p>
        </Modal>
      )}

      {rejecting && (
        <Modal
          title="拒绝提案"
          okLabel="拒绝"
          onOk={() => void reject(rejecting)}
          onCancel={() => {
            setRejecting(null);
            setReason("");
          }}
        >
          <p style={{ margin: "0 0 8px", fontSize: 13, color: "var(--ink-2)" }}>
            拒绝 <b>{kindLabel(rejecting.kind)}</b>（{rejecting.id}），可附一句理由：
          </p>
          <textarea
            aria-label="拒绝理由"
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            rows={2}
            style={{ width: "100%", boxSizing: "border-box" }}
            placeholder="例如：先别动，下周再清理"
          />
        </Modal>
      )}
    </>
  );
}
