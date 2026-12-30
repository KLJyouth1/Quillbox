# Quillbox 测试计划

> 版本 v0.1.1 · 2026-12-29

## 1. 测试分层

| 层 | 位置 | 运行方式 | 覆盖 |
| --- | --- | --- | --- |
| 单元测试 | `crates/quillbox-core/src/*.rs` 内 `#[cfg(test)]` | `cargo test -p quillbox-core --lib` | frontmatter 解析、身份读写、哈希、CJK 分词与检索、**标题分块（层级路径/行区间/围栏/超长切分）与块级检索**、AGENTS 块幂等、文本编码（UTF-8/BOM/GB18030）、二进制拒绝、体检规则（断链/重复/过期/孤立/缺 TTL/排序/知识卡 supersede/证据/同主题多卡）、全局库 promote、脚本复用、审计报告、知识包导入、lint 策略、属性测试（frontmatter 标量往返、FTS 查询对齐）、检索 v2（RRF/权重/虚词/OR 覆盖率/superseded 排除）、上下文包（预算/降级/absent）、密钥扫描、近重复 Jaccard、PII（邮箱/IP/手机）与脱敏不动点、去噪/索引漂移 lint、极性冲突 lint、写入时相似提示、繁简折叠（t2s 表）、双时态 as_of、**explain 分数分解、Hebbian 联想突触 + usage 强化、完成前门禁 preflight、提案-批准台账、交接包 handoff、**Hopfield 置信度、PPR 多跳 + 通用边表、同义边、`[lint.on_fail]` + ValidationOutcome、写时演化建议、内容寻址块 ID 与 manifest 校验、强词覆盖率闸门、`[lint] exclude_paths`、lint O(n²) 剪枝、极性冲突对称平衡、回环 IP 豁免、尺度鲁棒置信度校准、**Tantivy 单引擎（跨进程刷新/软写入/重启持久化）**（90 项） |
| 集成测试 | `crates/quillbox-core/tests/e2e.rs` | `cargo test -p quillbox-core` | 用真实文件系统走完「初始化 → 扫描 → 收编 → 同步 → 过期 → 标记 → 预演 → 清理 → 恢复」、引用图谱、身份丢失恢复（10 项） |
| 长线复杂场景 | `crates/quillbox-core/tests/long_horizon.rs` | `cargo test -p quillbox-core --test long_horizon` | T1 多年生命周期/双时态/提案-清理-恢复；T2 多项目 promote+知识包往返；T3 多会话交接/提案拒绝与批准/审计；T4 密钥PII脱敏共享/索引丢失自愈；T7 8 线程并发读/重启持久化（5 项） |
| MCP 单元测试 | `crates/quillbox-mcp/src/lib.rs` `#[cfg(test)]` | `cargo test -p quillbox-mcp` | 协议（initialize / tools/list / 通知不回包 / -32601 / -32700）、`write→list→read→recall` 闭环、`strays→adopt`（含预演）、guard 与 gc_preview 安全性、无项目时的友好报错、知识卡与 supersede、reuse、audit、import 工具、工具 annotations、context 工具、preflight/propose/proposals 流程（含断言 `quillbox_approve` 不存在）、写时演化与 `validation`、recall 置信度与低置信度提示（14 项） |
| CLI 冒烟 | `scripts/test-all.sh` 第 2 步 | `bash scripts/test-all.sh` | 临时目录里 `init → adopt → reindex --json → guard --json`；`qb recall` 在演示项目人工验证（命中带标题路径与行区间 / JSON / 查不到 `found=false`） |
| 前端类型检查与构建 | `ui/` | `npm run build`（`tsc --noEmit && vite build`） | 契约类型与打包 |
| 前端组件测试 | `ui/src/components/__tests__/` | `npm test`（vitest + Testing Library + jsdom） | Sidebar 计数（含已替代）与视图切换回调；Modal 确定/取消与 okDisabled；Viewer 分栏切换 + 实时预览；ProposalsPanel 空态 / 批准二次确认 / 拒绝填理由；Sidebar 待批准计数（7 项） |
| 新增模块单测 | 见左 | `cargo test -p quillbox-core --lib` | `index::tests::{explain_breaks_down_score_and_reports_routes, hebbian_synapse_recall_and_usage_boost}`、`preflight::tests::*`（1）、`proposals::tests::*`（2）、`handoff::tests::*`（1）；`hopfield::tests::*`（2）、`ppr::tests::*`（1）、`synonym::tests::*`（1）、`lint::tests::on_fail_actions_drop_escalate_and_attach_fix_suggestions`、`index::tests::{ppr_multi_hop_reaches_tag_linked_document_and_edges_carry_source_counts, confidence_is_low_for_dispersed_hits_and_high_for_clear_winner}` |
| 容错迁移测试 | `crates/quillbox-core/tests/resilience.rs` | `cargo test -p quillbox-core` | 二进制（NUL）、非法 UTF-8 的 md、6 层深目录混排时 sync / lint / recall 不中断且幂等 |
| 性能基准 | `crates/quillbox-core/tests/perf_bench.rs` | `cargo test -p quillbox-core --test perf_bench -- --ignored --nocapture` | 1,000 篇文档：sync **16.6 s**（debug，含首次身份注入+分块+FTS）、块级检索平均 **7.6 ms/次**（debug，5 查询×20 次） |
| GUI 手工 / 自动化清单 | 见 §4 | 见 §4 | 启动、查看器渲染、元数据与审计、预演确认、快捷键降级 |

