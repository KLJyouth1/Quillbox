import type { ProjectInfo } from "../types";

export type View =
  | { kind: "overview" }
  | { kind: "files"; status: string | null; expiredOnly: boolean }
  | { kind: "strays" }
  | { kind: "trash" }
  | { kind: "guard" }
  | { kind: "proposals" };

export function Sidebar({
  view,
  onView,
  counts,
  expiredCount,
  strayCount,
  trashCount,
  pendingProposals,
  project,
}: {
  view: View;
  onView: (v: View) => void;
  counts: Record<string, number>;
  expiredCount: number;
  strayCount: number;
  trashCount: number;
  pendingProposals: number;
  project: ProjectInfo;
}) {
  const total =
    (counts.draft ?? 0) +
    (counts.active ?? 0) +
    (counts.stale ?? 0) +
    (counts.archived ?? 0) +
    (counts.superseded ?? 0);
  const isFiles = (status: string | null, expired = false) =>
    view.kind === "files" && view.status === status && view.expiredOnly === expired;

  const item = (
    key: string,
    label: string,
    dot: string,
    count: number | undefined,
    active: boolean,
    onClick: () => void,
    hot = false,
  ) => (
    <button
      key={key}
      className={active ? "nav-item active" : "nav-item"}
      onClick={onClick}
    >
      <span className={`nav-dot ${dot}`} />
      {label}
      {count !== undefined && (
        <span className={hot && count > 0 ? "nav-count hot" : "nav-count"}>{count}</span>
      )}
    </button>
  );

  return (
    <aside className="sidebar">
      <div className="brand">
        <span className="brand-mark">Q</span>
        <span className="brand-name">Quillbox</span>
        <span className="brand-sub">v0.1</span>
      </div>

      <div className="nav-group">
        {item("overview", "总览", "overview", undefined, view.kind === "overview", () =>
          onView({ kind: "overview" }),
        )}
      </div>

      <div className="nav-group">
        <div className="nav-label">文档</div>
        {item("all", "全部", "archived", total, isFiles(null), () =>
          onView({ kind: "files", status: null, expiredOnly: false }),
        )}
        {item("draft", "草稿", "draft", counts.draft ?? 0, isFiles("draft"), () =>
          onView({ kind: "files", status: "draft", expiredOnly: false }),
        )}
        {item("active", "生效", "active", counts.active ?? 0, isFiles("active"), () =>
          onView({ kind: "files", status: "active", expiredOnly: false }),
        )}
        {item("expired", "已过期", "stale", expiredCount, isFiles(null, true), () =>
          onView({ kind: "files", status: null, expiredOnly: true }),
        )}
        {item("archived", "归档", "archived", counts.archived ?? 0, isFiles("archived"), () =>
          onView({ kind: "files", status: "archived", expiredOnly: false }),
        )}
        {item("superseded", "已替代", "superseded", counts.superseded ?? 0, isFiles("superseded"), () =>
          onView({ kind: "files", status: "superseded", expiredOnly: false }),
        )}
      </div>

      <div className="nav-group">
        <div className="nav-label">收容</div>
        {item("strays", "游离产物", "stray", strayCount, view.kind === "strays", () =>
          onView({ kind: "strays" }),
        )}
        {item("trash", "回收站", "trash", trashCount, view.kind === "trash", () =>
          onView({ kind: "trash" }),
        )}
      </div>

      <div className="nav-group">
        <div className="nav-label">治理</div>
        {item("proposals", "待批准提案", "guard", pendingProposals, view.kind === "proposals", () =>
          onView({ kind: "proposals" }),
          true,
        )}
      </div>

      <div className="nav-group">
        <div className="nav-label">系统</div>
        {item("guard", "磁盘守卫", "guard", undefined, view.kind === "guard", () =>
          onView({ kind: "guard" }),
        )}
      </div>

      <div className="sidebar-foot">{project.root}</div>
    </aside>
  );
}
