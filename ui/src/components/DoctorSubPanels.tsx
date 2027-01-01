import { useCallback, useEffect, useState } from "react";
import { api, humanBytes } from "../api";
import type {
  HookAuditReport,
  HookTestReport,
  PitfallResult,
  RuleAuditReport,
} from "../types";
import { copyText } from "../utils/format";
import { Icon } from "./Icon";

type Toast = (msg: string, isError?: boolean) => void;

const RULE_STATUS_META: Record<string, { label: string; cls: string }> = {
  loaded: { label: "已加载", cls: "ok" },
  unreferenced: { label: "未被引用", cls: "neutral" },
  truncated: { label: "超预算截断", cls: "warn" },
  broken_import: { label: "导入断链", cls: "danger" },
  symlink_text: { label: "软链退化", cls: "warn" },
  oversized: { label: "常驻过大", cls: "warn" },
  shadowed: { label: "遮蔽", cls: "warn" },
  not_imported: { label: "未导入", cls: "neutral" },
};

export function RulesMatrixPanel({ toast }: { toast: Toast }) {
  const [data, setData] = useState<RuleAuditReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [toolFilter, setToolFilter] = useState<string | null>(null);
  const [onlyBad, setOnlyBad] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setBusy(true);
    setError(null);
    try {
      const r = await api.ruleMatrix();
      setData(r);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const tools = data ? Array.from(new Set(data.matrix.map((m) => m.tool))).sort() : [];
  const badCount = data ? data.matrix.filter((m) => m.status !== "loaded").length : 0;

  const rows = data
    ? [...data.matrix]
        .filter((m) => (!toolFilter || m.tool === toolFilter) && (!onlyBad || m.status !== "loaded"))
        .sort((a, b) => {
          const ab = a.status !== "loaded" ? 0 : 1;
          const bb = b.status !== "loaded" ? 0 : 1;
          return ab - bb || a.rule_file.localeCompare(b.rule_file);
        })
    : [];

  return (
    <div className="subpanel-stack">
      <div className="info-banner">
        <Icon name="info" size={15} />
        <span>{data?.basis_note ?? "静态规则推演，非运行时抓包。展示各 Agent 工具实际会加载的规则预算、导入链与冲突。"}</span>
      </div>

      <div className="toolbar slim card-toolbar">
        <span className="chip tiny neutral">常驻规则估算合计 {data?.total_resident_tokens_estimate ?? 0} tokens</span>
        <span className={`chip tiny ${badCount > 0 ? "warn" : "ok"}`}>异常 {badCount} 条</span>
        <label className="check-row inline">
          <input type="checkbox" checked={onlyBad} onChange={(e) => setOnlyBad(e.target.checked)} />
          <span>仅看异常</span>
        </label>
        <span className="grow" />
        <button className="btn sm" disabled={busy} onClick={() => void load()}>
          <Icon name="refresh" size={13} /> {busy ? "扫描中…" : "重新扫描"}
        </button>
      </div>

      {error && <div className="inline-alert danger">{error}</div>}

      <div className="chip-row pad-x">
        <button className={!toolFilter ? "chip chip-btn on" : "chip chip-btn"} onClick={() => setToolFilter(null)}>
          全部工具
        </button>
        {tools.map((t) => (
          <button
            key={t}
            className={toolFilter === t ? "chip chip-btn on" : "chip chip-btn"}
            onClick={() => setToolFilter(toolFilter === t ? null : t)}
          >
            {t}
          </button>
        ))}
      </div>

      <div className="card tbl-card">
        <div className="tbl-wrap rules-scroll">
          <table className="tbl">
            <thead>
              <tr>
                <th>规则文件</th>
                <th>工具</th>
                <th>状态</th>
                <th className="right">估算 tokens</th>
                <th className="right">预算（有效/上限）</th>
                <th>证据与问题</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((m, i) => {
                const meta = RULE_STATUS_META[m.status] ?? { label: m.status, cls: "neutral" };
                return (
                  <tr key={`${m.rule_file}-${m.tool}-${i}`}>
                    <td className="mono">{m.rule_file}</td>
                    <td>{m.tool}</td>
                    <td><span className={`chip tiny ${meta.cls}`}>{meta.label}</span></td>
                    <td className="mono right">{m.est_tokens}</td>
                    <td className="mono right">
                      {humanBytes(m.effective_bytes)} / {humanBytes(m.budget_bytes)}
                    </td>
                    <td>
                      {m.issues.length > 0 ? (
                        <div className="issues-mini">
                          {m.issues.map((iss, j) => (
                            <div key={j} className="warn-text small">{iss}</div>
                          ))}
                        </div>
                      ) : (
                        <span className="muted small">无异常说明</span>
                      )}
                      <details className="hash-details">
                        <summary className="tiny-muted">证据 · {m.basis || "静态分析"}</summary>
                        <div className="mono small evidence-pre">{m.evidence || "—"}</div>
                      </details>
                    </td>
                  </tr>
                );
              })}
              {data && rows.length === 0 && (
                <tr>
                  <td colSpan={6} className="muted" style={{ textAlign: "center", padding: 20 }}>
                    当前过滤条件下没有规则记录
                  </td>
                </tr>
              )}
              {!data && (
                <tr>
                  <td colSpan={6} className="muted" style={{ textAlign: "center", padding: 20 }}>
                    {busy ? "正在扫描规则矩阵…" : "尚未加载规则矩阵"}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </div>

      <div className="two-col-cards">
        <div className="card">
          <div className="section-title">冲突与串味风险</div>
          {!data || data.conflicts.length === 0 ? (
            <p className="muted small" style={{ margin: 0 }}>未发现规则冲突</p>
          ) : (
            <ul className="plain-list">
              {data.conflicts.map((c, i) => (
                <li key={i}>{c}</li>
              ))}
            </ul>
          )}
        </div>
        <div className="card">
          <div className="card-head">
            <div className="section-title" style={{ margin: 0 }}>瘦身与修复建议</div>
            {data && data.suggestions.length > 0 && (
              <button
                className="btn xs"
                onClick={() => {
                  void copyText(data.suggestions.map((s, i) => `${i + 1}. ${s}`).join("\n")).then(() =>
                    toast("已复制全部规则优化建议"),
                  );
                }}
              >
                复制全部建议
              </button>
            )}
          </div>
          {!data || data.suggestions.length === 0 ? (
            <p className="muted small" style={{ margin: 0 }}>暂无需要优化的建议</p>
          ) : (
            <ul className="plain-list">
              {data.suggestions.map((s, i) => (
                <li key={i}>{s}</li>
              ))}
            </ul>
          )}
        </div>
      </div>
    </div>
  );
}

export function PitfallChip({ status }: { status: string }) {
  switch (status) {
    case "pass":
      return <span className="chip tiny ok">通过 pass</span>;
    case "fail":
      return <span className="chip tiny danger">未过 fail</span>;
    case "warn":
      return <span className="chip tiny warn">注意 warn</span>;
    case "skip":
      return <span className="chip tiny neutral">不适用 skip</span>;
    default:
      return <span className="chip tiny untested">未实测 not_tested</span>;
  }
}

const HOOK_EXAMPLES: Array<{ label: string; command: string; event: string }> = [
  {
    label: "示例1：正确拦截 exit 2",
    command: 'powershell -NoProfile -Command "$input | Out-Null; exit 2"',
    event: "PreToolUse",
  },
  {
    label: "示例2：反面教材 exit 1 放行",
    command: 'powershell -NoProfile -Command "$input | Out-Null; exit 1"',
    event: "PreToolUse",
  },
  {
    label: "示例3：根层 JSON 错层",
    command:
      "powershell -NoProfile -Command \"$input | Out-Null; @{ permissionDecision = 'deny' } | ConvertTo-Json -Compress\"",
    event: "PreToolUse",
  },
];

export function HooksPanel({ toast }: { toast: Toast }) {
  const [audit, setAudit] = useState<HookAuditReport | null>(null);
  const [auditBusy, setAuditBusy] = useState(false);
  const [configPath, setConfigPath] = useState("");
  const [confirmExecute, setConfirmExecute] = useState(false);

  const [command, setCommand] = useState("");
  const [event, setEvent] = useState("PreToolUse");
  const [matcher, setMatcher] = useState("Edit|Write");
  const [onFailure, setOnFailure] = useState("");
  const [timeoutMs, setTimeoutMs] = useState(5000);
  const [inputJson, setInputJson] = useState("");
  const [execute, setExecute] = useState(false);
  const [testBusy, setTestBusy] = useState(false);
  const [testRes, setTestRes] = useState<HookTestReport | null>(null);

  const runAudit = useCallback(
    async (execFlag: boolean) => {
      setAuditBusy(true);
      try {
        const r = await api.hookAudit(execFlag, configPath.trim() || null);
        setAudit(r);
        toast(execFlag ? "已在沙箱试跑已配置 Hook 并生成审计回执" : "已完成 Hook 配置静态扫描（未执行命令）");
      } catch (e) {
        toast(String(e), true);
      } finally {
        setAuditBusy(false);
        setConfirmExecute(false);
      }
    },
    [configPath, toast],
  );

  const runTest = async () => {
    if (!command.trim()) {
      toast("请先填写或选择一个 Hook 命令", true);
      return;
    }
    setTestBusy(true);
    try {
      const r = await api.hookTest({
        command: command.trim(),
        event,
        matcher: matcher || undefined,
        inputJson: inputJson.trim() || undefined,
        onFailure: onFailure || undefined,
        timeoutMs: Number(timeoutMs) || 5000,
        execute,
      });
      setTestRes(r);
    } catch (e) {
      toast(String(e), true);
    } finally {
      setTestBusy(false);
    }
  };

  const renderPitfalls = (list: PitfallResult[]) =>
    list.map((p, i) => (
      <div className="pitfall-line" key={`${p.id}-${i}`}>
        <PitfallChip status={p.status} />
        <strong className="small">{p.name}</strong>
        <span className="small muted">{p.evidence}</span>
        {p.advice && <span className="tiny-muted">建议：{p.advice}</span>}
      </div>
    ));

  return (
    <div className="subpanel-stack">
      <section className="card">
        <div className="card-head">
          <h3>Hook 配置静态审计</h3>
          <div className="btn-row">
            <button className="btn sm" disabled={auditBusy} onClick={() => void runAudit(false)}>
              {auditBusy ? "扫描中…" : "扫描 Hook 配置"}
            </button>
            <button
              className="btn sm"
              disabled={auditBusy}
              onClick={() => setConfirmExecute(true)}
            >
              <Icon name="terminal" size={13} /> 沙箱试跑已配置 Hook
            </button>
          </div>
        </div>

        <label className="inline-label">
          指定配置文件（可选）
          <input
            aria-label="Hook 配置文件路径"
            placeholder="留空则自动扫描 .claude / .codex 等约定位置"
            value={configPath}
            onChange={(e) => setConfigPath(e.target.value)}
          />
        </label>

        {confirmExecute && (
          <div className="inline-confirm warn block-panel" role="region" aria-label="沙箱试跑确认">
            <p style={{ margin: 0 }}>
              将在临时沙箱目录实际执行检测到的 Hook 命令并喂入模拟样例（不触碰项目文件、已清理敏感环境变量，超时自动终止）。
            </p>
            <div className="btn-row" style={{ marginTop: 8 }}>
              <button className="btn sm primary" disabled={auditBusy} onClick={() => void runAudit(true)}>
                确认试跑
              </button>
              <button className="btn sm ghost" onClick={() => setConfirmExecute(false)}>
                取消
              </button>
            </div>
          </div>
        )}

        {audit && (
          <div className="audit-result">
            <div className="chip-row" style={{ margin: "10px 0" }}>
              <span className="chip tiny neutral">扫描配置 {audit.configs_scanned.length} 份</span>
              <span className="chip tiny neutral">Hook 共 {audit.total_hooks} 个</span>
              {audit.executed_samples ? (
                <span className="chip tiny ok">已实测执行样例</span>
              ) : (
                <span className="chip tiny neutral">仅静态分析（未执行命令）</span>
              )}
            </div>
            {audit.configs_scanned.length > 0 && (
              <div className="mono tiny-muted cfg-list">
                {audit.configs_scanned.map((c) => (
                  <div key={c}>{c}</div>
                ))}
              </div>
            )}
            {audit.summary.length > 0 && (
              <ul className="plain-list">
                {audit.summary.map((s, i) => (
                  <li key={i}>{s}</li>
                ))}
              </ul>
            )}

            {audit.groups.map((g, i) => (
              <div className="hook-group-row" key={`${g.config_file}-${i}`}>
                <div className="row-gap wrap-sm">
                  <span className="chip tiny info">{g.event}</span>
                  {g.matcher && <span className="chip tiny kind mono">{g.matcher}</span>}
                  <span className="mono small grow ellipsis" title={g.command}>{g.command}</span>
                  <span className="mono tiny-muted">timeout {g.timeout ?? "默认"}ms</span>
                </div>
                <div className="tiny-muted" style={{ margin: "3px 0" }}>
                  {g.config_file}
                  {g.script_source_note ? ` · ${g.script_source_note}` : ""}
                  {g.script_exists === false && <span className="warn-text"> · 脚本文件不存在</span>}
                  {!g.has_on_failure_policy && " · 未配置失败阻断策略"}
                </div>
                {g.issues.length > 0 && renderPitfalls(g.issues)}
              </div>
            ))}
            {audit.groups.length === 0 && (
              <div className="muted small" style={{ padding: "8px 0" }}>未扫描到已配置的 Hook 条目</div>
            )}

            {audit.cross_hook_issues.length > 0 && (
              <div className="cross-issues">
                <div className="section-label">跨 Hook 组合风险</div>
                {renderPitfalls(audit.cross_hook_issues)}
              </div>
            )}
          </div>
        )}
      </section>

      <section className="card">
        <div className="card-head">
          <h3>单 Hook 六坑试跑器</h3>
          <span className="muted small">正反样例一键填入，回执附哈希可留档</span>
        </div>

        <div className="example-row">
          {HOOK_EXAMPLES.map((ex) => (
            <button
              key={ex.label}
              className="btn xs"
              onClick={() => {
                setCommand(ex.command);
                setEvent(ex.event);
                setExecute(true);
              }}
              title={`填入命令并在沙箱实测：${ex.command}`}
            >
              {ex.label}
            </button>
          ))}
        </div>

        <div className="hook-form">
          <label className="form-field full">
            <span>Hook 命令</span>
            <input
              className="mono"
              aria-label="Hook 命令"
              placeholder="powershell -NoProfile -Command &quot;$input | Out-Null; exit 2&quot;"
              value={command}
              onChange={(e) => setCommand(e.target.value)}
            />
          </label>

          <label className="form-field">
            <span>事件</span>
            <select aria-label="事件" value={event} onChange={(e) => setEvent(e.target.value)}>
              <option value="PreToolUse">PreToolUse</option>
              <option value="PostToolUse">PostToolUse</option>
              <option value="UserPromptSubmit">UserPromptSubmit</option>
              <option value="Stop">Stop</option>
            </select>
          </label>

          <label className="form-field">
            <span>Matcher</span>
            <input aria-label="Matcher" value={matcher} onChange={(e) => setMatcher(e.target.value)} />
          </label>

          <label className="form-field">
            <span>on_failure 策略</span>
            <select aria-label="on_failure" value={onFailure} onChange={(e) => setOnFailure(e.target.value)}>
              <option value="">默认放行（&quot;&quot;）</option>
              <option value="block">block（失败阻断）</option>
            </select>
          </label>

          <label className="form-field">
            <span>超时 ms</span>
            <input
              type="number"
              aria-label="超时 ms"
              min={200}
              step={500}
              value={timeoutMs}
              onChange={(e) => setTimeoutMs(Number(e.target.value) || 5000)}
            />
          </label>

          <label className="form-field full">
            <span>自定义输入 JSON（可选，留空由后端提供样例）</span>
            <textarea
              className="mono"
              rows={2}
              aria-label="自定义输入 JSON"
              placeholder='{"tool_name":"Edit","tool_input":{"file_path":"src/a.ts"}}'
              value={inputJson}
              onChange={(e) => setInputJson(e.target.value)}
            />
          </label>
        </div>

        <div className="row-between wrap-sm" style={{ marginTop: 10 }}>
          <label className="check-row inline">
            <input
              type="checkbox"
              checked={execute}
              onChange={(e) => setExecute(e.target.checked)}
            />
            <span>在沙箱中实际执行命令</span>
          </label>
          <button className="btn primary sm" disabled={testBusy} onClick={() => void runTest()}>
            {testBusy ? "试跑中…" : "运行试跑"}
          </button>
        </div>
        {!execute && (
          <div className="tiny-muted" style={{ marginTop: 6 }}>
            当前为静态试跑：未实际执行命令的坑位将标记「未实测」，绝不染绿冒充通过。
          </div>
        )}

        {testRes && (
          <div className="hook-test-result">
            <div className="receipt-card">
              <div className="row-between wrap-sm">
                <div className="row-gap">
                  <strong>回执</strong>
                  {testRes.executed ? (
                    <span className="chip tiny ok"><i className="dot ok" /> 已实测执行</span>
                  ) : (
                    <span className="chip tiny neutral"><i className="dot neutral" /> 仅静态检查（未执行命令）</span>
                  )}
                </div>
                <button
                  className="btn xs"
                  onClick={() => {
                    void copyText(testRes.receipt).then((ok) =>
                      toast(ok ? "已复制试跑回执" : "复制失败", !ok),
                    );
                  }}
                >
                  <Icon name="copy" size={12} /> 复制回执
                </button>
              </div>
              <div className="receipt-body">{testRes.receipt}</div>
              <div className="mono tiny-muted" title={testRes.receipt_hash}>
                receipt_hash: {testRes.receipt_hash.slice(0, 16)}…
              </div>
            </div>

            <div className="section-title" style={{ marginTop: 12 }}>六坑 / 协议坑位检查（{testRes.pitfalls.length} 项）</div>
            <div className="tbl-wrap">
              <table className="tbl">
                <thead>
                  <tr>
                    <th>检查项</th>
                    <th>严重度</th>
                    <th>结果</th>
                    <th>证据</th>
                    <th>建议</th>
                  </tr>
                </thead>
                <tbody>
                  {testRes.pitfalls.map((p, i) => (
                    <tr key={`${p.id}-${i}`}>
                      <td><strong>{p.name}</strong></td>
                      <td className="small muted">{p.severity}</td>
                      <td><PitfallChip status={p.status} /></td>
                      <td className="small">{p.evidence}</td>
                      <td className="small muted">{p.advice}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>

            {testRes.runs.length > 0 && (
              <div className="runs-wrap">
                <div className="section-title" style={{ marginTop: 12 }}>实测样例 runs（{testRes.runs.length}）</div>
                {testRes.runs.map((r, i) => (
                  <div className="run-card" key={i}>
                    <div className="chip-row wrap-sm">
                      <strong>{r.scenario}</strong>
                      <span className="mono small">exit {r.exit_code ?? "—"}</span>
                      {r.timed_out && <span className="chip tiny danger">超时已终止</span>}
                      <span className="chip tiny info">{r.verdict}</span>
                      <span className={`chip tiny ${r.parsed_json ? "ok" : "neutral"}`}>
                        {r.parsed_json ? "JSON 已解析" : "非 JSON 输出"}
                      </span>
                      <span className={`chip tiny ${r.json_layer_ok ? "ok" : "warn"}`}>
                        {r.json_layer_ok ? "JSON 层级正确" : "JSON 层级异常"}
                      </span>
                    </div>
                    <div className="two-col-io">
                      <div>
                        <div className="tiny-label">stdout</div>
                        <pre className="code-box mono">{r.stdout || "（空）"}</pre>
                      </div>
                      <div>
                        <div className="tiny-label">stderr</div>
                        <pre className="code-box mono">{r.stderr || "（空）"}</pre>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
}
