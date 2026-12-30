# 人机协同 · 缰绳工程 · 约束工程 · Harness —— 理论与 Quillbox 的设计落点

> 目的：把「把人机协同 / 缰绳工程 / 约束工程 / harness 工程」这些相邻领域的共识，翻译成 Quillbox 可执行的产品设计与技术清单。
> 不是论文综述的堆砌；每条概念最后都落到「Quillbox 已有什么 / 缺什么 / 下一步做什么」。

## 1. 概念地图（先把词说清楚）

| 术语 | 来源 / 代表文献 | 一句话 | 对 Quillbox 的含义 |
| --- | --- | --- | --- |
| 人机共生 Man-Computer Symbiosis | Licklider 1960 | 人定目标、机器做可形式化的苦活，人保留判断 | Agent 做收容/整理/检索/清理预演；人保留「删、改决策、发布」的最终按钮 |
| 监督控制 Supervisory Control | Sheridan & Verplank 1978（10 级自动化） | 自动化程度是连续谱：从人工到全自动，每级人机分工不同 | Quillbox 对每类操作定义自动化等级（见 §3 权限梯度） |
| 混合主动 Mixed-Initiative | Horvitz 1999 | 人机都可发起、都可中断、都可提议，按置信度/代价动态交接 | 提案-批准台账（Proposal/Approval）：agent 主动提议，人一键裁决 |
| 自动化的使用/误用/弃用 | Parasuraman & Riley 1997；Bainbridge 1983 | 过度信任与过度依赖都会出事；自动化悖论 | 预演必须可读、可解释；禁止静默失败（absent 态、降级原因如实上报） |
| 有意义的人类控制 Meaningful Human Control | Santoni de Sio & van den Hoven 2018 | 控制要「可追溯 + 有实质否决权」，不是走形式 | 所有破坏性动作：默认预演 + 显式确认 + 审计 + 可恢复（回收站） |
| Human-AI Interaction 准则 | Amershi et al. 2019（微软 18 条） | 明确系统能力边界、支持纠正、解释行为、及时反馈 | 「found=false 就明说」「不确定的用 advisory 标注」「每个动作有 toast/审计」 |
| 约束工程 Constraint Engineering | 工程实践/本仓库 PLUGINS.md | 用机械可检查的约束代替口头约定：schema、contract、invariant、test | 不变量 I1–I34 + lint 规则 + `qb preflight` 门禁 |
| 缰绳工程 Rein / Steering | 本仓库命名（对齐 harness 的世界观） | 给强自主性的 agent 装上「可拉回的缰绳」：分级审批、可撤销、预算、熔断 | 提案-批准、`--dry-run` 默认、回收站、`--yes` 门槛、显式 opt-in 的插件 |
| Harness（套具 / 挽具） | Anthropic「building effective agents」；Thoughtworks 2026 技术雷达：harness engineering | 模型之外决定可靠性的整套脚手架：工具分发、上下文管理、记忆、沙箱、护栏、评估观测 | Quillbox 本身就是「文档/知识域的 outer harness」：guides（约定/Skill）+ sensors（lint/预演） + 控制面（批准/回收站） |
| Inner / Outer Harness；Guides vs Sensors | Böckeler (Thoughtworks 2026)；Wikipedia *Agent harness* | inner=模型厂商交付的 agent 运行时；outer=用户/团队在其上加的说明文件、MCP、Skill、门禁；guides 事前引导、sensors 事后感知 | Quillbox = outer harness 的一部分：AGENTS.md/Skill 是 guides，lint/audit/preflight 是 sensors |
| Context Engineering | Anthropic 2025；「上下文是稀缺资源」 | 不只是 prompt，而是整个上下文预算的策展与压缩 | `qb context`（token 预算 + full→excerpt→locator 降级）、`qb recall` 的出处与 absent |
| AI Control | Greenblatt et al. 2023（UK AISI 生态） | 即使模型可能不可信，也用监控/隔离/审批限制其危害 | 不可信仓库内容不执行；插件命令默认不跑；只动 `.quillbox/`；argv 不经 shell |

