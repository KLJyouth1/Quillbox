# Quillbox 扩展协议（v1）

> 说明 Quillbox 目前**正式支持**的扩展面、各自的稳定契约，以及尚未实现、规划中的扩展点。
> 设计原则：**不执行任意代码**——扩展通过配置、标准文件格式、CLI JSON 契约与 MCP 协议完成，不引入插件运行时。

## 1. 策略扩展（`.quillbox/config.toml`）

项目级策略全部在 `config.toml`，没有配置的字段用默认值（`serde(default)`）。

```toml
[policy]
report_ttl_days = 30     # report 存活天数；省略 = 14
log_ttl_days = 3         # log 存活天数；省略 = 7
stale_gc_days = 7        # 标记 stale 后满多少天才允许 gc
trash_purge_days = 7     # 回收站保留天数

[guard]
warn_free_pct = 15.0     # 磁盘剩余低于此值告警
critical_free_pct = 10.0 # 低于此值告急

[scan]
ignore_dirs = [".git", "node_modules", "target", "dist"]   # 扫描时跳过的目录
protected = ["README.md", "AGENTS.md", "LICENSE"]           # 永不被当作游离产物
adopt_exts = ["md", "sh", "py", "ts"]                        # 收编认的扩展名
watch_dirs = ["docs"]                                        # 除项目根外额外监控的目录

[lint]
disabled = ["orphan", "stale-draft"]   # 关闭指定体检规则
[lint.severity]
"broken-link" = "error"                # 覆盖规则严重度：error | warn | info
[lint.on_fail]                          # 按规则的失败动作（优先于 severity）：off | info | warn | error | fix
"stale-draft" = "fix"                  # fix = 保留问题并在 LintIssue.fix 附修复建议
"expired" = "warn"
# exclude_paths = ["docs/corpus"]     # 跳过体检的路径片段（导入只读语料等）；仍作为合法链接目标
```

`[lint] exclude_paths`：rel_path 包含任一配置片段的文件不参与体检（不产生 lint/pii/极性等问题，也不做近重复 O(n²) 计算），但其文件名仍计入链接合法性（引用它不会报 broken-link）。适合把大量导入的历史文档收容后保持项目自身文档的 preflight 干净。

`[lint.on_fail]` 动作（借 Guardrails OnFailAction 语义）：`off`/`filter` 丢弃；`error`/`exception`、`warn`/`reask`、`info`/`noop` 覆盖严重度；`fix`/`fix_reask` 保留原严重度并附 `fix` 建议。`qb lint --json` / `qb preflight --json` 的问题对象新增可选 `fix` 字段；`qb preflight` 与 MCP `quillbox_write_doc` 的返回中还带统一 `outcome`/`validation`（`ValidationOutcome{passed, errors, warnings, infos, messages[], fixes[]}`）。

可选规则名：`broken-link`、`secret-leak`、`pii-leak`、`duplicate`、`near-duplicate`、`low-information`、`stale-index`、`expired`、`orphan`、`missing-ttl`、`stale-draft`、`broken-supersede`、`claim-without-evidence`、`duplicate-topic`。

## 2. 自动化接口：CLI 的 `--json` 契约

任何自动化（CI、编辑器插件、自定义脚本）都通过 `qb <cmd> --json [--path <项目>]` 与 Quillbox 交互：

- **stdout 只有 JSON**，诊断走 stderr；退出码 0 成功、非 0 失败（错误信息在 stderr，形如 `qb: <原因>`）。
- 常用命令的输出形状（字段稳定，只增不减）：
  - `qb status --json` → `{root, status_counts, strays[], guard{}}`
  - `qb ls --json` → `Entry[]`（`meta{id,kind,status,…}`, `rel_path`, `title`, `days_left`, `refs`…）
  - `qb recall "<q>" --json` → `{query, found, note, hits[{rel_path, heading_path, line_start, line_end, snippet, …}]}`（**查不到 `found=false`**）
  - `qb lint --json` → `{checked, issues[{rule, severity, rel_path, line, message, hint}]}`
  - `qb audit --json` → `AuditReport`；`qb export/import --json` → `BundleReport` / `ImportReport`
  - `qb reuse "<q>" --json` → `{found, candidates[{scope, rel_path, title, tags, snippet}]}`