## 2. 契约式不变量（不变量即验收）

| # | 不变量 | 对应测试 |
| --- | --- | --- |
| I1 | 收编不丢内容；**保留已声明的 kind/status**，只补空缺；原位置删除、受管目录出现、`origin` 记录原路径 | `e2e::i2_scan_finds_only_root_strays_then_adopt_preserves_declared` |
| I2 | `sync` 幂等：内容未变时 `injected=0, refreshed=0, removed=0`；外部改正文后只 `refreshed` 一次 | `e2e::i3_sync_is_idempotent` |
| I3 | 到期只标记不删除：`tick` 后文件仍在，状态变 `stale` | `e2e::i4_...` |
| I4 | 删除必经回收站且可恢复；恢复后重置为草稿并重新计时，不会立刻再过期 | `e2e::i4_...`、`e2e::i7_...` |
| I5 | 预演不动文件：`gc(dry_run=true)` 返回清单但不移动 | `e2e::i4_...` |
| I6 | 被引用的文件默认不被清理（`refs>0` 需 `--force`） | `e2e::i5_referenced_stale_file_is_skipped_by_gc` |
| I7 | 编码无损：GB18030 文档补身份/同步后仍是 GB18030，解码内容不变 | `e2e::i7_gb18030_document_is_indexed_and_kept_in_original_encoding` |
| I8 | 索引是缓存：删掉 `.quillbox/index/` 目录后 `reindex` / `Project::index()` 可完全重建（含 `long_horizon::t4` 删除索引目录自愈断言） | 全部集成测试、`tests/long_horizon.rs::t4_redacted_share_and_index_self_heal` |
| I9 | 引用边：A 正文提到 B 的文件名/路径则产生 `A → B`；无自环；删文件后相关边随 sync 消失 | `e2e::i8_links_form_reference_graph_and_clear_on_remove` |
| I19 | 密钥扫描：PEM 私钥 / Bearer / 常见 token 前缀 / 凭据赋值 / URL 内凭据均能报出且带行号；占位符与普通说明文字不误报；`lint` 报 `secret-leak` | `privacy::tests::*`、`lint::tests::secret_leak_warns_with_line_number` |
| I20 | 近重复：哈希不同但 token 集合 Jaccard ≥ 0.65 报 `near-duplicate`；不相关的文档不报、哈希相同只报 `duplicate` | `lint::tests::near_duplicate_flags_high_similarity_docs` |
| I29 | 自定义 kind 注册表：`qb_kind: adr`（base=doc、ttl_days=30）→ `meta.kind=Doc`、`kind_name=adr`、`ttl_days=30`、`--kind adr` 可过滤、检索 hit.kind=adr、文件里 `qb_kind: adr` 不被改写、sync 幂等 | `tests/e2e.rs::i29_custom_kind_registry_flows_through_sync_and_search` |
| I28 | `adopt` 内容守恒：20 个随机正文的游离文件收编后正文逐字节不变、origin 记录原名、id 已注入 | `adopt::tests::property_adopt_conserves_body_content` |
| I26 | 繁简互查：繁体文档用简体查询命中、简体文档用繁体查询命中（索引与查询两侧同折）；表按字符严格升序 & 去重（3221 对） | `t2s::tests::*`、`index::tests::traditional_and_simplified_match_each_other` |
| I27 | 双时态 `as_of`：3 月只见旧卡、7 月只见新卡、当下默认只返回新卡 | `index::tests::search_chunks_as_of_filters_by_visibility` |
| I23 | 极性冲突：一方否定一方肯定且 topic 重叠 ≥ 0.6 → `polarity-conflict`，不再重复报 `near-duplicate` | `lint::tests::polarity_conflict_flags_opposite_claims` |
| I24 | 检索质量回归夹具（固定语料）：`缓存雪崩` top-1、superseded 默认排除 / include 可见、虚词不影响、无关查询 absent、任务词可召回卡片 | `tests/recall_quality.rs::recall_quality_baseline` |
| I25 | 写入时近重复提示：`quillbox_write_doc` 返回 `similar[]`（Jaccard ≥ 0.45，排除自身/归档/被替代） | `similar::tests::*`、MCP `write_doc_reports_similar_documents` |
| I21 | PII 扫描与脱敏：邮箱/IPv4/手机号按行报出；`redact` 多趟到不动点（占位符不被二次命中、尾部换行保留）；`promote --redact` 共享前清除凭据与 PII | `privacy::tests::*`、`global::tests::promote_with_redact_scrubs_secrets_and_pii` |
| I22 | 索引 size 与磁盘一致：sync 在身份写入后重新 stat，首次 sync 后 `lint` 不报 `stale-index`；sync 之后改盘才报 | `lint::tests::pii_leak_and_low_information_and_stale_index_rules`、`clean_interlinked_docs_have_no_issues` |
| I18 | 上下文包：`tokens_used <= budget`；超预算按 full→excerpt→locator 降级或计入 `excluded`；查不到明确「没有…不要编造」 | `context::tests::build_respects_budget_downgrades_and_reports_absence`、MCP `context_tool_respects_budget` |
| I17 | 检索 v2：AND 零命中 → OR 回退且 OR 候选需 ≥ 半数查询词命中（瞎查询仍 absent）；虚词被过滤；tags 元信息路可召回；active+被引用 高于 draft 未引用；superseded 默认不召回、显式 include 可见 | `index::tests::search_chunks_v2_relaxes_and_matches_metadata_route`、`search_chunks_v2_weights_active_referenced_docs_higher`、`search_chunks_excludes_superseded_by_default` |
| I15 | 任意随机串作正文时用同一串检索必命中（整文档 + 块级）；标点、中英混排、数字紧邻中文都对齐 | `index::tests::property_document_exactly_equal_to_query_always_matches`（400 例确定性伪随机） |
| I16 | frontmatter 任意标量值往返不失真（引号 / 冒号 / 括号 / 逗号 / 制表符 / 中文） | `frontmatter::tests::property_roundtrips_arbitrary_scalar_values`（300 例） |
| I14 | 知识包导入 roundtrip：预演不写盘；导入后保留原 id、引用边与分块可重建；再导全部跳过；改内容默认跳过、`--overwrite` 覆盖且保留目标侧原 id；id 撞车换发新 id；越界路径/受管目录外文件一律拒绝 | `bundle::tests::import_roundtrips_export_and_respects_conflicts`、`import_reassigns_colliding_id_and_rejects_unsafe_paths`、MCP `import_tool_imports_bundle`、CLI 演示实测 |
| I11 | 知识包是标准 ZIP 且自包含：含 README/manifest/原件；默认排除 archived/superseded/stale；links 只保留两端都在包内的边 | `bundle::tests::export_writes_zip_with_manifest_readme_and_files`、`only_links_between_exported_files_are_included`、`crc32_matches_reference_vector`；演示项目导出后 Python `zipfile.testzip()` 为 None |
| I12 | 身份块被外部整体覆写丢失后，`sync` 不报错并沿用原 id（按 rel_path 复用），并把身份写回 | `e2e::i12_sync_keeps_id_when_identity_block_is_lost` |
| I13 | `promote` 幂等（同内容 `created=false`）、新 id、全局同路径改内容时保留全局 id、`supersedes` 改写为文件名、全局库 lint 无 broken-supersede | `global::tests::promote_copies_with_new_id_and_translates_supersedes`、`promote_overwrites_changed_content_but_keeps_global_id` |
| I10 | 知识卡显式 supersede：新卡 `qb_supersedes` 指向旧卡 → 旧卡状态变 `superseded`、**内容不变**；`broken-supersede` / `claim-without-evidence` 规则生效 | `lint::tests::card_rules_supersede_and_claim_evidence`、MCP `cards_and_supersede_via_mcp`、CLI 演示实测 |