## 2. 业界 Harness 的分层拆解（转成 Quillbox 的五层缰绳）

```
① 引导层 Guides（事前）       AGENTS.md 约定块 · Skill · 上下文包 · 约束清单（[lint]/config）
② 感知层 Sensors（事后）      qb lint（断链/密钥/PII/重复/极性/漂移…）· qb audit · qb guard · 预演
③ 缰绳层 Reins（控制面）      提案-批准台账 · 分级审批 · 不可逆禁令 · 回收站 · 显式 --yes
④ 沙箱层 Sandbox（隔离）      只动 .quillbox/ · 路径白名单 · argv 不经 shell · 外部插件显式 opt-in
⑤ 观测层 Observability        events 审计表 · audit 报告 · 解释性召回（--explain）· 不变量测试
```

对照业界清单（Wikipedia *Agent harness*：tool dispatch、memory/state persistence、sandbox、context management、guardrails scoped permissions / approval tiers / monitoring；TechTarget：model-agnostic、least privilege、human approvals for damaging actions；LangChain harness engineering：Build-Self-Verify 循环、PreCompletionChecklist、LoopDetection、LocalContext）：

| 业界机制 | Quillbox 对应 | 状态 |
| --- | --- | --- |
| Guides：指令文件 | `qb init` 写入 AGENTS.md 受管约定块（6 条硬约定）+ `skills/quillbox/SKILL.md` | ✅ 已有 |
| Context 注入（LocalContext） | `qb context`（预算内 full→excerpt→locator）+ MCP `quillbox_context` | ✅ 已有 |
| Sensors：lint/eval | `qb lint` 13 条规则 + `qb audit` + `qb guard` | ✅ 已有 |
| PreCompletionChecklist（退出前强制验证） | `qb preflight`：lint（含全部规则）+ 游离产物 + 待批准提案；`ok=false` 退出码 1；`--strict` 把 info 也算失败；`--plugins` 带外部规则；MCP `quillbox_preflight` | ✅ 已落地（§4 A） |
| Approval tiers / HITL | 提案-批准台账：`qb propose <gc\|trash_purge\|adopt_all\|cache_clean> --reason` 生成 `pr-<id>` 与预演摘要（不执行）；`qb approvals` / `qb approve <id>` / `qb reject <id>` 由人裁决并审计；MCP 只有 `quillbox_propose` / `quillbox_proposals`，**无 approve**；`qb handoff` 交接包 | ✅ 已落地（§4 B/F） |
| 解释性/可观测（trace） | `events` + `audit` + `qb recall --explain`（MCP `explain:true`）：每条命中给出 routes（bm25/heading/meta/assoc 各自 rank 与贡献）、rrf、rrf_norm、retention、importance_raw/norm、是否 relaxed（OR 回退） | ✅ 已落地（§4 C） |
| LoopDetection / 防重复 | `qb reuse`（先查后建）+ 写入时 `similar[]` 近重复提示 | ✅ 已有（advisory） |
| 联想记忆 / 使用强化 | Hebbian 共召回突触 `synapses(a,b,weight,updated_at)` + `usage(file_id,hits,last_hit_at)`；每次 recall/context 记录同批命中，权重并入检索与重要度 | ✅ 已落地（§4 D/E） |
| Least privilege / 沙箱 | 只动 `.quillbox/`；`[[exporters]]`/`[[lint.plugins]]` 显式 opt-in 且 argv 不经 shell | ✅ 已有 |
| 可撤销（Reversibility） | 删除必经回收站、到期只标记、`trash restore` | ✅ 已有 |
| Model-agnostic | 无模型依赖；纯本地确定性（Tantivy BM25 + t2s + RRF/PPR） | ✅ 已有 |

## 3. 权限梯度（把 Sheridan 的自动化级别落到每个动作上）

