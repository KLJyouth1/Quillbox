# 技术调研与移植记录（v0.6 检索升级）

> 目标：结合本地 Marguerite 的上下文 / 知识库 / 记忆 / 思维 / 产物管理 / 经验 / 类脑 / 向量 / 切片 / 权重等技术，并调研 GitHub 开源项目与论文，把有价值的机制移植进 Quillbox；参考仓库**用完提炼后删除**（§6）。

## 1. 来源与处理方式

| 来源 | 方式 | 说明 |
| --- | --- | --- |
| `<local-workspace>/Marguerite`（本地主项目） | **只读**调研（两个 Explore 代理逐文件提炼，未修改任何文件、未执行代码） | `core/src/memory/*`（~40 文件）、`core/src/kb/*`（24 文件）、`core/src/context/*`（22 文件） |
| `rohitg00/agentmemory` v0.9.41（Apache-2.0，TypeScript） | gh-proxy 镜像下载 tarball → 解压只读提炼 → **已删除** | 持久记忆守护进程：BM25+向量+图谱、衰减遗忘、supersede、token 预算 |
| `xerj-org/xerj` v1.0.0-rc.107（Apache-2.0，Rust） | 同上 → **已删除** | 单二进制本地搜索引擎 + MCP：混合检索、token 预算、双时态记忆 |
| `MiaoJieF/Flowmd`、`anthropics/rattle` | 更早轮次克隆提炼 → 已删除 | 编码无损往返 / `.qbpkg`（见 ARCHITECTURE §8）；SKILL 格式 / 契约不变量 |

**论文与方法引用**（未克隆，作为设计依据）：Cormack, Clarke & Buettcher 2009 *Reciprocal Rank Fusion*（k=60）；Robertson & Zaragoza 2009 *BM25*；Dasgupta, Stevens & Navlakha 2017 *A neural algorithm for a fundamental computing problem*（FlyHash）；Packer et al. 2023 *MemGPT*（上下文分页）；Park et al. 2023 *Generative Agents*（recency / importance / relevance 加权）；Edge et al. 2024 *GraphRAG*；Gutiérrez et al. 2024 *HippoRAG*（PPR 图谱召回）；FSRS（free spaced repetition scheduler，exp 遗忘曲线）。

## 2. 本次已落地（v0.6 检索升级）

| 机制 | 来源 | 落点 | 关键参数 |
| --- | --- | --- | --- |
| 多路召回 + RRF 融合 | Marguerite `kb/fusion.rs`、`memory/retrieval.rs`；agentmemory `hybrid-search.ts`；xerj `xerj-mcp/hybrid.rs` | `index.rs::search_chunks` | 三路：A 正文+标题 BM25（8:1）、B 标题路径优先（1:0）、C 文件元信息列 `{title task tags summary}`；每路 top 50；`RRF_K=60`，路权 1.0 / 0.6 / 0.8 |
| 四因子加权 | Marguerite `memory/retrieval.rs`（0.40 相关 + 0.10 时效 + 0.50 重要度…） | 同上 | `final = 0.70·norm(RRF) + 0.15·retention + 0.15·norm(importance)`；norm 为候选集内 min-max（全同分 0.5）；同分按 rel_path → 行号 → file_id 稳定排序 |
| 半衰期衰减（时效） | Marguerite `memory/curve.rs`（`exp(-Δt/S)`，`S=半衰期/ln2`） | `retention_factor` | 半衰期：doc/card/script 90 天、report 14 天、log 7 天；`updated` 起算 |
| 可解释重要度 | Marguerite `memory/importance.rs`（规则信号累加 + 阈值） | `importance_raw` | `0.35·ln(1+refs) + 类型权重(card 1.0 / doc 0.6 / script 0.5 / report 0.4 / log 0.2) + 状态加成(active +0.3 / stale −0.2 / superseded −0.5)` |
| 查询虚词过滤 + AND→OR 回退 + 覆盖率闸门 | Marguerite `memory/segment.rs`（`searchable_terms` 去虚词、先 AND 后 OR）、`memory/scoring.rs`（相对截断、无绝对分数地板） | `filter_query_terms` / `search_chunks_including` | 中英虚词表（的/了/是/什么/怎么/the/of…）过滤，全滤空回退原词；多词 AND 零命中转 OR；**OR 模式下候选需命中 ≥ 一半查询词（字面）** 才保留，防止胡乱查询破坏 absent 语义 |
| 被替代旧卡默认移出召回 | agentmemory `indexMemory`（`isLatest===false` 移出索引：「召回旧事实比召回不到更糟」） | `search_chunks` 默认 `f.status <> 'superseded'` | `search_chunks_including(q, limit, true)` 显式可见旧卡 |
| MCP 工具注解 | agentmemory `tools-registry.ts`（readOnlyHint 等四元组） | `quillbox-mcp::tool_specs` | 只读工具 `readOnlyHint:true`；`write_doc/adopt/import` 为写入；全部 `openWorldHint:false` |

