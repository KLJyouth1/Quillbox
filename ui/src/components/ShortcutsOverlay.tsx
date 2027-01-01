import { Icon } from "./Icon";
import { isMacPlatform } from "../utils/platform";

const GROUPS: Array<{ title: string; rows: Array<[string, string]> }> = [
  {
    title: "全局与面板",
    rows: [
      ["打开命令面板", "modK"],
      ["Context 侧栏开关", "Ctrl B"],
      ["Inspector 开关", "Ctrl Alt B"],
      ["底部面板开关", "Ctrl J"],
      ["保存文档", "modS"],
      ["快捷键帮助", "?"],
    ],
  },
  {
    title: "导航与和弦",
    rows: [
      ["今日", "G H"],
      ["审批", "G A"],
      ["检索", "G S"],
      ["文档 / Doctor", "G F / G D"],
      ["磁盘 / 时间线", "G L / G T"],
      ["图谱 / 设置", "G G / G P"],
      ["跳到检索框", "/"],
    ],
  },
  {
    title: "列表与预览",
    rows: [
      ["上一条 / 下一条", "K / J"],
      ["打开当前项", "Enter"],
      ["Peek 浮层预览", "Space"],
      ["逐级关闭 / 返回", "Esc"],
    ],
  },
  {
    title: "审批裁决",
    rows: [
      ["批准并执行", "1"],
      ["合并多选重复提案", "2"],
      ["退回（内联理由）", "3"],
      ["搁置 24 小时", "H"],
      ["勾选已核对预演", "Space"],
      ["多选当前提案", "X"],
    ],
  },
];

export function ShortcutsOverlay({ onClose }: { onClose: () => void }) {
  const isMac = isMacPlatform();
  const fmt = (k: string) =>
    k === "modK" ? (isMac ? "⌘ K" : "Ctrl K") : k === "modS" ? (isMac ? "⌘ S" : "Ctrl S") : k;

  return (
    <div
      className="overlay-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="shortcuts-box" role="dialog" aria-label="快捷键帮助">
        <div className="shortcuts-head">
          <Icon name="keyboard" size={17} />
          <h2>键盘快捷键</h2>
          <span className="muted small">焦点在输入框内时不会触发单键快捷键</span>
          <button className="icon-btn" onClick={onClose} aria-label="关闭快捷键帮助">
            <Icon name="x" size={15} />
          </button>
        </div>
        <div className="shortcuts-grid">
          {GROUPS.map((g) => (
            <div className="shortcut-group" key={g.title}>
              <div className="section-label">{g.title}</div>
              {g.rows.map(([label, k]) => (
                <div className="shortcut-row" key={label}>
                  <span>{label}</span>
                  <span className="keys">
                    {fmt(k)
                      .split(" / ")
                      .map((grp, gi) => (
                        <span key={gi} className="keys-grp">
                          {gi > 0 && <span className="muted"> / </span>}
                          {grp
                            .split(" ")
                            .filter(Boolean)
                            .map((part, pi) => (
                              <kbd key={pi}>{part}</kbd>
                            ))}
                        </span>
                      ))}
                  </span>
                </div>
              ))}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