| 等级 | 自动化级别 | Quillbox 动作 | 约束 |
| --- | --- | --- | --- |
| L0 | 人做 | 发布、永久清空回收站、批准外部命令 | 仅人可执行（`qb gc --yes`、桌面端确认、`qb approve`） |
| L1 | 机器提议，人批 | 清理（gc）、批量收编、导入覆盖、promote 到全局库 | 默认 `--dry-run` 或写 Proposal；人批准后执行并留审计 |
| L2 | 机器在授权内自动做 | 写受管文档、建卡、supersede、reindex、写 lint 报告 | 只写 `.quillbox/`；可撤销（回收站 / 旧卡保留）；写操作必审计 |
| L3 | 机器只读、随时可做 | recall/context/list/lint/audit/guard/status | 无副作用；只读 MCP 工具带 `readOnlyHint` |

> 设计含义：**破坏性越强，自动化等级越低**。Agent 越强，越应该只被允许「提议」而不是「决定」。

## 4. 由此新增的 Quillbox 能力（创新点，均在纯本地、无 LLM 约束下可做）

### A. `qb preflight` —— 完成前自检门禁（PreCompletionChecklist 的本地实现）

- 一条命令聚合：`lint`（含 secret-leak / pii-leak / stale-index 等）+ 根目录游离产物 + 过期未处理 + 索引漂移 + 可选外部插件（`--plugins`）。
- 退出码：0 通过；1 有 `warn/error`；`--strict` 时 `info` 也失败。`--json` 给 agent 解析。
- 语义：**agent 在宣布"做完"之前必须跑 `qb preflight` 并如实转述结果**（写进 SKILL.md / AGENTS.md 约定）。
- 意义：把「口头约束」变成「机械门禁」——约束工程的落点。
- 落地：`preflight.rs::run`；`PreflightReport{ok,strict,errors,warns,infos,strays,pending_proposals,issues,notes}`；`errors==0 && warns==0 && strays==0 && (!strict || infos==0)`；CLI `Error::Gate` → 退出码 1；单测 `preflight_fails_with_strays_and_passes_after_adopt`。

### B. 提案-批准台账（Proposal / Approval Ledger）—— 缰绳工程的核心件

- Agent 不直接执行破坏性动作，而是 **提议**：`qb propose <kind> --reason "..." [--json]`（kind 如 `gc` / `trash-purge` / `adopt-all` / `import-overwrite`…），生成 `.quillbox/proposals/<id>.json`（或 DB 表）并打印预演摘要；**proposal 只读、不可执行副作用**。
- 人裁决：`qb approvals` 列出待决；`qb approve <id>` 才真正执行（内部调用对应 dry-run=false 路径）并写审计事件 `approved`；`qb reject <id>` 记录理由。桌面端「待批准」面板（后续 UI）。
- MCP：新增只读/写入工具 `quillbox_propose`（只能提议）；**不提供 approve 工具**——批准只能由人（CLI 或桌面端）完成。
- 意义：**agent 拉缰绳（提议），人握缰绳（批准）**；也是 AI Control 思想的最小可用形态。
- 落地：`proposals.rs`（KINDS = gc / trash_purge / adopt_all / cache_clean；`preview/create/approve/reject`，状态 pending→approved/rejected，审计事件 proposed/approved/rejected；`proposals` 表）；MCP 测试 `preflight_and_proposal_tools_flow` 断言 `quillbox_approve` 不存在；单测 `proposal_must_be_approved_by_human_before_execute`、`reject_records_reason_and_unknown_kind_fails`。桌面端「待批准」面板留作后续 UI。

### C. 解释性召回 `qb recall --explain`

- 返回每条命中的分数分解：`rrf`（三路贡献与名次）、`retention`、`importance`、最终 `score`，以及是否走了 OR 回退/覆盖率闸门。
- 意义：人/审计者能回答「为什么这条被召回」；未来做权重调参有据可依。
- 落地：`index::search_chunks_explained` → `ChunkHit.explain: Option<Explain>`；`RouteContrib{route,rank,weight,contrib}`；CLI `qb recall --explain` 打印 `[explain]` 行、`--json` 带 `explain` 对象；MCP `quillbox_recall {explain:true}`。单测 `explain_breaks_down_score_and_reports_routes`（校验 score = 0.70·rrf_norm + 0.15·retention + 0.15·importance_norm）。限制：`--explain` 暂不与 `--as-of` 同用（返回 Invalid）。