已补测试：`search_chunks_v2_relaxes_and_matches_metadata_route`（OR 回退 / 虚词过滤 / tags 元信息路）、`search_chunks_v2_weights_active_referenced_docs_higher`（重要度权重）、`search_chunks_excludes_superseded_by_default`、MCP `initialize_and_list_tools`（断言 annotations）。

## 3. 更早落地（v0.1–v0.5，详见 ARCHITECTURE §8）

分块口径（ATX 标题、标题路径、600 字符、1-based 行区间）· absent 态 · 知识卡 L1 + 显式 supersede · lint 规则（断链/证据/同主题/过期/孤立…）· 知识包 `.qbpkg` 导出/导入 · 全局库 promote/`--global` · 复用 `qb reuse` · 审计 `qb audit` · 编码无损往返（UTF-8/BOM/GB18030）。

## 4. 已评估、暂不移植（及理由）

| 候选 | 来源 | 不移植理由 |
| --- | --- | --- |
| 向量/嵌入检索（sqlite-vec / fastembed / HNSW） | Marguerite `embedding.rs`/`vector.rs`、xerj `vector`/HNSW | 需外部模型或扩展；Marguerite 自测其 `local-hash` 通道无真实语义信号（100 维 hash `LOCAL_HASH_IS_SEMANTIC=false`，同族改述 p50 0.137 vs 异族 0.104，无阈值可分）。Quillbox 保持单二进制零模型；将来接真模型时沿用「模型戳记 + semantic=false 如实上报」纪律 |
| FlyHash 稀疏投影 | Marguerite `flyhash.rs`（2048 维、Top-102、64×16 WTA） | Marguerite 已把它移出打分（粗排净贡献为负），只用于去重/聚类；Quillbox 暂无需 |
| ~~双时态 `as_of` 检索~~ ✅ | xerj `valid_from/valid_at/invalid_at`、Marguerite `temporal.rs` | 已落地近似版：`search_chunks_as_of`（CLI `--as-of` / MCP `as_of`），基于 created/updated 的可见性 |
| ~~繁简折叠~~ ✅ | xerj `xerj_cjk` t2s 表 | 已落地：`t2s.rs`（3221 对，生成自 OpenCC `TSCharacters.txt`，Apache-2.0），index_tokens/query_terms 同折 |
| LLM 整合/压缩/重排/query expansion | Marguerite consolidation/retrieval reranker、agentmemory Xenova、xerj rerank provider | 需模型；Quillbox 保持离线确定性（只收确定性规则） |
| 9 层记忆楼层、会话记忆、synapse 共现重排、同义词扩展 | Marguerite `layers.rs`、`sensory/short_term`、`synapse.rs`、`cross_project.rs` | Quillbox 是文档库非会话记忆体；synapse 与同义扩展记入 backlog |
| xerj 的 WAL/segment/ES 兼容/多租户 | xerj engine | 规模远超本地知识库 |

## 5. 留作后续（高价值、本次未做）

