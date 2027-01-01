import { useEffect, useState } from "react";
import { api, humanBytes, shortTime } from "../api";
import {
  SOURCE_LABEL,
  STATUS_LABEL,
  kindText,
  type Entry,
  type EventItem,
} from "../types";
import { copyText } from "../utils/format";
import { Icon } from "./Icon";

type Toast = (msg: string, isError?: boolean) => void;

export function Inspector({
  entry,
  onChanged,
  onOpenGraph,
  onTrashed,
  fullPath,
  toast,
}: {
  entry: Entry;
  onChanged: () => Promise<void> | void;
  onOpenGraph: (id: string) => void;
  onTrashed?: (id: string) => void;
  fullPath?: string;
  toast: Toast;
}) {
  const [events, setEvents] = useState<EventItem[]>([]);
  const [busy, setBusy] = useState(false);
  const [confirmTrash, setConfirmTrash] = useState(false);
  const [tick, setTick] = useState(0);

  const id = entry.meta.id;
  const m = entry.meta;

  useEffect(() => {
    setConfirmTrash(false);
  }, [id]);

  useEffect(() => {
    let alive = true;
    api
      .events(id, 12)
      .then((e) => {
        if (alive) setEvents(e);
      })
      .catch(() => {
        if (alive) setEvents([]);
      });
    return () => {
      alive = false;
    };
  }, [id, m.status, m.updated, tick]);

  const days =
    entry.days_left === null
      ? "长期保留"
      : entry.days_left < 0
        ? `已超期 ${Math.abs(entry.days_left)} 天`
        : `剩 ${entry.days_left} 天`;

  const run = async (fn: () => Promise<unknown>, okMsg: string) => {
    if (busy) return;
    setBusy(true);
    try {
      await fn();
      toast(okMsg);
      setTick((t) => t + 1);
      await onChanged();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const statusOptions = ["draft", "active", "archived", "superseded"];

  return (
    <div className="insp-top doc-inspector">
      <div className="ctx-section">
        <div className="section-label">属性</div>
        <div className="chip-row" style={{ marginBottom: 8 }}>
          <span className={`chip tiny ${m.status}`}>{STATUS_LABEL[m.status] ?? m.status}</span>
          <span className="chip tiny kind">{kindText(m)}</span>
          {m.quarantine && <span className="chip tiny warn">隔离中</span>}
          {m.never_inject && <span className="chip tiny neutral">永不注入</span>}
          {entry.days_left !== null && entry.days_left < 0 && (
            <span className="chip tiny danger">已超期</span>
          )}
        </div>

        <div className="path-copy-row" title={fullPath ?? entry.rel_path}>
          <span className="mono ellipsis">{entry.rel_path}</span>
          <button
            className="icon-btn tiny"
            aria-label="复制路径"
            title="复制路径"
            onClick={() => {
              void copyText(entry.rel_path).then(() => toast("已复制路径"));
            }}
          >
            <Icon name="copy" size={12} />
          </button>
        </div>

        <dl className="kv" style={{ marginTop: 8 }}>
          <dt>大小</dt>
          <dd className="mono">{humanBytes(entry.size)}</dd>
          <dt>被引</dt>
          <dd>{entry.refs} 次</dd>
          <dt>创建</dt>
          <dd>{shortTime(m.created)}</dd>
          <dt>更新</dt>
          <dd>{shortTime(m.updated)}</dd>
          <dt>生命周期</dt>
          <dd className={entry.days_left !== null && entry.days_left < 0 ? "warn-text" : ""}>{days}</dd>
          <dt>来源</dt>
          <dd>{SOURCE_LABEL[m.source] ?? m.source}{m.provenance ? ` · ${m.provenance}` : ""}</dd>
          <dt>标签</dt>
          <dd>{m.tags.length ? m.tags.join(" · ") : "—"}</dd>
          <dt>ID</dt>
          <dd className="mono">{m.id}</dd>
        </dl>
      </div>

      {(m.source_path || m.quarantine || m.verified_at) && (
        <div className="ctx-section">
          <div className="section-label">源新鲜度</div>
          {m.source_path && (
            <div className="kv">
              <dt>源文件</dt>
              <dd className="mono">{m.source_path}</dd>
            </div>
          )}
          <div className="small muted" style={{ margin: "4px 0" }}>
            {m.verified_at ? `上次人工核对：${shortTime(m.verified_at)}` : "尚未人工核对源哈希"}
          </div>
          <div className="btn-row">
            <button
              className="btn xs"
              disabled={busy}
              onClick={() =>
                void run(
                  () => api.reviewRelease(m.id, { verifySource: true }),
                  `已人工核对源：${entry.title}`,
                )
              }
            >
              人工核对源
            </button>
            {m.quarantine && (
              <button
                className="btn xs primary"
                disabled={busy}
                onClick={() =>
                  void run(
                    () =>
                      api.reviewRelease(m.id, {
                        clearQuarantine: true,
                        verifySource: true,
                        extendTtl: true,
                      }),
                    `已放行出隔离区：${entry.title}`,
                  )
                }
              >
                放行出隔离区
              </button>
            )}
          </div>
        </div>
      )}

      <div className="ctx-section">
        <div className="section-label">治理动作</div>
        <label className="inline-label" style={{ display: "flex", width: "100%", marginBottom: 8 }}>
          状态
          <select
            className="sel sm grow"
            aria-label="修改文档状态"
            value={m.status}
            disabled={busy}
            onChange={(e) => {
              const next = e.target.value;
              void run(() => api.setStatus(m.id, next), `状态已更新为 ${STATUS_LABEL[next] ?? next}`);
            }}
          >
            {!statusOptions.includes(m.status) && (
              <option value={m.status} disabled>
                {STATUS_LABEL[m.status] ?? m.status}
              </option>
            )}
            <option value="draft">草稿</option>
            <option value="active">生效</option>
            <option value="archived">归档</option>
            <option value="superseded">已替代</option>
          </select>
        </label>

        <label className="check-row">
          <input
            type="checkbox"
            checked={Boolean(m.never_inject)}
            disabled={busy}
            onChange={(e) =>
              void run(
                () => api.reviewRelease(m.id, { neverInject: e.target.checked }),
                e.target.checked ? "已设为永不注入" : "已取消永不注入",
              )
            }
          />
          <span>永不注入（检索默认排除）</span>
        </label>

        <div className="btn-row" style={{ marginTop: 10 }}>
          <button className="btn xs" onClick={() => onOpenGraph(m.id)}>
            <Icon name="graph" size={12} /> 以本文为中心看局部图
          </button>
          <button
            className="btn xs"
            disabled={busy || m.status === "archived"}
            onClick={() => void run(() => api.archive(m.id), "已归档")}
          >
            <Icon name="archive" size={12} /> 归档
          </button>
          {!confirmTrash ? (
            <button className="btn xs danger" disabled={busy} onClick={() => setConfirmTrash(true)}>
              <Icon name="trash" size={12} /> 移入回收站
            </button>
          ) : null}
        </div>

        {confirmTrash && (
          <div className="inline-confirm danger">
            <div className="small">确认移入回收站？文件保留身份与审计记录，可随时恢复。</div>
            <div className="btn-row" style={{ marginTop: 6 }}>
              <button
                className="btn xs danger-solid"
                disabled={busy}
                onClick={() => {
                  void run(() => api.trashFile(m.id), "已移入回收站").then(() => {
                    setConfirmTrash(false);
                    onTrashed?.(m.id);
                  });
                }}
              >
                确认移入
              </button>
              <button className="btn xs ghost" onClick={() => setConfirmTrash(false)}>
                取消
              </button>
            </div>
          </div>
        )}
      </div>

      <div className="ctx-section">
        <div className="section-label">最近事件</div>
        {events.length === 0 ? (
          <p className="muted small" style={{ margin: 0 }}>暂无记录</p>
        ) : (
          <div className="events">
            {events.map((e, i) => (
              <div className="event" key={`${e.at}-${i}`}>
                <time>{shortTime(e.at).slice(5)}</time>
                <span>
                  <b>{e.action}</b> {e.detail}
                </span>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
