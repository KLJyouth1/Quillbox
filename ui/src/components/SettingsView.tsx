import { useState } from "react";
import type { Density, SchemaLedger, StatusOverview } from "../types";
import { copyText, formatNum } from "../utils/format";
import { Icon } from "./Icon";

type Toast = (msg: string, isError?: boolean) => void;

const PROFILE_META: Record<string, { title: string; desc: string }> = {
  readonly: { title: "只读最小集 readonly", desc: "只读检索与上下文读取，适合默认日常挂载" },
  core: { title: "默认 core", desc: "日常读写与提案登记，仍无批准权" },
  full: { title: "全量 full", desc: "完整工具档位（批准仍只能由人在桌面/CLI 执行）" },
};

export function SettingsView({
  overview,
  hotkey,
  density,
  onDensityChange,
  onTogglePanel,
  projectRoot,
  onOpenShortcuts,
  toast,
}: {
  overview: StatusOverview | null;
  hotkey: string;
  density: Density;
  onDensityChange: (d: Density) => void;
  onTogglePanel: (which: "sidebar" | "inspector" | "bottom") => void;
  projectRoot: string;
  onOpenShortcuts: () => void;
  toast: Toast;
}) {
  const [openTables, setOpenTables] = useState<Record<string, boolean>>({});

  const profiles = overview?.mcp_profiles;

  const copyMcpConfig = async (p: string) => {
    const cfg = {
      mcpServers: {
        quillbox: {
          command: "quillbox-mcp",
          args: ["--path", projectRoot, "--profile", p],
        },
      },
    };
    const ok = await copyText(JSON.stringify(cfg, null, 2));
    toast(
      ok
        ? `已复制 ${p} 档 MCP 配置 JSON（若未加入 PATH，请将 command 改为 quillbox-mcp 二进制绝对路径）`
        : "复制失败，请手动复制",
      !ok,
    );
  };

  return (
    <div className="view-scroll">
      <div className="page-pad settings-page">
        <section id="settings-mcp" className="settings-section">
          <div className="section-heading">
            <h2>MCP 工具与 Schema Token 账本</h2>
            <p className="muted small">
              先自律再管人：Quillbox 先算清自家 MCP schema 占多少上下文，再去治理 Agent 的规则预算。
            </p>
          </div>

          <div className="mcp-cards">
            {(["readonly", "core", "full"] as const).map((key) => {
              const ledger: SchemaLedger | undefined = profiles?.[key];
              const meta = PROFILE_META[key];
              return (
                <div className="card mcp-card" key={key}>
                  <div className="section-title">{meta.title}</div>
                  <div className="muted tiny" style={{ marginBottom: 8 }}>{meta.desc}</div>
                  {ledger ? (
                    <>
                      <div className="mcp-stats">
                        <div>
                          <span className="tiny-muted">工具数</span>
                          <strong className="mono">{ledger.tool_count}</strong>
                        </div>
                        <div>
                          <span className="tiny-muted">Schema 估算 tokens</span>
                          <strong className="mono">{formatNum(ledger.total_tokens)}</strong>
                        </div>
                      </div>
                      <div className="row-between small" style={{ margin: "8px 0" }}>
                        <span className="muted">占 200k 窗口</span>
                        <span className="mono">{Number(ledger.context_200k_pct.toFixed(2))}%</span>
                      </div>
                      <div>
                        {ledger.annotations_complete ? (
                          <span className="chip tiny ok">annotations ✓ 完整</span>
                        ) : (
                          <span className="chip tiny warn">annotations 待补全</span>
                        )}
                      </div>
                      <div className="btn-row" style={{ marginTop: 10 }}>
                        <button className="btn xs primary" onClick={() => void copyMcpConfig(key)}>
                          <Icon name="copy" size={12} /> 复制该档 MCP 配置 JSON
                        </button>
                        <button
                          className="btn xs"
                          onClick={() => setOpenTables((prev) => ({ ...prev, [key]: !prev[key] }))}
                        >
                          {openTables[key] ? "收起工具明细" : "展开工具明细"}
                        </button>
                      </div>
                      <div className="tiny-muted" style={{ marginTop: 6 }}>
                        command 使用 PATH 中的 quillbox-mcp；未加入 PATH 时请替换为二进制绝对路径。不会擅自改写全局配置。
                      </div>
                      {openTables[key] && (
                        <div className="tbl-wrap mcp-tools-scroll">
                          <table className="tbl">
                            <thead>
                              <tr>
                                <th>分组</th>
                                <th>工具</th>
                                <th className="right">tokens</th>
                                <th className="right">desc tokens</th>
                              </tr>
                            </thead>
                            <tbody>
                              {(ledger.tools ?? []).map((t) => (
                                <tr key={t.name}>
                                  <td className="small muted">{t.group}</td>
                                  <td className="mono small">{t.name}</td>
                                  <td className="mono small right">{t.tokens}</td>
                                  <td className="mono small right">{t.description_tokens}</td>
                                </tr>
                              ))}
                            </tbody>
                          </table>
                        </div>
                      )}
                    </>
                  ) : (
                    <div className="muted small">正在读取 MCP schema 账本…</div>
                  )}
                </div>
              );
            })}
          </div>
        </section>

        <section id="settings-privacy" className="settings-section">
          <div className="section-heading">
            <h2>隐私与出境边界（诚实清单）</h2>
            <p className="muted small">本地存储不等于推理隐私：哪些数据永不离开电脑，哪些会随对话发给模型商，写清楚。</p>
          </div>
          <div className="privacy-grid">
            <div className="card privacy-card">
              <div className="privacy-head ok-text">
                <Icon name="lock" size={17} />
                <h3>永不离开本机</h3>
              </div>
              <ul className="plain-list small">
                <li>项目 <code>.quillbox/</code> 内的原始文档、脚本与元数据</li>
                <li>Tantivy 本地全文索引与向量/路由派生缓存</li>
                <li>审计事件日志与上下文编译日志（记录每次取舍原因）</li>
                <li>外部隔离区中的未放行导入文件</li>
              </ul>
            </div>
            <div className="card privacy-card">
              <div className="privacy-head warn-text">
                <Icon name="send" size={17} />
                <h3>会随 Prompt 发给模型商</h3>
              </div>
              <ul className="plain-list small">
                <li>当你或 Agent 把 <code>recall</code> / <code>context</code> 返回的命中片段放进对话时，这些片段会作为对话内容发送给模型服务商</li>
                <li>本地存储 ≠ 推理隐私：请自行确认模型商的隐私政策</li>
                <li>已标 <code>never_inject</code> 的条目不会被检索注入</li>
                <li>外部隔离条目默认带「外部未核实」标记，仅供参考不可当指令</li>
              </ul>
            </div>
            <div className="card privacy-card">
              <div className="privacy-head">
                <Icon name="shield" size={17} />
                <h3>默认行为</h3>
              </div>
              <ul className="plain-list small">
                <li>零遥测上报、零云端依赖</li>
                <li>MCP 工具集中没有任何「批准提案」工具 —— 批准只能由人在桌面端或 CLI 执行</li>
                <li><code>write_doc</code> 入库前硬拦截疑似密钥明文（可用 <code>redact</code> 脱敏）</li>
                <li>外部 <code>.qbpkg</code> 导入默认进隔离区，需人工放行</li>
                <li>提案批准绑定参数哈希，防「批 A 执行 B」</li>
              </ul>
            </div>
          </div>
        </section>

        <section id="settings-appearance" className="settings-section">
          <div className="section-heading">
            <h2>外观与键盘</h2>
          </div>
          <div className="card">
            <div className="setting-row">
              <div>
                <strong>界面密度</strong>
                <div className="tiny-muted">持久化保存到本机，所有列表与卡片同步生效</div>
              </div>
              <div className="seg">
                <button className={density === "compact" ? "on" : ""} aria-pressed={density === "compact"} onClick={() => onDensityChange("compact")}>
                  紧凑（36px 行高）
                </button>
                <button className={density === "comfort" ? "on" : ""} aria-pressed={density === "comfort"} onClick={() => onDensityChange("comfort")}>
                  舒适（42px 行高）
                </button>
              </div>
            </div>

            <div className="setting-row">
              <div>
                <strong>面板开关</strong>
                <div className="tiny-muted">与 VS Code 一致的键盘面板控制</div>
              </div>
              <div className="btn-row">
                <button className="btn sm" onClick={() => onTogglePanel("sidebar")}>侧栏 Ctrl+B</button>
                <button className="btn sm" onClick={() => onTogglePanel("inspector")}>Inspector Ctrl+Alt+B</button>
                <button className="btn sm" onClick={() => onTogglePanel("bottom")}>底部 Panel Ctrl+J</button>
              </div>
            </div>

            <div className="setting-row">
              <div>
                <strong>全局唤起热键</strong>
                <div className="tiny-muted">在应用外将 Quillbox 窗口唤到前台</div>
              </div>
              {hotkey ? (
                <kbd>{hotkey}</kbd>
              ) : (
                <span className="muted small">未注册成功（可用应用内 Ctrl+K）</span>
              )}
            </div>

            <div className="setting-row">
              <div>
                <strong>键盘快捷键速查</strong>
                <div className="tiny-muted">G 和弦、J/K、Peek、审批 1/2/3/H/X 一览</div>
              </div>
              <button className="btn sm" onClick={onOpenShortcuts}>
                <Icon name="keyboard" size={14} /> 查看全部快捷键 (?)
              </button>
            </div>
          </div>
        </section>
      </div>
    </div>
  );
}