1. ~~**上下文包 `qb context` / MCP `quillbox_context`**~~ ✅ 已落地（见 DETAILED_DESIGN §4.15）：按 token 预算打包（`estimate_tokens`：非 ASCII 1/字、ASCII /4；xerj `bytes/4` 与「超预算降级为 locator」；Marguerite `handoff/carry` 的 must_carry 判据与逐条整条跳过；头尾截断 20k/4k）。
2. **隐私脱敏**：~~作 lint `secret-leak`~~ ✅ 已落地（`privacy::scan_secrets`，PEM/Bearer/常见前缀/凭据赋值/URL 凭据，占位符不误报）；✅ 续：邮箱/IP/电话识别（`scan_pii`）、`redact` 多趟不动点 fail-closed、lint `pii-leak`、`qb promote --redact` 共享前改写。
3. ~~**去噪与完整性**~~ ✅：lint `low-information`（too_short / punctuation_spam / low_information）与 `stale-index`（索引 vs 磁盘 size 对账；修复了 sync 在身份写入前测 size 的 bug）。
4. **极性冲突**：`polarity.rs`（「不要 X」vs「要 X」重叠 ≥0.6 判冲突）用于卡片写入去重。
5. ~~**近重复提示**~~ ✅ lint `near-duplicate` 已落地（token 集合 Jaccard ≥ 0.65，集 ≥ 12 tokens）；写入时 advisory 提示仍待。
6. **检索回归夹具**：固定 query→期望 top-1 的评测集与门槛（Marguerite `recall_probe.rs`、xerj bench）。

## 6. 删除记录（2026-12-29）

按「克隆 → 提炼 → 删除」原则，以下目录已删除（结论均在本文与 docs/ 内）：