| I30 | 解释性召回：`search_chunks_explained` 的 `explain` 必含 routes、`rrf>0`，且 `score = 0.70·rrf_norm + 0.15·retention + 0.15·importance_norm`；默认 `search_chunks` 不填 `explain` | `index::tests::explain_breaks_down_score_and_reports_routes` |
| I31 | Hebbian 联想：无字面重合的 b 初始不出现；`record_recall([a,b])×5` 后查 a 相关词，b 经 `assoc` 路被带出且 `importance_raw` 高于零 usage | `index::tests::hebbian_synapse_recall_and_usage_boost` |
| I32 | 提案-批准：`create` 无文件副作用且状态 pending；`approve` 后才执行并记审计；重复裁决失败；`reject` 后不可批准；未知 kind 失败 | `proposals::tests::proposal_must_be_approved_by_human_before_execute`、`reject_records_reason_and_unknown_kind_fails` |
| I33 | 完成前门禁：有游离产物时 `ok=false`；收编后 `ok=true`（errors/warns/strays 均为 0）；MCP 只能 propose/proposals，调用 approve 返回 isError | `preflight::tests::preflight_fails_with_strays_and_passes_after_adopt`、MCP `preflight_and_proposal_tools_flow` |
| I34 | 交接包包含五段（现状/未决风险/最近变更/关键知识/下一步），游离产物使 `ok=false` 并在文本中提示 | `handoff::tests::handoff_composes_status_risks_changes_and_next_steps` |
| I35 | 检索置信度（尺度鲁棒：margin+HHI 集中度）：明确赢家（0.93 vs 0.23）高置信；三候选同分（0.52/0.50/0.49）低置信；RRF 并列（1/61 vs 1/62）低置信、多路清晰赢家非低；对 1×/100×/0.001× 缩放结果一致；追加 4 个长尾候选或 40 个超 K 候选不改变结果；单候选=1.0；softmax 数值稳定；`refine_weights` 收敛 | `hopfield::tests::*` |
| I44 | 置信度大小语料校准：小语料单命中=1.0/并列低置信；大语料（40 噪音 + 1 多路赢家）明确赢家 `!low` 且 `confidence>0.2, margin>0.3`，5 篇同分并列 `low` | `index::tests::confidence_large_corpus_clear_leader_and_tie_plateau`、`tests/recall_quality.rs` 第 7/8 条 |
| I36 | PPR：a→b→c 三跳质量可达且总质量守恒=1；无边时质量停在种子；零种子全 0；hub 邻居均分；检索中 `ppr` 路经「共享标签 1 跳 + 同义标签 2 跳」召回零字面重合文档，无关文档不出现，边表带 source_counts | `ppr::tests::*`、`index::tests::ppr_multi_hop_reaches_tag_linked_document_and_edges_carry_source_counts` |
| I37 | 同义边：4 字 vs 6 字变体相似 ≥0.6 连边；不相关标签/英文变体不连；归一化后 ≤2 字短实体被过滤；每节点邻居数不超过上限 | `synonym::tests::similarity_detects_morphological_variants_and_filters_short_entities` |
| I38 | `[lint.on_fail]`：off 丢弃规则、error 升级、fix 附修复建议（无 fix 动作的问题不带 fix）；`ValidationOutcome` 汇总 passed/messages/fixes；干净列表 passed=true | `lint::tests::on_fail_actions_drop_escalate_and_attach_fix_suggestions` |
| I39 | 检索置信度与噪声边：明确 top-1 时 `low=false` 且 `confidence>0.35`；模糊查询（多篇接近）`low=true`；噪声边（仅引用报告的周报）不改变 top-1、不引入无关压测报告；superseded 旧卡不经 PPR 回流 | `tests/recall_quality.rs::recall_quality_baseline`（第 6/7/8 条）、`index::tests::confidence_is_low_for_dispersed_hits_and_high_for_clear_winner`、MCP `recall_reports_confidence_and_flags_dispersed_hits` |
| I42 | OR 回退强词闸门：长中文查询仅命中单字时保持 absent；命中 ≥3 个强词（或短查询半数）的自然语言问句可召回；assoc/ppr 豁免候选不能在没有直接命中时单独形成结果 | `index::tests::or_fallback_requires_strong_terms_so_long_cjk_queries_stay_absent` |
| I43 | `[lint] exclude_paths`：被排除路径不体检但引用其文件名不报 broken-link；未排除路径问题保留 | `lint::tests::exclude_paths_suppresses_issues_from_imported_corpus` |
| I41 | 内容寻址与清单：`chunk_hash` 为 `chk-<16hex>`，同内容跨重建/跨库稳定、改字即变；manifest 缺失/篡改时 `manifest_status.ok=false`，`Project::index()` 自动重建并重新打戳且 chunk_hash 不变 | `index::tests::content_addressed_chunk_hash_is_stable_across_rebuild_and_manifest_detects_drift`、`project::tests::index_auto_rebuilds_when_manifest_is_missing_or_tampered` |
| I40 | 写时演化：Jaccard ≥0.65 → `merge_or_supersede`，≥0.45 → `strengthen_link`；MCP `write_doc` 返回 `evolution[]` 与 `validation`（ValidationOutcome） | `similar::tests::top_similar_finds_near_duplicates_and_skips_self_and_distinct`、MCP `write_doc_reports_similar_documents` |