### D. 联想记忆（Hebbian 共召回强化）—— 类脑 / 神经元向的创新

- Hebbian 规则「fire together, wire together」：每次 `recall/context` 返回多条命中时，对同批命中的文件两两强化突触权重（+1，饱和上限 8）；带时间衰减（0.9^intervals，剪枝 < 0.05）。
- 下次检索：除词法三路外，增加一路「联想邻居」（从种子命中沿突触加权扩展），以较低 RRF 权重并入；效果是**没有字面重合但经常一起被用到的文档**能被带出来。
- 纯本地确定性（整数/定点权重 + 时间戳）；表 `synapses(a, b, weight, updated_at)`；可随时重建（无状态即无此表）。
- 对应：Hopfield 吸引子 / 联想记忆的工程化轻量版（见 RESEARCH.md §7；A-mem 的 links 邻居扩展同源）。
- 落地：`index.rs` 表 `synapses(a,b,weight,updated_at)`；`record_recall(&ids)` 对前 5 个命中文件两两 +1（上限 8），`SYNAPSE_DECAY_INTERVAL_HOURS=6.0` 未重逢时 `×0.9`、`<0.05` 剪枝；检索时从主路 top-3 文件经 `synapse_neighbors(seeds,5)` 取邻居 -> `first_chunk_of` 作为 `assoc` 路（RRF 权重 0.5，豁免 OR 覆盖率闸门）；`remove()` 时清理 synapses。单测 `hebbian_synapse_recall_and_usage_boost`。

### E. 检索使用强化（间隔重复式加权）

- 记录每个文件被召回/读取的次数与最近时间（`usage(file_id, hits, last_hit_at)`），在 `importance` 中加 `0.15·ln(1+hits)` 项并按半衰期衰减（FSRS 思路）；「常被用到」的知识自然上浮，「没人用」的沉底。
- 与既有 `refs`（文档间引用）互补：一个是结构引用，一个是行为使用。
- 落地：`usage(file_id,hits,last_hit_at)`；`importance_raw(kind,status,refs,usage_hits) = 0.35·ln(1+refs)+0.15·ln(1+usage_hits)+kind+status`；CLI recall、MCP recall、`context::build` 均调用 `record_recall`（同批计入突触）。

### F. Handoff 交接包 `qb handoff`

- 面向「会话即将结束 / 换人 / 换 agent」的结构化交接：目标、已完成、决策（含 supersede 链）、阻塞与风险（lint 未决项、过期项）、下一步（按优先级）+ 每条带出处。
- 复用现有 `audit` + `context` + `lint` 数据，零新数据源；本质是「把 carry/handoff 判据（Marguerite）产品化」。
- 落地：`handoff.rs::build(p, idx, days)` → `HandoffPack{generated_at, project, days, ok, open_risks, pending_proposals, text}`；Markdown 五段：现状 / 未决风险（preflight）/ 最近变更（audit，按天过滤）/ 关键知识（生效知识卡 + 高引用文档）/ 下一步建议（待批准提案、游离产物、过期项、preflight）；CLI `qb handoff [--days 7] [--out file]`；MCP `quillbox_handoff {days}`；单测 `handoff_composes_status_risks_changes_and_next_steps`。

## 4.1 第三轮已落地（BACKLOG §G / RESEARCH.md §9）

