# Quillbox 后续 Backlog（清零计划）

> 目标：把 docs 中标注为「待办 / 候选 / 规划中 / 待补」的条目全部落地并验证。
> 状态：`TODO` / `DOING` / `DONE` / `REJECTED`（附理由）—— A–G 截至 2026-12-29 全部 DONE（§G 已按第二轮调研落地）。

## A. RESEARCH.md §5（留作后续）

| # | 条目 | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| A1 | 上下文包 `qb context` / `quillbox_context` | DONE | `context.rs`、DETAILED_DESIGN §4.15（上一轮） |
| A2 | 隐私：PII（邮箱/IP/电话）识别 + 入库前脱敏（多趟到不动点 fail-closed）+ 共享前改写 | DONE | `privacy::scan_pii/redact`、lint `pii-leak`、`qb promote --redact`（测试：`privacy::tests::*`、`promote_with_redact_scrubs_secrets_and_pii`） |
| A3 | 去噪 lint（too_short / punctuation_spam / low_information） | DONE | lint `low-information`（`pii_leak_and_low_information_and_stale_index_rules`） |
| A4 | 完整性：索引 vs 磁盘漂移审计 | DONE | lint `stale-index`；顺带修复 sync 的 Entry.size 在身份写入前测量的 bug |
| A5 | 极性冲突（「不要 X」vs「要 X」重叠 ≥0.6） | DONE | lint `polarity-conflict`（`polarity_conflict_flags_opposite_claims`） |
| A6 | 写入时近重复 advisory（`write_doc` 返回 similarTo） | DONE | `similar.rs` + MCP `write_doc` 返回 `similar[]` |
| A7 | 检索回归夹具（固定 query→期望 top-1 与 absent 门槛） | DONE | `crates/quillbox-core/tests/recall_quality.rs` |

## B. RESEARCH.md §4 候选（暂缓 → 本次实现）

| # | 条目 | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| B1 | 双时态 `as_of` 检索（`qb recall --as-of` / MCP `as_of`） | DONE | `search_chunks_as_of`（created/updated 可见性近似；`search_chunks_as_of_filters_by_visibility`） |
| B2 | 繁简折叠（常用字 T2S，索引与查询同折） | DONE | `t2s.rs`（3221 对，OpenCC 表，Apache-2.0）+ 两侧同折（`traditional_and_simplified_match_each_other`） |

## C. PLUGINS.md §6（规划中）

| # | 条目 | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| C1 | 自定义 kind 注册表（`config.toml [[kinds]]`） | DONE | `KindDef` + `Config::resolve_kind` + `Meta.kind_name/kind_key`；sync/adopt/index/MCP/CLI/UI 全链路（`i29_custom_kind_registry_flows_through_sync_and_search`） |
| C2 | 导出器钩子（显式子进程，参数不经 shell） | DONE | `bundle::run_exporter` + `qb export --exporter <名>`（`run_exporter_executes_configured_command_without_shell`） |
| C3 | lint 插件规则（显式 opt-in 的外部规则命令） | DONE | `lint::run_external_plugins` + `qb lint --plugins` + MCP `quillbox_lint {plugins:true}`（`external_lint_plugins_parse_json_and_report_failures`） |

## D. TESTING.md §5（待补）

| # | 条目 | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| D1 | `adopt` 内容守恒属性测试 | DONE | `adopt::tests::property_adopt_conserves_body_content`（20 例随机正文） |
| D2 | 前端组件测试（vitest + Testing Library） | DONE | `ui/src/components/__tests__/{Sidebar,Common}.test.tsx`（3 项；`test-all.sh` 纳入 `npm test`） |
| D3 | 性能基准（1,000 篇文档 sync/search） | DONE | `tests/perf_bench.rs`（`#[ignore]`）；实测 sync 16.6 s、search 7.6 ms/次（debug） |
| D4 | 大规模迁移测试（二进制/损坏文件/深层目录不中断） | DONE | `tests/resilience.rs::sync_survives_binary_corrupt_and_deep_files` |

## E. 其他已声明待办

| # | 条目 | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| E1 | 桌面端分栏视图（Flowmd 借鉴映射中提及） | DONE | Viewer「分栏」模式（左 CodeMirror 编辑 + 右实时预览）；验证：`Viewer.test.tsx`（4 项 UI 测试之一） |

