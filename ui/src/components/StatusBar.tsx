import { humanBytes } from "../api";
import type { StatusOverview } from "../types";

export function StatusBar({
  root,
  overview,
  docCount,
  strayCount,
  pendingCount,
  onGoFiles,
  onGoStrays,
  onGoApprovals,
  onGoReview,
  onGoDisk,
  onSync,
  onGoSettings,
}: {
  root: string;
  overview: StatusOverview | null;
  docCount: number;
  strayCount: number;
  pendingCount: number;
  onGoFiles: () => void;
  onGoStrays: () => void;
  onGoApprovals: () => void;
  onGoReview: () => void;
  onGoDisk: () => void;
  onSync: () => void;
  onGoSettings: () => void;
}) {
  const shownRoot = root.length > 30 ? `…${root.slice(-28)}` : root;
  const strays = overview ? overview.strays : strayCount;
  const R = overview
    ? overview.quarantine_count + overview.stale_source_count + overview.expired_count
    : 0;
  const level = (overview?.disk_level ?? "").toLowerCase();
  const diskLevelClass = level.includes("critical") ? "critical" : level.includes("warn") ? "warn" : "";
  const core = overview?.mcp_profiles?.core;
  const profiles = overview?.mcp_profiles;
  const mcpTitle = profiles
    ? `三档工具账本：\n` +
      `· readonly：${profiles.readonly.tool_count} 工具，~${profiles.readonly.total_tokens} schema tokens\n` +
      `· core：${profiles.core.tool_count} 工具，~${profiles.core.total_tokens} schema tokens\n` +
      `· full：${profiles.full.tool_count} 工具，~${profiles.full.total_tokens} schema tokens\n` +
      `Quillbox MCP 为 stdio 子进程模型，此处显示工具档位与 schema 账本，不伪造客户端连接状态`
    : "Quillbox MCP 为 stdio 子进程模型，此处显示工具档位与 schema 账本，不伪造客户端连接状态";

  return (
    <footer className="statusbar" aria-label="状态栏">
      <div className="sb-group">
        <button className="sb-item" title={root} onClick={onGoSettings}>
          <span className="mono">{shownRoot ? `本地库 ${shownRoot}` : "本地库"}</span>
        </button>
        <button className="sb-item" onClick={onGoFiles} title="打开文档列表">
          文档 {overview ? overview.doc_count : docCount}
        </button>
        <button
          className={`sb-item${strays > 0 ? " warn" : ""}`}
          onClick={onGoStrays}
          title="查看游离产物并收编"
        >
          游离 {strays}
        </button>
        <button
          className={`sb-item${pendingCount > 0 ? " warn" : ""}`}
          onClick={onGoApprovals}
          title="前往审批台"
        >
          待审 {pendingCount}
        </button>
        <button
          className={`sb-item${R > 0 ? " warn" : ""}`}
          onClick={onGoReview}
          title={`隔离 ${overview?.quarantine_count ?? 0} · 源变更 ${overview?.stale_source_count ?? 0} · 过期 ${overview?.expired_count ?? 0}`}
        >
          待复核 {R}
        </button>
      </div>

      <div className="sb-group sb-right">
        <button className={`sb-item ${diskLevelClass}`} onClick={onGoDisk} title="打开磁盘账本">
          {overview
            ? `磁盘剩余 ${overview.disk_free_pct.toFixed(0)}% · 受管 ${humanBytes(overview.managed_bytes)}`
            : "磁盘账本"}
        </button>
        {!overview || overview.manifest_ok ? (
          <button className="sb-item" onClick={onSync} title="manifest 完整（点击重新同步索引）">
            索引 {overview ? "✓" : "…"}
          </button>
        ) : (
          <button className="sb-item warn" onClick={onSync} title="点击立即同步重建索引">
            索引待重建
          </button>
        )}
        <button className="sb-item" onClick={onGoSettings} title={mcpTitle}>
          {core ? `MCP core · ${core.tool_count} 工具` : "MCP 账本"}
        </button>
      </div>
    </footer>
  );
}
