import { useEffect, useState } from "react";
import { api, humanBytes, shortTime } from "../api";
import {
  KIND_LABEL,
  STATUS_LABEL,
  kindText,
  type Entry,
  type GcReport,
  type GuardReport,
  type PurgeReport,
  type Stray,
  type TrashItem,
} from "../types";
import { Empty, Modal } from "./Common";

type Toast = (msg: string, isError?: boolean) => void;

// ── 文件列表 ─────────────────────────────────────────────

export function FileList({
  entries,
  selectedId,
  onOpen,
}: {
  entries: Entry[];
  selectedId: string | null;
  onOpen: (id: string) => void;
}) {
  if (entries.length === 0) {
    return <Empty title="这里还没有文件" hint="Agent 产出的 md 与脚本被收编后会出现在这里。" />;
  }
  return (
    <div className="scroll">
      <div className="list-head">
        <span>标题</span>
        <span>类型</span>
        <span>状态</span>
        <span>剩余</span>
        <span>更新</span>
      </div>
      <div className="list">
        {entries.map((e) => (
          <button
            key={e.meta.id}
            className={e.meta.id === selectedId ? "row selected" : "row"}
            onClick={() => onOpen(e.meta.id)}
          >
            <div style={{ minWidth: 0 }}>
              <div className="row-title">{e.title}</div>
              <div className="row-sub">{e.rel_path}</div>
            </div>
            <span className="chip kind">{kindText(e.meta)}</span>
            <span className={`chip ${e.meta.status}`}>{STATUS_LABEL[e.meta.status]}</span>
            <span className={e.days_left !== null && e.days_left < 0 ? "row-cell right warn-text" : "row-cell right"}>
              {e.days_left === null ? "长期" : e.days_left < 0 ? `超期${Math.abs(e.days_left)}天` : `${e.days_left}天`}
            </span>
            <span className="row-cell right">{shortTime(e.meta.updated).slice(5, 16)}</span>
          </button>
        ))}
      </div>
    </div>
  );
}

// ── 游离产物 ─────────────────────────────────────────────

