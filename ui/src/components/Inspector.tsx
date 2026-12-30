import { useEffect, useState } from "react";
import { api, humanBytes, shortTime } from "../api";
import {
  SOURCE_LABEL,
  STATUS_LABEL,
  kindText,
  type Entry,
  type EventItem,
} from "../types";

export function Inspector({
  entry,
  busy,
  onSetStatus,
  onArchive,
  onTrash,
  onReveal,
}: {
  entry: Entry;
  busy: boolean;
  onSetStatus: (status: string) => void;
  onArchive: () => void;
  onTrash: () => void;
  onReveal: () => void;
}) {
  const [events, setEvents] = useState<EventItem[]>([]);
  const id = entry.meta.id;

  useEffect(() => {
    let alive = true;
    api
      .events(id, 12)
      .then((e) => alive && setEvents(e))
      .catch(() => alive && setEvents([]));
    return () => {
      alive = false;
    };
  }, [id, entry.meta.status, entry.meta.updated]);

  const m = entry.meta;
  const days =
    entry.days_left === null
      ? "长期保留"
      : entry.days_left < 0
        ? `已超期 ${Math.abs(entry.days_left)} 天`
        : `剩 ${entry.days_left} 天`;

  return (
    <aside className="inspector">
      <div className="section">
        <h2 className="panel-title">身份</h2>
        <div className="btn-row" style={{ marginBottom: 12 }}>
          <span className={`chip ${m.status}`}>{STATUS_LABEL[m.status]}</span>
          <span className="chip kind">{kindText(m)}</span>
          {entry.days_left !== null && entry.days_left < 0 && (
            <span className="chip expired">已超期</span>
          )}
          {entry.refs > 0 && <span className="chip">被引用 {entry.refs}</span>}
        </div>
        <dl className="kv">
          <dt>来源</dt>
          <dd>{SOURCE_LABEL[m.source] ?? m.source}</dd>
          <dt>任务</dt>
          <dd>{m.task || "—"}</dd>
          <dt>会话</dt>
          <dd className="mono">{m.session || "—"}</dd>
          <dt>创建</dt>
          <dd>{shortTime(m.created)}</dd>
          <dt>更新</dt>
          <dd>{shortTime(m.updated)}</dd>
          <dt>生命周期</dt>
          <dd>{days}</dd>
          <dt>大小</dt>
          <dd>{humanBytes(entry.size)}</dd>
          <dt>标签</dt>
          <dd>{m.tags.length ? m.tags.join(" · ") : "—"}</dd>
          <dt>原路径</dt>
          <dd className="mono">{m.origin || "—"}</dd>
          <dt>ID</dt>
          <dd className="mono">{m.id}</dd>
          <dt>内容指纹</dt>
          <dd className="mono">{m.hash ? m.hash.slice(0, 16) : "—"}</dd>
        </dl>
      </div>

      <div className="section">
        <h2 className="panel-title">操作</h2>
        <div className="btn-row">
          <button
            className="btn sm"
            disabled={busy || m.status === "active"}
            onClick={() => onSetStatus("active")}
          >
            设为生效
          </button>
          <button
            className="btn sm"
            disabled={busy || m.status === "draft"}
            onClick={() => onSetStatus("draft")}
          >
            退回草稿
          </button>
          <button
            className="btn sm"
            disabled={busy || m.status === "archived"}
            onClick={onArchive}
          >
            归档
          </button>
          <button className="btn sm" disabled={busy} onClick={onReveal}>
            复制路径
          </button>
          <button className="btn sm danger" disabled={busy} onClick={onTrash}>
            移入回收站
          </button>
        </div>
      </div>

      <div className="section">
        <h2 className="panel-title">审计</h2>
        {events.length === 0 ? (
          <p className="muted" style={{ fontSize: 13, margin: 0 }}>
            暂无记录
          </p>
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
    </aside>
  );
}