- `<local-temp>/refs\gh\agentmemory\`、`<local-temp>/refs\gh\xerj\`
- `<local-temp>/refs\dl\agentmemory.tar.gz`、`<local-temp>/refs\dl\xerj.tar.gz`
- 更早轮次的 `<local-temp>/refs\flowmd\`、`<local-temp>/refs\rattle-dl\`、`<local-temp>/refs\rattle-skills\`

## 7. 第二轮：神经元 / 记忆图谱 / 守卫（A-mem · Hopfield-layers · HippoRAG 2 · Guardrails，2026-12-29）

> 来源：`<local-temp>/refs\gh2\{amem,hopfield,hipporag,guardrails}`（只读调研，未执行其中任何代码；调研后已删除，见 §8）。

### 7.1 A-mem（Zettelkasten 风格 agent 记忆，MIT）

- **数据结构**：`MemoryNote{content,id(uuid4),keywords,context,category,tags,links[],timestamp,last_accessed,retrieval_count,evolution_history[]}`；`evolution_history` 记演化；`evo_threshold=100` 时 `consolidate_memories()` 重建整套向量索引。
- **写入演化**：新笔记先向量 top-5 近邻 → LLM 输出 `{should_evolve, actions:[strengthen|update_neighbor], suggested_connections, tags_to_update, ...}`；`strengthen` 加 `links` 并改自身 tags，`update_neighbor` 原地改写邻居的 tags/context（无版本、无审计）。**无显式相似度阈值**。
- **检索**：向量 top-k + 沿 `links` 补邻居（标 `is_neighbor`）。
- **瑕疵**：`add_note` 根本没调 `analyze_content`；`retrieval_count/last_accessed` 声明了却从不更新；`update_neighbor` 用位置序号索引字典，脆弱；邻居被覆盖无审计——与 Quillbox「单一事实源 + supersede」冲突。
- **Quillbox 落点**：① 邻居扩展检索 → 已实现的 `assoc` 联想路（零字面重合也能带出）；② `retrieval_count/last_accessed` 的反面教材 → 我们的 `usage(file_id,hits,last_hit_at)` 真正写入并被 `importance` 消费；③ 写时演化去 LLM 化：用 FTS5 近邻 + 标签重合 + `similar.rs` 的 Jaccard 出 advisory/提案，**不原地改写**（冲突走 supersede / 提案-批准）。

### 7.2 Hopfield-layers（ml-jku，Modern Hopfield Network 的 PyTorch 层）

- **核心更新**（`hflayers/functional.py`）：`ξ_{t+1} = Xᵀ softmax(β · X ξ_t)`；`scaling=β` 默认 `1/sqrt(head_dim)`；`update_steps_max` 默认 0（单步 = 标准注意力），多步迭代直到 `‖ξ_new−ξ_old‖₂ < update_steps_eps(1e-4)`（逐 head 维护 `update_active_heads`）；支持 `key_padding_mask/attn_mask`（置 -inf）；`HopfieldPooling`（可训练 pooling_weights）、`HopfieldLayer`（lookup_weights/target_weights）、`HopfieldEncoder/DecoderLayer` 可换掉 Transformer 层。
- **能量/容量**：`E = -lse(β, Xᵀξ) + ½ξᵀξ + const`；三类不动点（全局平均 / 亚稳态 / 单 pattern）；容量随维度指数增长；单步即收敛当 pattern 分离。代码未直接实现能量函数。
- **论文**：Ramsauer et al. 2020 *Hopfield Networks is All You Need*；Krotov & Hopfield 2016 *Dense Associative Memory*。
- **Quillbox 落点**：① 「association」的轻量工程化 → 已实现 `synapses` Hebbian 共召回（`record_recall` 同批前 5 两两 +1、上限 8、6h 未重逢 ×0.9 衰减、<0.05 剪枝、`assoc` 路权重 0.5 并入 RRF）；② 后续：对候选分数做 `softmax(β·s)` 精化 + 分布熵/top1 占比作为「检索置信度」，低置信度提示人工复核（暂缓，需调参与评测）。

### 7.3 HippoRAG 2（OSU-NLP，MIT）—— 海马体索引（知识图谱 + 个性化 PageRank）

- **数据**：`EmbeddingStore` 按 `hash_id = prefix + md5(content)` 内容寻址；`index_manifest.json` 绑定模型/归一化/组件身份，不符则 fail-closed 拒绝加载。
- **建图**：OpenIE（NER + 三元组，RDF 风格、去重、长度==3）→ 实体节点 `md5(entity)`；`add_fact_edges`（同 chunk 三元组 `(s,o)` 边 `weight+=1` 并记 `source_counts[chunk_id]`）；`add_passage_edges`（chunk ↔ 实体，权 1.0）；`add_synonymy_edges`（实体向量 KNN，`topk=2047`，阈值 0.8，每节点 ≤100，过滤去非字母数字后长度 ≤2 的实体；`edge_kind ∈ fact/synonym/fact+synonym`）。删除 chunk 时按 `source_counts` 扣减，归零且无 synonym 才删边。
- **在线检索**：`fact_scores = query·fact` 归一 → `linking_top_k=5` →（可选 LLM 重排）→ 以入选事实的 s/o 实体为种子（权重 `fact_score / 该实体出现过的 chunk 数` 度归一化）→ 仅保留 top-5 实体 → passage 节点权重 = `normalized_dpr_score * passage_node_weight(0.05)` → `personalized_pagerank(damping=0.5, undirected, weights='weight')` → passage 分数排序。`retrieve_ircot`：最多 `max_qa_steps`(默认 1) 步「检索→thought→再检索」，分数 `max` 合并。
- **论文**：Gutiérrez et al. 2024 *HippoRAG: Neurobiologically Inspired Long-Term Memory for LLMs*（NeurIPS 2024）；HippoRAG 2 (2025) *From RAG to Memory: Non-Parametric Continual Learning for LLMs*。
- **Quillbox 落点**：① 已有 `links` 边表（A 正文提及 B）+ 新增 `synapses`，都由来源文件派生、`remove()` 时清理——与「来源计数」同原则；② 后续候选：带 `edge_kind/source_counts` 的通用边表 + `personalized_pagerank`（幂迭代、damping 0.5）多跳检索路（替代 1-hop 联想），把「实体/标签」也作为节点——暂缓（需先有评测夹具，避免噪声边淹没词法路）；③ 内容寻址 + manifest 校验可强化 `reindex` 的可复现性（暂缓）。

### 7.4 Guardrails（guardrails-ai，Apache-2.0）—— 校验器 + 失败动作

- **Validator 基类**：`rail_alias`、`validate(value, metadata) -> ValidationResult`（`PassResult` / `FailResult{error_message, error_spans, fix_value}`）；`@register_validator(name, data_type)` 注册表；`Guard.use(*validators, on="$"|"messages"|"$.json.path")`；RAIL XML 声明字段 `validators="a;b"` 与 `on-fail-<alias>="..."`（默认 NOOP）。
- **OnFailAction**：`REASK, FIX, FILTER, REFRAIN, NOOP, EXCEPTION, FIX_REASK, CUSTOM`；`FIX→fix_value`；`FILTER/REFRAIN` 递归剔除/置空；`FIX_REASK` 复检仍 Fail 则转回问。
- **Runner**：`for index in range(num_reasks+1)`：prepare→call→parse（`prune_extra_keys`、`coerce_types`，解析失败 `NonParseableReAsk`）→ schema 校验 → validator 服务校验 → `ValidationOutcome{rawLlmOutput, validatedOutput, reask, validationPassed, validationSummaries, error}`；reask 时只带失败字段子 schema + 上次响应 + 错误信息；多 validator 修复用三方合并（`diff_match_patch`）。
- **HITL**：源码/docs 未见内置 human-in-the-loop / 风险分级——治理分级要自建。
- **Quillbox 落点**：① lint 规则的「错误消息 + 严重度 + 可修复」≈ `FailResult{error_message, fix_value}`；② 提案-批准台账 ≈ `OnFailAction` 中 `EXCEPTION`（人裁决）与 `FIX` 的组合；③ 后续候选：`[lint]` 支持按规则 `on_fail = warn|error|off` 已部分等价（`severity` / `disabled`），可再加 `fix` 提示字段与统一 `ValidationOutcome` 包裹 MCP 写入返回。

### 7.5 第二轮候选移植清单（★ 第三轮已全部落地，见 §9）

| 候选 | 来源 | 价值 | 状态 |
| --- | --- | --- | --- |
| Hopfield softmax 精化 + 熵置信度 | Hopfield-layers | 高 | ✅ 已落地：`hopfield.rs`（β=6、相对 RRF 兼容度、阈值 0.35、多步精化函数）；CLI/MCP `confidence` + 低置信度人工复核提示 |
| PPR 多跳检索 + 带来源计数的通用边表 | HippoRAG 2 | 高 | ✅ 已落地：`edges` 表（mention/supersede/tag/synonym/synapse + source_counts）、`ppr.rs`（damping 0.5）、检索 `ppr` 路 0.55；recall_quality 扩展噪声边断言 |
| 同义边（编辑距离/trigram 近邻） | HippoRAG 2 | 中 | ✅ 已落地：`synonym.rs`（max(trigram Jaccard, 归一化编辑相似) ≥ 0.6，短实体过滤，每节点 ≤100） |
| 规则 `on_fail` 细粒度动作 + `fix` 建议 | Guardrails | 中 | ✅ 已落地：`[lint.on_fail]`（off/info/warn/error/fix，优先级高于 severity）+ `LintIssue.fix` + `ValidationOutcome`（`PreflightReport.outcome`、MCP `write_doc.validation`） |
| 写时演化（`strengthen` 生成链接/提案） | A-mem | 中 | ✅ 已落地：`similar::evolution_hints` + MCP `write_doc.evolution[]`（只建议不自动改） |
| 内容寻址 chunk id + manifest | HippoRAG 2 | 低 | ✅ 已落地（第四轮）：`chunks.content_hash`（`chk-<16hex>`，标题路径+块正文的 sha256 前 16 位）+ `manifest` 表（schema/chunker/tokenizer/scoring/app_version/built_at）；`Project::index()` 校验失败自动全量重建；`qb status`/MCP status 显示 manifest，recall 命中带 `chunk_hash` |

### 7.6 本轮已落地的创新（代码位置）

| 能力 | 文件 | 测试 |
| --- | --- | --- |
| 解释性召回 `--explain` / MCP `explain` | `index.rs::search_chunks_explained`、`cli/main.rs`、`mcp/lib.rs` | `explain_breaks_down_score_and_reports_routes` |
| Hebbian 联想突触 + `assoc` 路 | `index.rs`（synapses 表、`record_recall`、`synapse_neighbors`、`decay_weight`） | `hebbian_synapse_recall_and_usage_boost` |
| usage 强化（间隔重复式） | `index.rs`（usage 表、`importance_raw` 加 `0.15·ln(1+hits)`）；CLI/MCP/`context::build` 调 `record_recall` | 同上（`importance_raw` 比较） |
| 完成前自检门禁 `preflight` | `preflight.rs`、CLI `Preflight`、MCP `quillbox_preflight` | `preflight_fails_with_strays_and_passes_after_adopt`、`preflight_and_proposal_tools_flow` |
| 提案-批准台账 | `proposals.rs`、`index.rs`（proposals 表）、CLI `propose/approvals/approve/reject`、MCP `quillbox_propose/proposals` | `proposal_must_be_approved_by_human_before_execute`、`reject_records_reason_and_unknown_kind_fails` |
| 交接包 `handoff` | `handoff.rs`、CLI `Handoff`、MCP `quillbox_handoff` | `handoff_composes_status_risks_changes_and_next_steps` |

## 8. 删除记录（第二轮，2026-12-29）

- `<local-temp>/refs\gh2\{amem,hopfield,hipporag,guardrails,letta}\`、`<local-temp>/refs\dl\{amem,guardrails,hipporag,hopfield,letta}.tar.gz`（letta tar 仅 20KB 为失败下载，已跳过）——提炼结论均在本文 §7 与 `docs/HUMAN_AGENT_COLLAB.md`，按「克隆 → 提炼 → 删除」原则已删除。

## 8.5 第四轮落地（RESEARCH §7.5 最后一项，2026-12-29）

| 能力 | 文件 | 契约 | 测试 |
| --- | --- | --- | --- |
| 内容寻址块 ID | `index.rs::content_id/chunk_content_id`、`chunks.content_hash`、`ChunkHit.chunk_hash` | `chk-<sha256 前 16 位>`，输入 `heading_path + "\n" + text`（统一 CRLF→LF）；跨重建/跨库稳定，改字即变 | `index::tests::content_addressed_chunk_hash_is_stable_across_rebuild_and_manifest_detects_drift` |
| 索引清单 + fail-closed 自动重建 | `index.rs`（`manifest` 表、`expected_manifest`、`stamp_manifest`、`manifest_status`）、`project.rs`（`Project::index()` 校验失败 → `sync_with` 自动重建，`sync()` 末尾打戳） | 身份键：schema=2、chunker、tokenizer（含 t2s:3221）、scoring（RRF 权重/Hopfield/synonym/ppr）、app_version；不匹配时不复用缓存 | `project::tests::index_auto_rebuilds_when_manifest_is_missing_or_tampered` |

## 9. 第三轮落地（BACKLOG §G，2026-12-29）

| 能力 | 文件 | 关键参数 / 契约 | 测试 |
| --- | --- | --- | --- |
| Hopfield 检索置信度 + 多步精化 | `hopfield.rs`、`index.rs::search_chunks_assessed`、CLI/MCP recall | β=6、top 8、`confidence=1-H_norm`、`low<0.35`、兼容度=相对 RRF；`refine_weights` 多步至 L2<1e-4 | `hopfield::tests::*`、`index::tests::confidence_is_low_for_dispersed_hits_and_high_for_clear_winner`、MCP `recall_reports_confidence_and_flags_dispersed_hits` |
| 通用边表 + PPR 多跳 | `index.rs`（`edges`、`rebuild_edges`、`ensure_edges`）、`ppr.rs`、`project.rs` | kind=mention/supersede/tag/synonym/synapse；`source_counts` JSON；damping 0.5、tol 1e-9、悬空回退；`ppr` 路权 0.55、top 3、min mass 0.01 | `ppr::tests::*`、`index::tests::ppr_multi_hop_reaches_tag_linked_document_and_edges_carry_source_counts`、recall_quality 第 6 条 |
| 同义边 | `synonym.rs` | 归一化只留字母数字汉字；≤2 字过滤；`max(3-gram Jaccard, 1-lev/maxlen) ≥ 0.6`；每节点 ≤100；`a<b` 去重 | `synonym::tests::*` |
| `[lint.on_fail]` + `ValidationOutcome` + fix | `config.rs`、`lint.rs`、`preflight.rs`、MCP `write_doc` | off/filter、error/exception、warn/reask、info/noop、fix/fix_reask；`rule_fix` 每条规则默认建议；`outcome()` 汇总 | `lint::tests::on_fail_actions_drop_escalate_and_attach_fix_suggestions`、MCP `write_doc_reports_similar_documents` |
| 写时演化建议 | `similar.rs`、MCP `write_doc` | ≥0.65 `merge_or_supersede`、≥0.45 `strengthen_link`；只建议 | `similar::tests::*`、MCP `write_doc_reports_similar_documents` |
| 桌面端待批准提案面板 | `src-tauri/src/lib.rs`（`proposals` / `proposal_decide`）、`ui/src/components/Proposals.tsx`、`Sidebar.tsx`、`App.tsx`、`api.ts`、`types.ts` | 待批准/已裁决列表；批准二次确认（写明后果）；拒绝可填理由；`by="desktop"` 审计 | `Proposals.test.tsx`（3）、`Sidebar.test.tsx` |