- **检索置信度**（Hopfield）：`hopfield.rs` 对候选相对 RRF 做 `softmax(β=6)` 并计算 `1 - H_norm`；`confidence < 0.35` 判低置信度，CLI 打印警告、MCP `note` 提示人工复核；`qb recall --explain` / MCP `explain:true` 带 `confidence/low_confidence`。
- **多跳扩散**（HippoRAG 2）：通用边表 `edges(src,dst,kind,weight,source_counts)`（mention / supersede / tag / synonym / synapse）；`ppr.rs` 无向带权个性化 PageRank（damping 0.5）作为检索 `ppr` 路（权重 0.55，前 3，豁免覆盖率闸门，默认排除 superseded）。
- **同义边**：`synonym.rs` 对标签做 trigram/编辑距离近邻（阈值 0.6、每节点 ≤100、短实体过滤），使 `file→tag→同义tag→file` 两跳可达。
- **规则失败动作**（Guardrails）：`[lint.on_fail]` 支持 `off/filter`、`info/warn/error`、`fix/fix_reask`（附 `LintIssue.fix` 建议），优先级高于 `severity`；`ValidationOutcome` 统一输出（`qb preflight` 的 `outcome` 与 MCP `write_doc.validation`）。
- **写时演化建议**（A-mem strengthen 去 LLM 化）：`quillbox_write_doc` 返回 `evolution[]`（`strengthen_link` / `merge_or_supersede`），只建议不自动改。
- **桌面端待批准提案面板**：侧栏「治理 · 待批准提案」→ 待批准/已裁决列表；批准二次确认、拒绝可填理由；与 `qb approve` 同源（`proposals.rs`），审计 `decided_by = "desktop"`。

> 第四轮已补齐：内容寻址块 ID（`chk-<16hex>`）+ 索引清单 `manifest`（身份漂移 fail-closed 自动重建），见 RESEARCH.md §8.5。

## 5. 「约束工程」在本仓库的既有体现（可复制到任何 agent 工程）

1. **不变量清单**（TESTING.md I1–I34）：每条都能被一个测试证明，改坏就红。
2. **默认拒绝**：破坏性命令默认 `--dry-run`；外部命令默认不跑（显式 `--exporter` / `--plugins`）；未知 kind 回退安全值。
3. **诚实降级**：OR 回退有覆盖率闸门；超预算 context 标 `truncated`/`excluded`；插件失败产出 `error` 问题而不是静默；absent 态明确 `found=false`。
4. **可逆操作**：删除先入回收站；supersede 不改写旧卡；`promote` 幂等；`import` 保留目标侧 id。
5. **单一事实源 + 派生缓存**：文件是真相，Tantivy 索引目录可重建；t2s/分词/阈值集中定义。

## 6. 参考（论文/文章）

- Licklider, J.C.R. (1960) *Man-Computer Symbiosis*.
- Sheridan, T.B. & Verplank, W.L. (1978) *Human and Computer Control of Undersea Teleoperators*（自动化 10 级）.
- Bainbridge, L. (1983) *Ironies of Automation*.
- Parasuraman, R. & Riley, V. (1997) *Humans and Automation: Use, Misuse, Disuse, Abuse*.
- Horvitz, E. (1999) *Principles of Mixed-Initiative User Interfaces* (CHI).
- Amershi, S. et al. (2019) *Guidelines for Human-AI Interaction* (CHI).
- Shneiderman, B. (2020) *Human-Centered Artificial Intelligence: Reliable, Safe & Trustworthy*.
- Santoni de Sio, F. & van den Hoven, J. (2018) *Meaningful Human Control over Autonomous Systems*.
- Greenblatt, R. et al. (2023) *AI Control: Improving Safety Despite Intentional Subversion*.
- Anthropic (2024) *Building Effective Agents*；(2025) *Effective Context Engineering for AI Agents*.
- Böckeler, B. (Thoughtworks, 2026) harness 的 guides/sensors 区分；Wikipedia *Agent harness*（2026）。
- 行业实践：TechTarget (2026) *AI agent harnesses*；华为云 (2026) *Harness Engineering：从 LLM 到可靠 AI Agent 的关键工程*；LangChain *Improving Deep Agents with harness engineering*（PreCompletionChecklist / LoopDetection / LocalContext）。