export function StrayPanel({
  strays,
  onChanged,
  toast,
}: {
  strays: Stray[];
  onChanged: () => void;
  toast: Toast;
}) {
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setPicked(new Set());
  }, [strays.length]);

  const toggle = (p: string) => {
    const next = new Set(picked);
    if (next.has(p)) next.delete(p);
    else next.add(p);
    setPicked(next);
  };

  const run = async (paths: string[]) => {
    if (paths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await api.adopt(paths, false);
      const skipped = r.skipped.length ? `，跳过 ${r.skipped.length} 个` : "";
      toast(`已收编 ${r.moved.length} 个文件${skipped}`);
      onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  if (strays.length === 0) {
    return <Empty title="项目根目录很干净" hint="没有发现游离的 md 或脚本产物。" />;
  }

  return (
    <>
      <div className="toolbar">
        <span className="grow">
          发现 {strays.length} 个游离产物 · 收编后写入 <code>.quillbox/</code> 并补齐身份，原路径会记在身份里
        </span>
        <button
          className="btn sm"
          onClick={() =>
            setPicked(picked.size === strays.length ? new Set() : new Set(strays.map((s) => s.rel_path)))
          }
        >
          {picked.size === strays.length ? "取消全选" : "全选"}
        </button>
        <button
          className="btn sm primary"
          disabled={busy || picked.size === 0}
          onClick={() => void run([...picked])}
        >
          收编所选（{picked.size}）
        </button>
        <button className="btn sm accent" disabled={busy} onClick={() => void run(strays.map((s) => s.rel_path))}>
          全部收编
        </button>
      </div>
      <div className="scroll">
        <div className="list">
          {strays.map((s) => (
            <button
              key={s.rel_path}
              className={picked.has(s.rel_path) ? "row selected" : "row"}
              onClick={() => toggle(s.rel_path)}
            >
              <div style={{ minWidth: 0 }}>
                <div className="row-title">{s.rel_path}</div>
                <div className="row-sub">{s.reason}</div>
              </div>
              <span className="chip kind">{KIND_LABEL[s.kind]}</span>
              <span className="chip">{s.has_identity ? "已有身份" : "无身份"}</span>
              <span className="row-cell right">{humanBytes(s.size)}</span>
              <span className="row-cell right">收编</span>
            </button>
          ))}
        </div>
      </div>
    </>
  );
}

// ── 回收站 ───────────────────────────────────────────────

export function TrashPanel({
  items,
  onChanged,
  toast,
}: {
  items: TrashItem[];
  onChanged: () => void;
  toast: Toast;
}) {
  const [busy, setBusy] = useState(false);
  const [preview, setPreview] = useState<PurgeReport | null>(null);

  const restore = async (id: string, toOrigin: boolean) => {
    setBusy(true);
    try {
      const to = await api.trashRestore(id, toOrigin);
      toast(`已恢复到 ${to}`);
      onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const askPurge = async () => {
    setBusy(true);
    try {
      setPreview(await api.trashPurge(0, false));
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const doPurge = async () => {
    setBusy(true);
    try {
      const r = await api.trashPurge(0, true);
      toast(`已清空 ${r.purged.length} 个文件，释放 ${humanBytes(r.freed)}`);
      setPreview(null);
      onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  if (items.length === 0) {
    return <Empty title="回收站是空的" hint="被清理的文件会先进入这里，随时可以恢复。" />;
  }

  return (
    <>
      <div className="toolbar">
        <span className="grow">共 {items.length} 个文件 · 删除前一律先入回收站，可恢复</span>
        <button className="btn sm danger" disabled={busy} onClick={() => void askPurge()}>
          清空回收站…
        </button>
      </div>
      <div className="scroll">
        <div className="list">
          {items.map((t) => (
            <div className="row" key={t.id} style={{ cursor: "default" }}>
              <div style={{ minWidth: 0 }}>
                <div className="row-title">{t.rel_path}</div>
                <div className="row-sub">
                  {t.meta.task || t.meta.id} · 删于 {shortTime(t.trashed_at)}
                </div>
              </div>
              <span className="chip kind">{kindText(t.meta)}</span>
              <span className="row-cell right">{humanBytes(t.size)}</span>
              <span className="row-cell right" style={{ gridColumn: "4 / span 2" }}>
                <button className="btn sm" disabled={busy} onClick={() => void restore(t.id, false)}>
                  恢复
                </button>{" "}
                {t.meta.origin && (
                  <button className="btn sm ghost" disabled={busy} onClick={() => void restore(t.id, true)}>
                    回原位
                  </button>
                )}
              </span>
            </div>
          ))}
        </div>
      </div>
      {preview && (
        <Modal
          title="确认清空回收站"
          danger
          okLabel={`永久删除 ${preview.purged.length} 个文件`}
          onOk={() => void doPurge()}
          onCancel={() => setPreview(null)}
        >
          <p style={{ margin: "0 0 8px" }}>
            即将永久删除 <b>{preview.purged.length}</b> 个文件，释放{" "}
            <b>{humanBytes(preview.freed)}</b>。此操作不可恢复。
          </p>
          <ul>
            {preview.purged.slice(0, 12).map(([p, b]) => (
              <li key={p}>
                {p} <span className="muted">({humanBytes(b)})</span>
              </li>
            ))}
            {preview.purged.length > 12 && <li>…另有 {preview.purged.length - 12} 个</li>}
          </ul>
        </Modal>
      )}
    </>
  );
}

// ── 磁盘守卫 ─────────────────────────────────────────────

export function GuardPanel({
  version,
  onChanged,
  toast,
}: {
  version: number;
  onChanged: () => void;
  toast: Toast;
}) {
  const [report, setReport] = useState<GuardReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [gcPreview, setGcPreview] = useState<GcReport | null>(null);
  const [cachePreview, setCachePreview] = useState<number | null>(null);

  useEffect(() => {
    api
      .guard()
      .then(setReport)
      .catch((e) => toast(String(e), true));
  }, [version]);

  const runTick = async () => {
    setBusy(true);
    try {
      const r = await api.tick();
      toast(r.marked.length ? `标记 ${r.marked.length} 个过期文件` : "没有需要标记的文件");
      onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const askGc = async () => {
    setBusy(true);
    try {
      setGcPreview(await api.gc(false));
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const doGc = async () => {
    setBusy(true);
    try {
      const r = await api.gc(true);
      toast(`已把 ${r.trashed.length} 个过期文件移入回收站`);
      setGcPreview(null);
      onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const askCache = async () => {
    setBusy(true);
    try {
      setCachePreview(await api.cacheClean(false));
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const doCache = async () => {
    setBusy(true);
    try {
      const freed = await api.cacheClean(true);
      toast(`缓存已清理，释放 ${humanBytes(freed)}`);
      setCachePreview(null);
      onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  if (!report) return <Empty title="正在读取磁盘状态…" />;

  const usedPct = 100 - report.free_pct;
  const level = report.level === "critical" ? "critical" : report.level === "warn" ? "warn" : "";

  return (
    <div className="scroll" style={{ padding: "20px 28px 40px" }}>
      <div style={{ maxWidth: 640 }}>
        <div className="card">
          <h3>
            磁盘水位{" "}
            <span className={level ? "chip expired" : "chip active"} style={{ marginLeft: 6 }}>
              {report.level === "critical" ? "告急" : report.level === "warn" ? "偏紧" : "正常"}
            </span>
          </h3>
          <div className={`meter ${level}`}>
            <i style={{ width: `${Math.min(100, Math.max(2, usedPct))}%` }} />
          </div>
          <div className="stat-row">
            <span>已用 {usedPct.toFixed(1)}%</span>
            <span>
              剩余 {humanBytes(report.disk_free)} / {humanBytes(report.disk_total)}
            </span>
          </div>
        </div>

        <div className="card">
          <h3>Quillbox 占用</h3>
          {report.dirs.map((d) => (
            <div className="stat-row" key={d.name}>
              <span>
                <code>{d.name}</code> <span className="muted">{d.files} 个文件</span>
              </span>
              <span>{humanBytes(d.bytes)}</span>
            </div>
          ))}
          <div className="stat-row" style={{ borderTop: "1px solid var(--line)", marginTop: 6, paddingTop: 6 }}>
            <span>合计</span>
            <b>{humanBytes(report.managed_bytes)}</b>
          </div>
        </div>

        <div className="card">
          <h3>可回收</h3>
          <div className="stat-row">
            <span>回收站文件</span>
            <span>{report.trash_files} 个</span>
          </div>
          <div className="stat-row">
            <span>重复内容分组</span>
            <span>
              {report.duplicate_groups} 组 / {humanBytes(report.duplicate_bytes)}
            </span>
          </div>
          <div className="stat-row">
            <span>缓存</span>
            <span>{humanBytes(report.reclaimable)}</span>
          </div>
          {report.advice.length > 0 && (
            <ul className="advice">
              {report.advice.map((a, i) => (
                <li key={i}>{a}</li>
              ))}
            </ul>
          )}
        </div>

        <div className="card">
          <h3>维护</h3>
          <div className="btn-row">
            <button className="btn sm" disabled={busy} onClick={() => void runTick()}>
              推进生命周期
            </button>
            <button className="btn sm" disabled={busy} onClick={() => void askGc()}>
              清理过期文件…
            </button>
            <button className="btn sm" disabled={busy} onClick={() => void askCache()}>
              清理缓存…
            </button>
          </div>
          <p className="muted" style={{ fontSize: 12, margin: "10px 0 0" }}>
            推进生命周期只会把到期文件标记为「过期」，不删任何东西；清理也一律先进回收站。
          </p>
        </div>
      </div>

      {gcPreview && (
        <Modal
          title="清理过期文件"
          okLabel={`移入回收站（${gcPreview.trashed.length}）`}
          okDisabled={gcPreview.trashed.length === 0}
          onOk={() => void doGc()}
          onCancel={() => setGcPreview(null)}
        >
          <p style={{ margin: "0 0 8px" }}>
            将把 <b>{gcPreview.trashed.length}</b> 个过期文件移入回收站（可恢复）。
          </p>
          <ul>
            {gcPreview.trashed.slice(0, 12).map((p) => (
              <li key={p}>{p}</li>
            ))}
            {gcPreview.trashed.length > 12 && <li>…另有 {gcPreview.trashed.length - 12} 个</li>}
          </ul>
          {gcPreview.skipped.length > 0 && (
            <p className="muted" style={{ fontSize: 13 }}>
              另有 {gcPreview.skipped.length} 个被跳过（仍被引用或未满清理期）。
            </p>
          )}
        </Modal>
      )}

      {cachePreview !== null && (
        <Modal
          title="清理缓存"
          okLabel={`删除缓存（${humanBytes(cachePreview)}）`}
          okDisabled={cachePreview === 0}
          onOk={() => void doCache()}
          onCancel={() => setCachePreview(null)}
        >
          <p style={{ margin: 0 }}>
            缓存目录 <code>.quillbox/cache</code> 里的内容可以随时重建，删除后释放{" "}
            <b>{humanBytes(cachePreview)}</b>。
          </p>
        </Modal>
      )}
    </div>
  );
}
