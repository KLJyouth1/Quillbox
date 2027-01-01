import { useEffect, useState } from "react";
import { api, humanBytes, shortTime } from "../api";
import {
  KIND_LABEL,
  STATUS_LABEL,
  kindText,
  type AdoptReport,
  type Entry,
  type GcReport,
  type GuardReport,
  type PurgeReport,
  type Stray,
  type TrashItem,
} from "../types";
import { Empty } from "./Common";
import { Icon } from "./Icon";

type Toast = (msg: string, isError?: boolean) => void;

export function FileList({
  entries,
  selectedId,
  activeIndex,
  onSelect,
  onOpen,
}: {
  entries: Entry[];
  selectedId: string | null;
  activeIndex?: number;
  onSelect: (id: string) => void;
  onOpen: (id: string) => void;
}) {
  if (entries.length === 0) {
    return <Empty icon="files" title="这里还没有匹配的文件" hint="调整上方筛选条件，或点击「同步索引」重新扫描受管目录。" />;
  }
  return (
    <div className="file-list-wrap">
      <div className="file-table-head">
        <span>标题 / 路径</span>
        <span>类型</span>
        <span>状态</span>
        <span className="right">剩余</span>
        <span className="right">大小</span>
        <span className="right">更新</span>
      </div>
      <div className="file-rows" role="list">
        {entries.map((e, i) => {
          const active = activeIndex !== undefined ? activeIndex === i : e.meta.id === selectedId;
          return (
            <div
              key={e.meta.id}
              role="listitem"
              data-active={active ? "true" : undefined}
              className={`file-row${active ? " active" : ""}${selectedId === e.meta.id ? " selected" : ""}`}
              onClick={() => onSelect(e.meta.id)}
              onDoubleClick={() => onOpen(e.meta.id)}
              title="单击查看属性（右侧 Inspector），双击或按 Enter 打开全文"
            >
              <div className="file-name-cell">
                <Icon
                  name={e.meta.kind === "script" ? "terminal" : e.meta.kind === "card" ? "bookmark" : "file-text"}
                  size={14}
                />
                <div className="file-name-text">
                  <div className="ellipsis strong">{e.title || e.rel_path}</div>
                  <div className="mono tiny-muted ellipsis">{e.rel_path}</div>
                </div>
              </div>
              <span className="chip tiny kind">{kindText(e.meta)}</span>
              <span className={`chip tiny ${e.meta.status}`}>{STATUS_LABEL[e.meta.status] ?? e.meta.status}</span>
              <span className={`mono small right ${e.days_left !== null && e.days_left < 0 ? "warn-text" : "muted"}`}>
                {e.days_left === null ? "长期" : e.days_left < 0 ? `超期${Math.abs(e.days_left)}天` : `${e.days_left}天`}
              </span>
              <span className="mono small right muted">{humanBytes(e.size)}</span>
              <span className="mono small right muted">
                {shortTime(e.meta.updated).slice(5, 16)}
                <button
                  className="btn xs row-actions inline-open"
                  onClick={(ev) => {
                    ev.stopPropagation();
                    onOpen(e.meta.id);
                  }}
                >
                  打开
                </button>
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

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
  const [report, setReport] = useState<{ data: AdoptReport; label: string } | null>(null);

  useEffect(() => {
    setPicked(new Set());
  }, [strays]);

  const toggle = (p: string) => {
    setPicked((prev) => {
      const next = new Set(prev);
      if (next.has(p)) next.delete(p);
      else next.add(p);
      return next;
    });
  };

  const targetPaths = () =>
    picked.size > 0 ? [...picked] : strays.map((s) => s.rel_path);

  const run = async (paths: string[], dryRun: boolean) => {
    if (paths.length === 0 || busy) return;
    setBusy(true);
    try {
      const r = await api.adopt(paths, dryRun);
      setReport({ data: r, label: dryRun ? "收编预演（dry-run，未改动任何文件）" : "收编结果回执" });
      if (dryRun) {
        toast(`预演完成：可收编 ${r.moved.length} 个，跳过 ${r.skipped.length} 个`);
      } else {
        toast(`已收编 ${r.moved.length} 个文件${r.skipped.length ? `，跳过 ${r.skipped.length} 个` : ""}`);
        setPicked(new Set());
        onChanged();
      }
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const skippedList = (r: AdoptReport) =>
    r.skipped.map((s) =>
      Array.isArray(s)
        ? { path: String(s[0] ?? ""), reason: String(s[1] ?? "") }
        : { path: String((s as any)?.rel_path ?? (s as any)?.path ?? ""), reason: String((s as any)?.reason ?? "") },
    );

  return (
    <div className="panel-fill">
      <div className="toolbar slim">
        <span className="grow">
          发现 {strays.length} 个游离产物 · 收编后写入 <code>.quillbox/</code> 并补齐身份，疑似密钥会先拦截
        </span>
        <button
          className="btn xs"
          onClick={() =>
            setPicked(picked.size === strays.length && strays.length > 0 ? new Set() : new Set(strays.map((s) => s.rel_path)))
          }
        >
          {picked.size === strays.length && strays.length > 0 ? "取消全选" : "全选"}
        </button>
        <button className="btn sm" disabled={busy || strays.length === 0} onClick={() => void run(targetPaths(), true)}>
          <Icon name="eye" size={13} /> 预演收编 (dry_run)
        </button>
        <button
          className="btn sm"
          disabled={busy || picked.size === 0}
          onClick={() => void run([...picked], false)}
        >
          收编所选（{picked.size}）
        </button>
        <button
          className="btn sm accent"
          disabled={busy || strays.length === 0}
          onClick={() => void run(strays.map((s) => s.rel_path), false)}
        >
          全部收编
        </button>
      </div>

      {report && (
        <div className="inline-report">
          <div className="row-between">
            <strong>{report.label}</strong>
            <div className="btn-row">
              <span className="chip tiny ok">收编 {report.data.moved.length}</span>
              <span className="chip tiny neutral">跳过 {report.data.skipped.length}</span>
              <button className="icon-btn tiny" onClick={() => setReport(null)} aria-label="关闭收编结果">
                <Icon name="x" size={12} />
              </button>
            </div>
          </div>
          {report.data.moved.slice(0, 20).map((m) => (
            <div className="mono small rep-line" key={m.from}>
              {m.from} → {m.to}
            </div>
          ))}
          {skippedList(report.data).slice(0, 20).map((s, i) => {
            const secret = /密钥|凭据|secret|credential/i.test(s.reason);
            return (
              <div key={i} className={`small rep-line ${secret ? "secret-block" : "muted"}`}>
                <span className="mono">{s.path}</span> —{" "}
                {secret ? (
                  <>
                    <Icon name="shield" size={12} /> <strong>密钥保护拦截（原文件未动）</strong> · {s.reason}
                  </>
                ) : (
                  s.reason
                )}
              </div>
            );
          })}
        </div>
      )}

      <div className="view-scroll">
        {strays.length === 0 ? (
          <Empty icon="check-circle" title="项目根目录很干净" hint="没有发现游离的 md 或脚本产物。" />
        ) : (
          <div className="list">
            {strays.map((s) => (
              <label key={s.rel_path} className={`flat-check-row${picked.has(s.rel_path) ? " selected" : ""}`}>
                <input
                  type="checkbox"
                  checked={picked.has(s.rel_path)}
                  onChange={() => toggle(s.rel_path)}
                />
                <div className="grow" style={{ minWidth: 0 }}>
                  <div className="mono strong ellipsis">{s.rel_path}</div>
                  <div className="tiny-muted ellipsis">{s.reason}</div>
                </div>
                <span className="chip tiny kind">{KIND_LABEL[s.kind]}</span>
                <span className="chip tiny neutral">{s.has_identity ? "已有身份" : "无身份"}</span>
                <span className="mono small muted">{humanBytes(s.size)}</span>
              </label>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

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

  return (
    <div className="panel-fill">
      <div className="toolbar slim">
        <span className="grow">共 {items.length} 个文件 · 删除一律先入回收站，永久清空必须二次确认</span>
        <button className="btn sm danger" disabled={busy || items.length === 0} onClick={() => void askPurge()}>
          清空回收站…
        </button>
      </div>

      {preview && (
        <div className="inline-confirm danger block-panel">
          <strong>
            确认永久删除 {preview.purged.length} 个文件（释放 {humanBytes(preview.freed)}）？此操作不可恢复。
          </strong>
          <ul className="compact-list mono">
            {preview.purged.slice(0, 12).map(([p, b]) => (
              <li key={p}>
                {p} <span className="muted">({humanBytes(b)})</span>
              </li>
            ))}
            {preview.purged.length > 12 && <li>…另有 {preview.purged.length - 12} 个</li>}
          </ul>
          <div className="btn-row">
            <button className="btn sm danger-solid" disabled={busy} onClick={() => void doPurge()}>
              确认永久删除（yes=true）
            </button>
            <button className="btn sm ghost" onClick={() => setPreview(null)}>
              取消
            </button>
          </div>
        </div>
      )}

      <div className="view-scroll">
        {items.length === 0 ? (
          <Empty icon="trash" title="回收站是空的" hint="被清理的文件会先进入这里，随时可以恢复。" />
        ) : (
          <div className="list">
            {items.map((t) => (
              <div className="flat-row trash-row" key={t.id}>
                <div className="grow" style={{ minWidth: 0 }}>
                  <div className="mono strong ellipsis">{t.rel_path}</div>
                  <div className="tiny-muted ellipsis">
                    {t.meta.task || t.meta.id} · 删于 {shortTime(t.trashed_at)}
                  </div>
                </div>
                <span className="chip tiny kind">{kindText(t.meta)}</span>
                <span className="mono small muted">{humanBytes(t.size)}</span>
                <button className="btn xs" disabled={busy} onClick={() => void restore(t.id, false)}>
                  恢复
                </button>
                {t.meta.origin && (
                  <button className="btn xs ghost" disabled={busy} onClick={() => void restore(t.id, true)}>
                    回原位
                  </button>
                )}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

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
  }, [version, toast]);

  if (!report) return <Empty title="正在读取磁盘状态…" />;

  return (
    <div className="view-scroll page-pad">
      <div className="card">
        <div className="card-head">
          <h3>磁盘水位 · {report.level === "critical" ? "告急" : report.level === "warn" ? "偏紧" : "正常"}</h3>
          <span className="mono small">剩余 {humanBytes(report.disk_free)} / {humanBytes(report.disk_total)}</span>
        </div>
        <div className={`meter ${report.level === "critical" ? "critical" : report.level === "warn" ? "warn" : ""}`}>
          <i style={{ width: `${Math.min(100, Math.max(2, report.free_pct))}%` }} />
        </div>
        <div className="stat-row"><span>受管占用</span><span>{humanBytes(report.managed_bytes)}</span></div>
        <div className="stat-row"><span>可回收估算</span><span>{humanBytes(report.reclaimable)}</span></div>
        <div className="btn-row" style={{ marginTop: 10 }}>
          <button
            className="btn sm"
            disabled={busy}
            onClick={() => {
              setBusy(true);
              api.tick().then((r) => {
                toast(r.marked.length ? `标记 ${r.marked.length} 个过期文件` : "没有需要标记的文件");
                onChanged();
              }).catch((e) => toast(String(e), true)).finally(() => setBusy(false));
            }}
          >
            推进生命周期
          </button>
          <button
            className="btn sm"
            disabled={busy}
            onClick={() => {
              api.gc(false).then(setGcPreview).catch((e) => toast(String(e), true));
            }}
          >
            预演清理过期
          </button>
          <button
            className="btn sm"
            disabled={busy}
            onClick={() => {
              api.cacheClean(false).then(setCachePreview).catch((e) => toast(String(e), true));
            }}
          >
            预演清理缓存
          </button>
        </div>
      </div>

      {gcPreview && (
        <div className="inline-confirm block-panel">
          <strong>将把 {gcPreview.trashed.length} 个过期文件移入回收站（可恢复）</strong>
          <div className="btn-row" style={{ marginTop: 6 }}>
            <button
              className="btn sm primary"
              onClick={() => {
                setGcPreview(null);
                api.gc(true).then((r) => {
                  toast(`已把 ${r.trashed.length} 个过期文件移入回收站`);
                  onChanged();
                }).catch((e) => toast(String(e), true));
              }}
            >
              确认移入回收站
            </button>
            <button className="btn sm ghost" onClick={() => setGcPreview(null)}>取消</button>
          </div>
        </div>
      )}

      {cachePreview !== null && (
        <div className="inline-confirm block-panel">
          <strong>将删除 .quillbox/cache 内容，释放 {humanBytes(cachePreview)}</strong>
          <div className="btn-row" style={{ marginTop: 6 }}>
            <button
              className="btn sm primary"
              onClick={() => {
                setCachePreview(null);
                api.cacheClean(true).then((freed) => {
                  toast(`缓存已清理，释放 ${humanBytes(freed)}`);
                  onChanged();
                }).catch((e) => toast(String(e), true));
              }}
            >
              确认清理缓存
            </button>
            <button className="btn sm ghost" onClick={() => setCachePreview(null)}>取消</button>
          </div>
        </div>
      )}
    </div>
  );
}
