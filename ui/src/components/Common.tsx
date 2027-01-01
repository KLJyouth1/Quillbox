import type { ReactNode } from "react";
import { BrandMark, Icon, type IconName } from "./Icon";
import { isMacPlatform } from "../utils/platform";

export function Empty({
  title,
  hint,
  icon,
  action,
}: {
  title: string;
  hint?: string;
  icon?: IconName;
  action?: ReactNode;
}) {
  return (
    <div className="empty">
      <div className="empty-inner">
        {icon && (
          <div className="empty-icon" aria-hidden="true">
            <Icon name={icon} size={22} />
          </div>
        )}
        <h2>{title}</h2>
        {hint && <p>{hint}</p>}
        {action && <div className="empty-action">{action}</div>}
      </div>
    </div>
  );
}

/** 仅用于非治理类系统提示；审批裁决与清理确认一律使用行内确认或停靠面板。 */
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
  recentProjects = [],
  onOpenRecent,
  hotkey,
  banner,
}: {
  onPick: () => void;
  onInit: () => void;
  error: string | null;
  recentProjects?: string[];
  onOpenRecent?: (path: string) => void;
  hotkey?: string;
  banner?: ReactNode;
}) {
  const modLabel = isMacPlatform() ? "⌘K" : "Ctrl K";
  return (
    <div className="welcome">
      <div className="welcome-card">
        {banner}
        <div className="welcome-head">
          <BrandMark size={52} />
          <div>
            <h1>Quillbox</h1>
            <p className="welcome-tagline">给 AI Agent 的文档收容箱与知识治理底座</p>
          </div>
        </div>

        <div className="principles">
          <div className="principle">
            <Icon name="shield" size={17} />
            <strong>只动 .quillbox</strong>
            <span>只在受管目录内写索引与回收，不改你的项目结构</span>
          </div>
          <div className="principle">
            <Icon name="file-text" size={17} />
            <strong>文件即事实</strong>
            <span>身份与来源写在文件里，索引损坏随时可重建</span>
          </div>
          <div className="principle">
            <Icon name="eye" size={17} />
            <strong>删除先预演审批</strong>
            <span>Agent 只能提议，移除与隔离先预演再由人批准</span>
          </div>
        </div>

        <div className="welcome-actions">
          <button className="btn primary lg" onClick={onPick}>
            <Icon name="folder" size={15} /> 打开已有项目
          </button>
          <button className="btn lg" onClick={onInit}>
            <Icon name="plus" size={15} /> 初始化新项目目录
          </button>
        </div>

        {error && (
          <div className="inline-alert danger" role="alert">
            <Icon name="alert" size={15} />
            <span>{error}</span>
          </div>
        )}

        {recentProjects.length > 0 && (
          <div className="recent-box">
            <div className="section-label">最近打开</div>
            <div className="recent-list">
              {recentProjects.map((p) => (
                <button
                  key={p}
                  className="recent-item"
                  onClick={() => onOpenRecent?.(p)}
                  title={p}
                >
                  <Icon name="folder" size={14} />
                  <span className="mono">{p}</span>
                  <Icon name="chevron-right" size={14} className="recent-arrow" />
                </button>
              ))}
            </div>
          </div>
        )}

        <div className="welcome-note">
          初始化只会创建 <code>.quillbox/</code> 与一段 <code>AGENTS.md</code> 约定，不会移动或修改现有文件。
          <div className="welcome-kbd">
            <kbd>{modLabel}</kbd> 打开命令面板
            {hotkey ? (
              <>
                {" "}· 全局唤起热键 <kbd>{hotkey}</kbd>
              </>
            ) : null}
          </div>
        </div>
      </div>
    </div>
  );
}