- 破坏性命令（`gc` / `trash-purge` / `cache-clean`）**默认预演**，必须显式 `--yes`；自动化里也遵循同样约定。
- 全局库：任意命令加 `--global` 作用于跨项目全局库（`QB_GLOBAL_HOME` 或 `~/.quillbox/global`）。

## 3. 智能体接入：MCP 服务器 + Skill

- **MCP（stdio JSON-RPC 2.0）**：`quillbox-mcp --path <项目>`（缺省从当前目录向上发现 `.quillbox`）。实际方法：`initialize` / `ping` / `tools/list` / `tools/call`。
  工具（18 个）：`quillbox_status`、`quillbox_recall`、`quillbox_list`、`quillbox_read`、`quillbox_write_doc`、`quillbox_strays`、`quillbox_adopt`、`quillbox_guard`、`quillbox_gc_preview`、`quillbox_lint`、`quillbox_reuse`、`quillbox_audit`、`quillbox_import`、`quillbox_context`、`quillbox_preflight`、`quillbox_propose`、`quillbox_proposals`、`quillbox_handoff`。
  边界：只读工具不产生副作用；**没有执行清理的工具**（删除只能由人执行 `qb gc --yes` 或桌面端确认）。
- **Agent Skill**：`skills/quillbox/SKILL.md`（frontmatter `name/description/license` + 工具对照表 + 操作闭环 + 硬约束）。团队可复制该目录并按同样格式追加领域 Skill（例如「发布前检查」），在 Skill 里调用 `qb` / MCP 工具即可，无需改核心。

## 4. 数据格式契约（可被第三方工具读写）

- **文件身份**：md 用 YAML frontmatter 的 `qb_*` 键（`qb_id/qb_kind/qb_status/qb_source/qb_task/qb_tags/qb_ttl_days/qb_origin/qb_supersedes`）；脚本用首行注释 `# qb-meta: {json}`（`//`、`REM`、`--` 按语言选前缀）。未知的 `qb_*` 字段与用户自有键一律保留。
- **知识卡**：`kind: card`，`## 结论` 列表项引用证据文件名，`qb_supersedes` 显式替代旧卡。
- **知识包 `.qbpkg`**：标准 ZIP（store），包含 `README.md`、`quillbox-bundle.json`（`format: "quillbox-bundle"`, `version: 1`, `files[]`, `links[]`）、`files/.quillbox/{docs,scripts,cards,archive}/…`。第三方只要产出同格式 zip 即可被 `qb import` / 双击打开导入；导入侧校验版本与路径白名单。
- **索引目录 `.quillbox/index/`**（Tantivy）：派生缓存，非契约；第三方不要直接写它，用 `qb reindex` 重建。

## 5. 自扩展做法（不改核心）

| 需求 | 做法 |
| --- | --- |
| 自定义文档类型（如 ADR、Runbook） | 用 §6.3 的 `[[kinds]]` 注册表（`id`/`base`/`ttl_days`），文档写 `qb_kind: adr`；或用 `doc` + 标签命名空间 |
| 自定义检查项 | 写脚本读 `qb lint --json` / `qb status --json`，按自己的规则返回退出码 → 接入 CI |
| 自定义导出 | 读 `qb export` 产出的 `.qbpkg`（zip）或 `qb audit --json`，在外部转换成所需格式 |
| 给团队增加 Agent 流程 | 新增 `skills/<name>/SKILL.md`，内部调用 `qb` / MCP 工具 |

## 6. 扩展钩子（v0.6 起已实现；均需显式开启，不经过 shell）

