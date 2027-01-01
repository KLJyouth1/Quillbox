import { useCallback, useEffect, useState } from "react";
import { api, humanBytes, shortTime } from "../api";
import { Icon } from "./Icon";

type Toast = (msg: string, isError?: boolean) => void;

export function renderSkippedText(skipped: unknown): string[] {
  if (skipped === null || skipped === undefined) return [];
  if (typeof skipped === "number") return skipped > 0 ? [`另有 ${skipped} 项被跳过`] : [];
  if (typeof skipped === "string") return skipped ? [skipped] : [];
  if (Array.isArray(skipped)) {
    return skipped.map((s) => {
      if (typeof s === "string") return s;
      if (s && typeof s === "object") {
        const o = s as Record<string, unknown>;
        const p = String(o.path ?? o.rel_path ?? o.name ?? "");
        const r = String(o.reason ?? "");
        return r ? `${p}：${r}` : p;
      }
      return String(s);
    });
  }
  return [String(skipped)];
}

function pathList(items: unknown): Array<{ path: string; bytes: number }> {
  if (!Array.isArray(items)) return [];
  return items.map((it) => {
    if (typeof it === "string") return { path: it, bytes: 0 };
    const o = (it ?? {}) as Record<string, unknown>;
    return {
      path: String(o.path ?? o.rel_path ?? ""),
      bytes: Number(o.bytes ?? 0),
    };
  });
}

export function DiskBatchesPanel({
  toast,
  onRestored,
}: {
  toast: Toast;
  onRestored: () => Promise<void> | void;
}) {
  const [batches, setBatches] = useState<Array<{ batch_id: string; created_at: string; items_count: number; bytes: number }>>([]);
  const [loading, setLoading] = useState(false);
  const [previews, setPreviews] = useState<Record<string, Record<string, any>>>({});
  const [results, setResults] = useState<Record<string, Record<string, any>>>({});
  const [confirmId, setConfirmId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const r = await api.diskEnvBatches();
      setBatches(r.batches ?? []);
    } catch (e) {
      toast(String(e), true);
    } finally {
      setLoading(false);
    }
  }, [toast]);

  useEffect(() => {
    void load();
  }, [load]);

  const preview = async (batchId: string) => {
    if (previews[batchId]) {
      setPreviews((prev) => {
        const next = { ...prev };
        delete next[batchId];
        return next;
      });
      return;
    }
    setBusyId(batchId);
    try {
      const r = await api.diskRestoreEnv(batchId, false);
      setPreviews((prev) => ({ ...prev, [batchId]: r }));
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusyId(null);
    }
  };

  const restore = async (batchId: string) => {
    setBusyId(batchId);
    try {
      const r = await api.diskRestoreEnv(batchId, true);
      setResults((prev) => ({ ...prev, [batchId]: r }));
      setConfirmId(null);
      setPreviews((prev) => {
        const next = { ...prev };
        delete next[batchId];
        return next;
      });
      toast(`已恢复 ${r.restored_count ?? pathList(r.restored).length} 个目录（${humanBytes(Number(r.bytes ?? 0))}）`);
      await load();
      await onRestored();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="subpanel-stack">
      <div className="info-banner">
        <Icon name="info" size={15} />
        <span>
          清理目录通过同盘 rename 移入 <code>.quillbox/trash/env-*</code> 隔离区。在此按批次恢复会移回原位置，不会覆盖已存在的同名目录。
        </span>
      </div>

      <div className="row-between">
        <span className="muted small">{loading ? "正在读取隔离批次…" : `共 ${batches.length} 个隔离批次`}</span>
        <button className="btn sm" onClick={() => void load()} disabled={loading}>
          <Icon name="refresh" size={13} /> 刷新批次
        </button>
      </div>

      {!loading && batches.length === 0 && (
        <div className="card muted">当前没有可恢复的环境隔离批次。通过「空间账本」批准清理提案后，隔离目录会出现在这里。</div>
      )}

      {batches.map((b) => {
        const pv = previews[b.batch_id];
        const rs = results[b.batch_id];
        return (
          <div className="card batch-card" key={b.batch_id}>
            <div className="row-between wrap-sm">
              <div className="row-gap wrap-sm">
                <strong className="mono">{b.batch_id}</strong>
                <span className="muted small">{shortTime(b.created_at)}</span>
                <span className="chip tiny neutral">{b.items_count} 个目录</span>
                <span className="mono small">{humanBytes(b.bytes)}</span>
              </div>
              <div className="btn-row">
                <button className="btn xs" disabled={busyId === b.batch_id} onClick={() => void preview(b.batch_id)}>
                  {pv ? "收起预览" : "预览恢复"}
                </button>
                <button
                  className="btn xs primary"
                  disabled={busyId === b.batch_id}
                  onClick={() => setConfirmId(b.batch_id)}
                >
                  确认恢复
                </button>
              </div>
            </div>

            {confirmId === b.batch_id && (
              <div className="inline-confirm block-panel" style={{ marginTop: 8 }}>
                <strong>确认恢复到原位置？（batch: {b.batch_id}）</strong>
                <div className="btn-row" style={{ marginTop: 6 }}>
                  <button className="btn xs danger-solid" disabled={busyId === b.batch_id} onClick={() => void restore(b.batch_id)}>
                    确认执行恢复
                  </button>
                  <button className="btn xs ghost" onClick={() => setConfirmId(null)}>
                    取消
                  </button>
                </div>
              </div>
            )}

            {pv && (
              <div className="batch-detail">
                <div className="tiny-label">预览将恢复（dry-run，{pathList(pv.will_restore).length} 项）</div>
                {pathList(pv.will_restore).map((w) => (
                  <div className="mono small" key={w.path}>
                    {w.path} {w.bytes > 0 ? `· ${humanBytes(w.bytes)}` : ""}
                  </div>
                ))}
                {renderSkippedText(pv.skipped).map((s, i) => (
                  <div className="small muted" key={i}>跳过：{s}</div>
                ))}
              </div>
            )}

            {rs && (
              <div className="batch-detail receipt-mini">
                <div className="row-gap">
                  <Icon name="check-circle" size={14} />
                  <strong>恢复回执：已恢复 {rs.restored_count ?? pathList(rs.restored).length} 项，共 {humanBytes(Number(rs.bytes ?? 0))}</strong>
                </div>
                {pathList(rs.restored).map((w) => (
                  <div className="mono small" key={w.path}>已恢复 {w.path}</div>
                ))}
                {renderSkippedText(rs.skipped).map((s, i) => (
                  <div className="small warn-text" key={i}>跳过：{s}</div>
                ))}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
