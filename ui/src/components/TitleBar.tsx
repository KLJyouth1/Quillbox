import { useEffect, useRef, useState } from "react";
import type { Density } from "../types";
import { BrandMark, Icon } from "./Icon";
import { isMacPlatform } from "../utils/platform";

export interface DoctorChipState {
  ran: boolean;
  ok?: boolean;
  errors?: number;
  warns?: number;
}

export function TitleBar({
  projectName,
  projectRoot,
  version,
  pendingCount,
  doctorState,
  density,
  onOpenPalette,
  onOpenProject,
  onGoApprovals,
  onGoDoctor,
  onToggleDensity,
  onOpenShortcuts,
}: {
  projectName: string;
  projectRoot: string;
  version?: string;
  pendingCount: number;
  doctorState: DoctorChipState;
  density: Density;
  onOpenPalette: () => void;
  onOpenProject: (init: boolean) => void;
  onGoApprovals: () => void;
  onGoDoctor: () => void;
  onToggleDensity: () => void;
  onOpenShortcuts: () => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const switchRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!menuOpen) return;
    const onDown = (e: MouseEvent) => {
      if (switchRef.current && !switchRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [menuOpen]);

  let doctorChip = (
    <span className="chip doctor-chip neutral">
      <i className="dot neutral" /> 未体检
    </span>
  );
  if (doctorState.ran) {
    if ((doctorState.errors ?? 0) > 0) {
      doctorChip = (
        <span className="chip doctor-chip danger">
          <i className="dot danger" /> 异常 {doctorState.errors}
        </span>
      );
    } else if ((doctorState.warns ?? 0) > 0) {
      doctorChip = (
        <span className="chip doctor-chip warn">
          <i className="dot warn" /> 警告 {doctorState.warns}
        </span>
      );
    } else {
      doctorChip = (
        <span className="chip doctor-chip ok">
          <i className="dot ok" /> 体检通过
        </span>
      );
    }
  }

  const modLabel = isMacPlatform() ? "⌘K" : "Ctrl K";

  return (
    <header className="titlebar">
      <div className="tb-left">
        <div className="tb-brand" title="Quillbox">
          <BrandMark size={22} />
          <span className="tb-brand-name">Quillbox</span>
          <span className="tb-ver">v{version || "0.1"}</span>
        </div>

        <div className="project-switcher" ref={switchRef}>
          <button
            className="project-switch-btn"
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            title={projectRoot}
            onClick={() => setMenuOpen((v) => !v)}
          >
            <i className="dot accent" />
            <span className="ps-name">{projectName}</span>
            <Icon name="chevron-down" size={13} />
          </button>
          {menuOpen && (
            <div className="project-menu" role="menu">
              <div className="pm-header">
                <div className="pm-title">{projectName}</div>
                <div className="pm-path mono">{projectRoot}</div>
              </div>
              <button
                role="menuitem"
                className="pm-item"
                onClick={() => {
                  setMenuOpen(false);
                  onOpenProject(false);
                }}
              >
                <Icon name="folder" size={14} /> 打开项目…
              </button>
              <button
                role="menuitem"
                className="pm-item"
                onClick={() => {
                  setMenuOpen(false);
                  onOpenProject(true);
                }}
              >
                <Icon name="plus" size={14} /> 初始化新项目目录…
              </button>
            </div>
          )}
        </div>
      </div>

      <button className="cmd-pill" onClick={onOpenPalette} title="打开命令面板（Ctrl+K / Ctrl+P）">
        <Icon name="search" size={14} />
        <span className="cmd-pill-text">搜索文档、跳转或执行命令…</span>
        <kbd>{modLabel}</kbd>
      </button>

      <div className="tb-right">
        <button
          className={pendingCount > 0 ? "tb-pill warn" : "tb-pill"}
          onClick={onGoApprovals}
          title="前往审批台（G A）"
        >
          <i className={`dot ${pendingCount > 0 ? "warn" : "neutral"}`} />
          待审 {pendingCount}
        </button>
        <button
          className="tb-pill doctor-wrap"
          onClick={onGoDoctor}
          title={doctorState.ran ? "查看 Doctor 体检报告（G D）" : "本次会话尚未体检，点击运行只读体检"}
        >
          {doctorChip}
        </button>
        <button
          className="icon-btn"
          onClick={onToggleDensity}
          title={density === "compact" ? "切换为舒适密度（42px）" : "切换为紧凑密度（36px）"}
          aria-label="切换密度"
        >
          <Icon name="rows" size={15} />
        </button>
        <button
          className="icon-btn"
          onClick={onOpenShortcuts}
          title="键盘快捷键（?）"
          aria-label="快捷键帮助"
        >
          <span className="kbd-q">?</span>
        </button>
      </div>
    </header>
  );
}