### 6.1 导出器钩子（`[[exporters]]` + `qb export --exporter <name>`）

```toml
[[exporters]]
name = "wiki"
command = "python"
args = ["tools/to_wiki.py"]
```

- 调用：`qb export out.qbpkg --exporter wiki` → 运行 `<command> <args...> <bundle_path>`，cwd = 项目根，环境变量 `QB_PROJECT_ROOT` / `QB_BUNDLE`；argv 逐个传入，**不经过 shell**。
- 只在显式传 `--exporter` 时运行；不配置、不指定就不会执行任何外部命令。stdout（前 2000 字符）回显，非零退出码报错并带 stderr 摘要。
- 实现：`bundle::run_exporter`。

### 6.2 lint 外部规则（`[[lint.plugins]]` + `qb lint --plugins` / MCP `quillbox_lint {plugins:true}`）

```toml
[[lint.plugins]]
name = "demo"
command = "python"
args = ["tools/my_lint.py"]
```

- 契约：stdout 输出 JSON —— `{"issues":[{"rule?","severity?","rel_path","line?","message","hint?"}]}` 或直接 issue 数组；`severity` 缺省 `warn`，`rule` 缺省 `plugin:<name>`。
- **默认 `qb lint` 不运行任何外部命令**（防止克隆仓库里的配置带来代码执行）；只有显式 `--plugins`（`qb preflight --plugins`、MCP `quillbox_lint {plugins:true}` / `quillbox_preflight {plugins:true}`）才运行。
- 启动失败 / 非零退出 / 非法 JSON → 产出 `plugin:<name>` 的 `severity: error` 问题，不中断其它插件，结果并入 `lint` 报告并按同一规则排序。
- 实现：`lint::run_external_plugins` + `lint::sort_issues`。

### 6.3 自定义 kind 注册表（`[[kinds]]`）

```toml
[[kinds]]
id = "adr"            # 写进 frontmatter 的 qb_kind
label = "架构决策"     # 展示标签（可空）
base = "doc"          # 基础类型：doc | script | report | log | card（决定目录与默认行为）
ttl_days = 30         # 可选覆盖：缺省=用 base 默认；0/负数=长期保留；>0=天数
```

- 文档写 `qb_kind: adr` 时：`Meta.kind` 落到 base（`doc`，决定目录 `docs/` 等行为），原始 id 保留在 `Meta.kind_name`；`Meta::kind_key()` 返回 `adr`（写回 frontmatter、索引 `kind` 列、检索命中 `kind`、CLI/MCP 展示与 `--kind adr` 过滤都用它）。
- TTL：注册表的 `ttl_days` 覆盖 base 默认（sync / adopt 走 `Config::resolve_kind`）。
- 写入口：MCP `quillbox_write_doc {kind:"adr"}` 会按注册表解析并写入 `kind_name` 与 TTL；`qb ls --kind adr` 可过滤；桌面端类型 chip 直接显示 `adr`。
- 未注册的 kind 字符串仍按 `Kind::parse` 回退到 `doc`。
- 实现与测试：`config::KindDef` / `Config::resolve_kind` / `Meta::kind_key`；`tests/e2e.rs::i29_custom_kind_registry_flows_through_sync_and_search`。

> 至此 PLUGINS 原「规划中」的三项（自定义 kind 注册表、导出器钩子、lint 插件规则）全部落地；仍然坚持「不执行隐式代码」：kind 与 TTL 是纯配置，外部命令只在显式 `--exporter` / `--plugins` 时运行且 argv 不经 shell。
>
> 治理面延伸（见 HUMAN_AGENT_COLLAB.md）：Agent 不能直接清理，只能 `qb propose <gc|trash_purge|adopt_all|cache_clean>`（MCP `quillbox_propose`，只提议不执行），由人 `qb approve <id>`；外部 lint 规则一并受 `qb preflight` 门禁汇总。