## F. 全新 backlog（第二轮：人机协同 / 缰绳工程 / 类脑检索）

| # | 条目 | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| F1 | 完成前自检门禁 `qb preflight` / MCP `quillbox_preflight`（未通过退出码 1；`--strict`、`--plugins`） | DONE | `preflight.rs`、`Error::Gate`、CLI/MCP；测试 `preflight_fails_with_strays_and_passes_after_adopt`、`preflight_and_proposal_tools_flow` |
| F2 | 提案-批准台账（`qb propose/approvals/approve/reject`；MCP 只能提议，无 approve） | DONE | `proposals.rs`、`index.proposals` 表、审计事件 proposed/approved/rejected；测试 `proposal_must_be_approved_by_human_before_execute`、`reject_records_reason_and_unknown_kind_fails`、MCP 断言 `quillbox_approve` 不存在 |
| F3 | 解释性召回 `qb recall --explain` / MCP `explain:true`（routes/rrf/retention/importance/relaxed） | DONE | `index.rs::search_chunks_explained`、`Explain/RouteContrib`；测试 `explain_breaks_down_score_and_reports_routes` |
| F4 | Hebbian 联想突触（`synapses`）+ `assoc` 路（权重 0.5，豁免覆盖率闸门） | DONE | `index.rs`（`record_recall`、`synapse_neighbors`、`decay_weight`）；测试 `hebbian_synapse_recall_and_usage_boost` |
| F5 | 检索使用强化（`usage` 表 + `importance` 加 `0.15·ln(1+hits)`） | DONE | CLI recall / MCP recall / `context::build` 调 `record_recall`；测试同上 |
| F6 | 交接包 `qb handoff` / MCP `quillbox_handoff` | DONE | `handoff.rs`；测试 `handoff_composes_status_risks_changes_and_next_steps` |
| F7 | 人机协同理论文档 `docs/HUMAN_AGENT_COLLAB.md`（概念地图 / 五层缰绳 / 权限梯度 L0–L3） | DONE | 文档 + SKILL.md / AGENTS.md 约定块同步更新 |
| F8 | 第二轮开源调研（A-mem / Hopfield-layers / HippoRAG 2 / Guardrails） | DONE | `docs/RESEARCH.md §7`（含删除记录 §8） |

## I. 真实场景反馈修复（2026-12-29，三场景实测）

| # | 问题（场景实测） | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| I1 | 长中文查询 OR 回退误召回/长自然语言问句 0 命中 | DONE | 强词覆盖率闸门（≥2 字符，min(半数,3)）+ 闸门后须有直接命中；测试 `or_fallback_requires_strong_terms_so_long_cjk_queries_stay_absent`；三场景回归 |
| I2 | 大语料/导入语料导致 lint 噪声与 O(n²) 超时 | DONE | `[lint] exclude_paths`（链接合法性取全量文件）+ near-duplicate 尺寸剪枝与 topic 预计算 + 极性冲突对称平衡 0.3；场景 3 lint 29 issues/18.7ms（release），场景 2 配置可排除 corpus |
| I3 | 回环/文档 IP 被 PII 规则误报 | DONE | `privacy::is_benign_ip`（0.0.0.0、127/8、192.0.2/24、198.51.100/24、203.0.113/24） |
| I4 | 场景 2 报告：`confidence.low` 区分度低、chunk 含 frontmatter 挤占预算、reindex/索引体积、孤立代理字符、抽取跳过含 token 治理文档 | TODO | 登记为下一迭代（见 `showcase/EVALUATION.md` §6） |
| I5 | 引擎 80 线程检索 P95 483ms（目标 200ms）；HTTP 原型 Python GIL 限制 | TODO | 预编译语句/连接池/路内裁剪/可选 LRU；生产用 Rust 服务（`showcase/EVALUATION.md`） |

## H. 第四轮：可复现性（RESEARCH §7.5 最后一项）

