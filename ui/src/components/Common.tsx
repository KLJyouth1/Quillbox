import type { ReactNode } from "react";

export function Empty({ title, hint }: { title: string; hint?: string }) {
  return (
    <div className="empty">
      <div>
        <h2>{title}</h2>
        {hint && <p>{hint}</p>}
      </div>
    </div>
  );
}

export function Modal({
  title,
  children,
  okLabel = "确定",
  danger = false,
  okDisabled = false,
  onOk,
  onCancel,
}: {
  title: string;
  children: ReactNode;
  okLabel?: string;
  danger?: boolean;
  okDisabled?: boolean;
  onOk: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="modal-backdrop" onClick={onCancel}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h2>{title}</h2>
        {children}
        <div className="btn-row">
          <button className="btn ghost" onClick={onCancel}>
            取消
          </button>
          <button
            className={danger ? "btn danger" : "btn primary"}
            disabled={okDisabled}
            onClick={onOk}
          >
            {okLabel}
          </button>
        </div>
      </div>
    </div>
  );
}

export function Welcome({
  onPick,
  onInit,
  error,
}: {
  onPick: () => void;
  onInit: () => void;
  error: string | null;
}) {
  return (
    <div className="welcome">
      <div className="welcome-box">
        <div className="brand-mark" style={{ width: 44, height: 44, fontSize: 20, margin: "0 auto", borderRadius: 12 }}>
          Q
        </div>
        <h1>Quillbox</h1>
        <p>给 Agent 时代的文档收容箱与项目知识库。</p>
        <div className="btn-row">
          <button className="btn primary" onClick={onPick}>
            打开项目
          </button>
          <button className="btn" onClick={onInit}>
            在所选文件夹初始化
          </button>
        </div>
        {error && (
          <p className="warn-text" style={{ marginTop: 16 }}>
            {error}
          </p>
        )}
        <div className="welcome-note">
          打开一个已含 <code>.quillbox/</code> 的项目，或选一个空文件夹初始化。
          <br />
          初始化只会创建 <code>.quillbox/</code> 与一段 <code>AGENTS.md</code> 约定，不动你的任何文件。
        </div>
      </div>
    </div>
  );
}