## 3. 自动化入口

```bash
bash scripts/test-all.sh
```

依次执行：核心单测 + 集成测试 → CLI 构建与冒烟 → 前端类型检查与构建。任一步失败即非零退出。

> Windows 说明：脚本通过 `scripts/cargo-msvc.bat` 包装调用 cargo，绕开本机 VS BuildTools 未注册导致的 `link.exe` 找不到问题；`CARGO_TARGET_DIR` 可用 `<cargo-target>` 复用其它项目的编译缓存。

## 4. GUI 验证清单（v0.1 已执行，2026-12-29）

自动化辅助脚本在 `<local-temp>/quillbox-verify\`（窗口激活 + 截图 + 模拟点击，不属于仓库）：

| 步骤 | 预期 | 结果 |
| --- | --- | --- |
| 用演示项目路径启动 `quillbox.exe <项目>` | 列出 7 个受管文件；状态计数 草稿 4 / 生效 2 / 已过期 1 / 归档 1；游离产物 2 | ✅ |
| 快捷键 `Ctrl+Shift+Space` 被占用 | 自动降级 `Ctrl+Alt+Q`，界面显示实际生效键，不阻断启动 | ✅ |
| 点击「架构重构方案」 | 查看器渲染标题/表格/代码高亮/引用块；右侧显示来源「收编」、原路径、ID、内容指纹与 adopted 审计 | ✅ |
| 切换「编辑 / 原文」 | CodeMirror 编辑（行号 + Markdown 高亮，Ctrl+S 保存）；原文为等宽只读文本 | ✅ 编辑已截图回归；原文与编辑共用同一标签组件（未单独截图） |
| 游离产物 → 全部收编 | 列表清空（项目根目录很干净）、游离产物计数归 0、文件出现在受管目录 | ✅ 截图 + 文件系统确认（docs/最终版方案.md、scripts/fix_perm.sh） |
| 回收站 → 清空… | 先弹预演清单与释放量，确认后才删 | 待回归 |
| 磁盘守卫 | 水位条（本机 93.5% 告急）、受管占用明细（含 cards/archive/trash/cache）、可回收、建议「不要靠删项目文件腾空间」、维护按钮 | ✅ 截图 |
| 超期文档 | 「剩余」列显示「超期25天」，红色警示 | ✅ |
| 托盘常驻 | 关主窗口：`IsWindowVisible(主窗口)=False` 且进程存活；发 `Ctrl+Alt+Q`：窗口重新可见 | ✅（tray-vis.ps1 实测） |
| 启动带文件 | `quillbox.exe <项目>\.quillbox\docs\接口设计规范.md` → 直接进入该文档查看器 | ✅ 截图 |
| 第二实例转发 | 已有窗口时再运行 `quillbox.exe <另一篇.md>` → 仍只有 1 个进程，原窗口切到目标文档 | ✅ 截图 |
| 知识包参数 | `quillbox.exe <演示>.qbpkg`（新 `QB_GLOBAL_HOME`）→ 导入 7 个文件到全局库并打开全局库（项目路径显示全局目录） | ✅ 截图 |
| 分栏视图 | 查看器切到「分栏」：左侧 CodeMirror、右侧实时预览（去 frontmatter 后渲染草稿） | ✅ vitest 组件测试（`Viewer.test.tsx`：切到分栏出现 `.split`、预览含 `<strong>` 且不含 `qb_id`）；实机截图因合成鼠标偶发拖选未完成 |
| 总览页 | KPI（7 文件 / 生效 2 / 超期 1 / 游离 2 / 回收站 0）、状态堆积条、类型条形图、到期时间线（超期 25 天 / 剩 14 天）、canvas 引用拓扑（5 条边，节点按状态着色） | ✅ |

**历轮实机发现并修复的问题**

- `sync` 在文件身份块被外部整体覆写丢失时按 rel_path 复用原 id（否则 UNIQUE 冲突）——由 `global` 测试暴露，见不变量 I12。
- `index_tokens` 在 ASCII 字母/数字紧邻中文时（如 `据9存`）产出粘连 token `9存`，FTS 分词后查 `存`/`9` 都命中不了——由 FTS 对齐属性测试暴露；修复：CJK 段写入前若前面无空格先补空格（见不变量 I15）。

1. `Ctrl+Shift+Space` 被其他程序占用导致启动 panic → 候选快捷键依次尝试，全部失败也不阻断。
2. 首次 `reindex` 后正文结尾换行丢失 → 下一次同步误判「被外部修改」并刷新 `updated` → 改为按字节偏移切片保留换行。
3. `move_to_trash` 未把条目标记为 `trashed`、恢复后未重置计时 → 修复并在集成测试中固化。

## 5. 待补（后续迭代）

- ~~属性测试：`Frontmatter` 往返、`index_tokens/query_terms` 对齐~~ ✅ 已用确定性伪随机循环实现（无第三方依赖）；仍待：`adopt` 的「内容守恒」属性、proptest 正式化。
- 前端组件测试（`vitest` + Testing Library）：Sidebar 计数、Inspector 操作按钮禁用态、预演弹窗。
- 性能基准：1,000 篇文档的 `sync` / `search` 耗时；`criterion`。
- 大规模迁移测试：含二进制、损坏文件、深层目录的项目不中断。