| # | 条目 | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| H1 | 内容寻址 chunk id（`chk-<16hex>`）+ 索引清单 manifest（身份不符 fail-closed 自动重建） | DONE | `index.rs`（`content_id`/`chunk_content_id`/`manifest` 表/`stamp_manifest`/`manifest_status`）、`project.rs`（`index()` 自动 `sync_with` 重建）、CLI `qb status` / MCP status 输出 `manifest`，recall 命中带 `chunk_hash`；测试 `index::tests::content_addressed_chunk_hash_is_stable_across_rebuild_and_manifest_detects_drift`、`project::tests::index_auto_rebuilds_when_manifest_is_missing_or_tampered` |

## G. 第三轮：神经元/图谱/守卫（原「暂缓候选」，已全部落地）

| # | 条目 | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| G1 | Hopfield softmax 精化（β）+ 检索置信度（熵），低置信度转人工复核 | DONE | `hopfield.rs`（`softmax`/`entropy_norm`/`assess`/`refine_weights`，β=6、阈值 0.35；置信度以相对 RRF=rrf/max_rrf 为兼容度，避免 min-max 放大）；`index::search_chunks_assessed`、`Explain.confidence/low_confidence`；CLI 低置信度警告、MCP `confidence` + note；测试 `hopfield::tests::*`（2）、`index::tests::confidence_is_low_for_dispersed_hits_and_high_for_clear_winner`、MCP `recall_reports_confidence_and_flags_dispersed_hits`、recall_quality 第 7/8 条 |
| G2 | PPR 多跳检索 + 带 `edge_kind/source_counts` 的通用边表 | DONE | `edges(src,dst,kind,weight,source_counts)` + `Index::rebuild_edges/edges`（mention/supersede/tag/synonym/synapse）；`ppr.rs::personalized_pagerank`（damping 0.5、tol 1e-9、悬空质量回退）；检索 `ppr` 路（权重 0.55、前 3、`PPR_MIN_MASS=0.01`、豁免覆盖率闸门、默认排除 superseded）；测试 `ppr::tests::*`、`index::tests::ppr_multi_hop_reaches_tag_linked_document_and_edges_carry_source_counts`、recall_quality 第 6 条（噪声边） |
| G3 | 同义边（trigram/编辑距离近邻，阈值+上限+短词过滤） | DONE | `synonym.rs`（阈值 0.6、每节点 ≤100、归一化后 ≤2 字过滤、trigram Jaccard 与归一化编辑相似取 max）；`rebuild_edges` 生成 `tag:<a> — synonym → tag:<b>`；测试 `synonym::tests::*` + G2 集成用例（借同义标签 2 跳召回） |
| G4 | `[lint]` 按规则 `on_fail` 动作（warn/error/fix 建议）与统一 `ValidationOutcome` | DONE | `LintConfig.on_fail`（off/filter、info/warn/error、exception、fix/fix_reask 附 `LintIssue.fix`，优先级高于 severity）、`lint::rule_fix`、`lint::outcome -> ValidationOutcome{passed,errors,warnings,infos,messages,fixes}`；`PreflightReport.outcome` 与 MCP `write_doc.validation`；测试 `lint::tests::on_fail_actions_drop_escalate_and_attach_fix_suggestions` |
| G5 | 桌面端「待批准提案」面板 | DONE | Tauri IPC `proposals` / `proposal_decide`（by="desktop"）；UI `Proposals.tsx`（待批准/已裁决列表、批准二次确认、拒绝可填理由）、Sidebar「治理 · 待批准提案」高亮计数；测试 `Proposals.test.tsx`（3 项）、`Sidebar.test.tsx` 更新 |
| G6 | 写时演化提案（新文档 similar[] ≥ 阈值时建议加链接/卡） | DONE | `similar::evolution_hints`（≥0.65 `merge_or_supersede`、≥0.45 `strengthen_link`）；MCP `write_doc` 返回 `evolution[]`；测试 `similar::tests::*`、MCP `write_doc_reports_similar_documents` |

## J. 本轮（2026-12-29 晚）：体验/默认应用/置信度/脱离 SQLite

| # | 条目 | 状态 | 交付 / 证据 |
| --- | --- | --- | --- |
| J1 | qb 桌面界面无法滚动查看下方内容 | DONE | `ui/src/styles.css`：`.main` 补 `min-height:0; overflow:hidden`（子级 `.scroll` 恢复滚动）；UI 已重建 |
| J2 | Quillbox 成为 Windows `.md/.markdown` 默认打开应用（含独立 md 打开） | DONE | `qb shell-register-md` + `quillbox.exe --register-md`（HKCU 22 个注册表值：ProgID `Quillbox.Markdown`、Applications、Capabilities、RegisteredApplications、OpenWithProgids）；安装到 `%LOCALAPPDATA%\Quillbox\Quillbox.exe`；桌面端新增独立文件模式（不入项目也能预览/编辑/保存 `.md`）与 `tauri.conf.json` fileAssociations；Windows UserChoice 需用户在弹窗点「始终」（系统保护） |
| J3 | 置信度公式尺度敏感/惩罚候选数（场景 2 7/8 全 low） | DONE | `hopfield::assess` 改为尺度鲁棒：`confidence = 0.7·(s1−s2)/s1 + 0.3·HHI 归一化集中度`，阈值校准 0.12；新增小/大语料校准测试（尺度不变、长尾不惩罚、大语料明确赢家 vs 并列）；`Explain` 增加 margin/concentration；实测纯并列/相邻 RRF 名次仍正确判 low |
| J4 | 脱离 SQLite，改用 Tantivy 单引擎（倒排+stored fields+BM25+mmap+延迟提交） | DONE | `engine.rs`（Tantivy schema/共享注册表/延迟提交/跨进程刷新/软写入，`WRITER_HEAP=128MB`）+ `index.rs`（API/检索语义保持）+ `layout.rs`（`.quillbox/index/`）+ `project.rs`（sync flush）；`docs/STORAGE_ENGINE.md` 记录架构与对比（场景3 14.5MB→1.3MB/0.30s；场景1 188MB→16MB/12.8s；场景2 272MB→64MB/75s；场景2 preflight 由 17+ 分钟超时降到 64s、排除只读语料后 0.2s ok；80 线程 0 错误）；全量测试 90 lib+10 e2e+5 long_horizon+1 recall_quality+1 resilience+14 MCP 全绿；跨进程 MCP 提议→CLI 批准→MCP 可见实测通过 |
| J5 | 企业/多项目/教务/个人/智能体长线任务调研与前瞻设计 | DONE | `docs/ENTERPRISE_OPC_PERSONAL_AGENT.md`（痛点地图、P0–P2 差距、2027 趋势、T1–T7 测试扩展规划、20 条来源） |

## K. 由第 4/5 项调研产生的后续 backlog（待排期）

| # | 条目 | 优先级 | 说明 |
| --- | --- | --- | --- |
| K1 | 工作区（workspace）与多项目联邦检索/跨项目 promote 审批 | P1 | `quillbox.workspace.toml`、跨项目 recall/context、项目注册表 |
| K2 | 多智能体任务台账 + 区域锁/租约（owner+TTL）+ 成本/额度计量 | P1 | 长线多会话协同防覆盖；审计可追溯到 agent 身份 |
| K3 | 定期 consolidate / 知识体检报告（过期/冲突/低置信/重复/漂移） | P1 | `qb digest --days 7/30`，可接入定时任务 |
| K4 | 角色/权限域与审计导出（RBAC/ACL、审计 JSONL 导出到 SIEM） | P1 | 企业治理最小集 |
| K5 | 教务域包（排课约束求解 sidecar：连堂/走班/教师雷点/场地；考务/职评/收费/党群模板） | P2 | 学校真实教务落地 |
| K6 | 连接器与剪藏（飞书/Confluence/Notion/邮箱/浏览器/PDF/Office 抽取） | P2 | 企业知识孤岛与个人收集入口 |
| K7 | 个人/OPC 年度台账模板（inbox、客户/合同/发票、周月报、合规清单） | P2 | 一人公司场景 |
| K8 | 可选本地小参数向量模型 sidecar（query 改写/重排/语义补充，混合检索） | P2 | 非必需，按需增强 |
| K9 | 新增长线复杂测试 T1–T4（`tests/long_horizon.rs`）与 T7 引擎基准对比 | DONE | `crates/quillbox-core/tests/long_horizon.rs`（5 项全绿）+ `showcase/03-high-school/evidence/tantivy_*.json` |
