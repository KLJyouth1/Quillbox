# Quillbox 详细设计

> 与代码同步的模块规格说明。路径遵循 `crates/quillbox-core/src/*.rs`、`crates/quillbox-cli/src/main.rs`、`src-tauri/src/lib.rs`。

## 1. 数据模型

### 1.1 `Meta`（文件身份，写在文件自身）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | string | `qb-<uuid32>`，全局唯一 |
| `kind` | `doc` / `script` / `report` / `log` / `card` | 决定默认 TTL 与目录：doc/script/card 无 TTL；report 14 天；log 7 天；card → `cards/` |
| `kind_name` | string | 自定义 kind id（`config.toml [[kinds]]` 注册，如 `adr`）；空 = 用 `kind` 枚举名。`Meta::kind_key()` 返回它（写回 `qb_kind`、索引 `kind` 列、`--kind` 过滤、MCP/界面展示） |
| `status` | `draft` / `active` / `stale` / `archived` / `trashed` / `superseded` | 生命周期状态；`trashed` 仅由回收站写入；`superseded` 由显式 supersede 写入 |
| `source` | `agent` / `human` / `adopted` | 来源 |
| `session` | string | 产出会话（可空） |
| `task` | string | 产出任务（可空） |
| `created` / `updated` | RFC3339 UTC 秒 | `updated` 仅在正文哈希变化或状态变更时刷新 |
| `ttl_days` | int? | 生命周期天数；空 = 长期保留 |
| `hash` | string | 正文归一化换行后的 sha256 |
| `tags` | string[] | 标签 |
| `origin` | string | 收编前的原始相对路径（相对项目根，`/` 分隔） |
| `supersedes` | string | 仅知识卡：被本卡显式替代的旧卡（id / 相对路径 / 文件名），写入 `qb_supersedes` |

### 1.2 `Entry`（索引记录 = 身份 + 派生信息）

`meta` + `rel_path`、`size`、`title`（正文第一个 `# ` 标题，否则文件名）、`summary`（首段截断）、`refs`（被其它受管正文或 `AGENTS.md` / `README.md` 提及的次数）、`days_left`（`ttl_days - age_days(updated)`；负数 = 超期；空 = 长期）。

### 1.3 `Event`（审计）

`{ at, file_id, action, detail }`，`action ∈ {adopted, status, tick, gc, archive, restore, purge}`，写入索引 `event` 文档（events 镜像在内存，可重建）。

### 1.4 状态机

```
              ┌──────────── set-status ────────────┐
              ▼                                    │
  draft ──────────► active ──(超 TTL)──► stale ──► archived
    │                 │                    │
    └──── set-status / archive ────────────┘
                        │(gc：stale 满 stale_gc_days 且 refs=0 或 --force)
                        ▼
                     trashed ──(restore)──► 受管目录 / origin 位置
                        │(trash-purge --yes)
                        ▼
                     永久删除
```

## 2. 文件格式

### 2.1 Markdown：YAML frontmatter

```markdown
---
qb_id: qb-231caf573d84dbca38ec1d1d3297bfa
qb_kind: doc
qb_status: draft
qb_source: adopted
qb_created: "2026-12-29T09:09:00Z"
qb_updated: "2026-12-29T09:09:00Z"
qb_hash: e24d577698ab423f...
qb_origin: 架构重构方案.md
qb_supersedes: qb-9b31...   # 仅知识卡可选
---

# 正文……
```

- 解析器 `frontmatter.rs`：只识别首行的 `---`，到下一个 `---`/`...` 闭合；**未闭合视为正文**（不误吞）。
- 正文按**字节偏移切片**保留原始首尾换行（否则正文哈希在首次写盘后会变化，导致误判"被外部修改"）。
- 未识别的键（用户的 `title`、`tags` 等）原样保留；文件头的 UTF-8 BOM 会被剥离且写回时恢复。
- 值的编码：需要引号时用 JSON 字符串字面量（同时也是合法 YAML 双引号标量）。

### 2.2 脚本：首行注释元数据

按扩展名选注释前缀：`#`（sh/py/rb/ps1…）、`//`（js/ts/go/rs/c/cpp/java…）、`REM`（bat/cmd）、`--`（sql/lua）。

```bash
# qb-meta: {"id":"qb-…","kind":"script","status":"draft",…}
#!/usr/bin/env bash
…
```

### 2.3 编码与换行（v0.1.1）

- 读：先按 UTF-8 解码（识别并剥离 BOM），失败回退 `GB18030`；含 NUL 字节视为二进制并拒绝。
- 写：写回原编码与原换行风格（`textio::write_text`），保证"打开→保存"对未编辑内容无损。
- `sync` 遇到无法解码的单个文件跳过而不是中断整轮索引。

## 3. 模块规格

| 模块 | 对外 API | 不变量 |
| --- | --- | --- |
| `layout.rs` | `Layout::new/open/dir/docs/scripts/archive/trash/cache/db/config`、`rel_path`、`abs_path`、`is_inside` | 所有写操作目标必须 `is_inside(.quillbox)` |
| `meta_io.rs` | `load`、`save`、`transplant`、`update_meta`、`ensure_identity[ _loaded]`、`content_hash`、`write_atomic` | `transplant` 先完整写新文件再删源；已声明字段只保留不覆盖 |
| `project.rs` | `init`、`open`、`discover`、`index`、`sync`、`ttl_for`、`new_meta` | `sync` 幂等：内容未变时 `injected=0, refreshed=0` |
| `chunk.rs` | `split(rel_path, body)`、`split_markdown`、`split_plain`、`MAX_CHARS=600` | 代码围栏内 `#` 不算标题；行区间 1-based 且去首尾空行；超长行按字符硬切 |
| `index.rs` | `open`、`upsert`（同时重建块）、`remove`（同步清 links/usage/synapses/edges）、`get`、`by_path`、`list(Filter)`、`search`、`search_chunks(query, limit)`、`search_chunks_including/as_of/explained/assessed`、`record_recall(&ids)`、`synapse_neighbors`、`rebuild_edges/edges`、`save_proposal/proposals/proposal/count_pending_proposals`、`replace_links`、`link_edges`、`duplicates`、`count_by_status`、`log`、`events`、`set_status` | 索引是缓存，可整表重建；`chunks_fts.chunk_id` 与 `chunks.id` 一一对应；`links` 每次 sync 整表替换；`edges` 随 sync 重建（直接 upsert 时惰性 `ensure_edges`）；`synapses`/`usage` 随 `remove` 清理 |
| `scan.rs` | `scan_strays` | 只读；只看项目根（深度 ≤1）与 `watch_dirs`；跳过 `ignore_dirs` 与 `protected`（README.md / AGENTS.md / CLAUDE.md 等） |
| `adopt.rs` | `adopt(p, rels, dry_run)` | 1) 已在受管目录内跳过；2) 重名自动 `-2`/`-3`；3) 保留已声明 kind/status；4) 移后写 `adopted` 审计 |
| `lifecycle.rs` | `tick`、`gc(dry_run, force)`、`archive` | `tick` 只改状态不删；`gc` 只处理 `stale` 且满 `stale_gc_days`，`refs>0` 默认跳过 |
| `trash.rs` | `move_to_trash`、`list`、`restore(to_origin)`、`purge(older_than_days, dry_run)` | 回收站每个条目有 `.meta.json`；恢复冲突时自动去重名 |
| `guard.rs` | `report`、`clean_cache(dry_run)`、`human` | 只读统计 + 只清 `cache/` |
| `lint.rs` | `lint(p, idx) -> LintReport{checked, issues}`；`run_external_plugins`；`sort_issues`；`LintIssue{rule, severity, rel_path, line, message, hint, fix}` | 只读；规则 broken-link / secret-leak / pii-leak / low-information / stale-index / duplicate / near-duplicate / polarity-conflict / expired / orphan / missing-ttl / stale-draft / broken-supersede / claim-without-evidence / duplicate-topic；跳过代码块、行内代码与 URL；`[lint] exclude_paths` 排除只读语料（链接合法性仍以全量受管文件为准）；near-duplicate 先做尺寸剪枝、topic 集预计算；极性冲突需非对称重叠 ≥0.6 **且** 对称重叠（共享词/max）≥0.3 |
| `bundle.rs` | `export(p, idx, ExportOptions, out) -> BundleReport` | 标准 ZIP（store），自包含：README + manifest + 原件；links 只保留包内边 |
| `global.rs` | `home()`、`open_or_init()`、`open_if_exists()`、`promote(src, src_idx, ref, dst) -> PromoteItem` | 全局库本身是标准项目；promote 新 id、幂等、supersedes 改写为文件名 |
| `reuse.rs` | `find(p, idx, query, limit, global: Option<(&Project,&Index)>) -> ReuseReport` | 只出脚本；全文 + 文件名/标题/标签/任务兜底；查不到 found=false |
| `agents_md.rs` | `ensure_block(root)`、`apply` | 幂等；只改 begin/end 块内内容，块外一字不动 |
| `context.rs` | `estimate_tokens`、`build(p, idx, query, budget, limit) -> ContextPack` | `tokens_used <= budget`；超预算逐级降级 full→excerpt→locator；命中计入 usage/突触 |
| `t2s.rs` | `fold_t2s`、`fold_char` | 3221 对繁→简表，长度与位置不变 |
| `similar.rs` | `token_set`、`jaccard`、`top_similar` | 写入时近重复 advisory（Jaccard ≥ 0.45，排除自身/归档/被替代） |
| `privacy.rs` | `scan_secrets`、`scan_pii`、`redact` | 多趟到不动点（fail-closed）；占位符不被二次命中 |
| `preflight.rs` | `run(p, idx, strict, plugins) -> PreflightReport` | 只读；`ok = errors==0 && warns==0 && strays==0 && (!strict \|\| infos==0)` |
| `proposals.rs` | `preview/create/approve/reject`；`KINDS=[gc, trash_purge, adopt_all, cache_clean]` | `create` 无文件副作用；仅 pending 可裁决；批准/拒绝均写审计 |
| `handoff.rs` | `build(p, idx, days) -> HandoffPack` | 只读；五段 Markdown：现状 / 未决风险 / 最近变更 / 关键知识 / 下一步 |
| `hopfield.rs` | `softmax`、`entropy_norm`、`assess -> Confidence`、`refine_weights` | β=6、前 8 候选、`confidence=1-归一化熵`、`low = confidence < 0.35` |
| `ppr.rs` | `personalized_pagerank(nodes, edges, seeds, damping, max_iters, tol)` | 无向带权幂迭代；damping 0.5；悬空质量回退 reset；总质量守恒 |
| `synonym.rs` | `normalize_entity`、`trigram_jaccard`、`levenshtein`、`edit_similarity`、`similarity`、`synonym_pairs` | 阈值 0.6；每节点 ≤100；归一化后 ≤2 字不连边；`a<b` 去重 |

## 4. 关键算法

### 4.1 身份补全 `ensure_identity_loaded`

1. 读入 `Loaded{meta, body, style, kind_declared, status_declared}`；
2. 空字段用 `defaults` 填充（id、source、created、updated、hash、task、origin、ttl_days、tags）；
3. `kind`：仅当文件**未声明** `qb_kind` 时用 `guess_kind` 推断（先文件名启发式，再目录：`scripts/` → script，否则扩展名：md/markdown/mdx/txt → doc，其余 → script）；
4. `status`：仅当未声明时用默认（`archive/` 下 → archived，否则 draft）；
5. 有变化才写盘（返回 `changed`）。

文件名启发式（`kind_from_name`）：含 `report/报告/排查/复盘/总结/调研` → report；含 `log/日志/debug/调试/tmp/临时` → log。

### 4.2 同步 `project::sync`

单遍：遍历 `docs/scripts/cards/archive` → 读文件 → 算正文哈希 → `ensure_identity_loaded`（若索引里已有同 `rel_path` 的条目（如身份块被外部覆写丢失），沿用其 id，避免 rel_path 唯一约束冲突） → 哈希不一致则刷新 `hash` 与 `updated`（"正文被外部改过"）→ 计算 `refs`（受管正文 + 根目录 AGENTS.md/README.md 中是否提及该文件的相对路径或文件名）→ `days_left` → 写索引 → 删除磁盘上已不存在的索引条目 → 统计重复哈希分组。

### 4.3 中文全文检索

- 索引侧 `index_tokens(text)`：CJK 连续段输出每个**单字**与相邻**二元组**（空格分隔），非 CJK 走 unicode61 原生分词；写入 FTS5 外部内容表。CJK 段前若紧挨 ASCII 字母/数字（如 `据9存`）会先补一个空格，避免被 unicode61 当成单个 token `9存`。
- **繁简折叠（t2s）**：`index_tokens` 与 `query_terms` 入口都先经 `t2s::fold_t2s` 把繁体单字折成简体（3221 对，生成自 OpenCC `TSCharacters.txt`，Apache-2.0；二分查表，不改长度与位置）——繁体文档用简体查、简体文档用繁体查都能命中；OR 回退的覆盖率检查对候选全文同样先折叠。
- 查询侧 `query_terms(q)`：同样的展开规则，最终 MATCH 为各词 `"term"` 的 **AND**（短语精确）。
- 例：`"缓存雪崩"` → 单字 缓/存/雪/崩 + 二元 缓存/存雪/雪崩 → AND 命中包含该短语的文档。

### 4.4 分块与块级检索（`qb recall`）

- `chunk::split_markdown`：逐行扫描，维护标题栈（层级 ≥ 新标题的出栈），标题路径 `一级 > 二级`；```` ``` ```` / `~~~` 围栏内的 `#` 不当作标题；每个节再按 600 字符（按 char）贪心切块（整行优先，超长单行按字符硬切），记录 `line_start..=line_end`（1-based，含端点，去掉块首尾空行）。
- 非 Markdown（脚本/日志/文本）走 `split_plain`：无标题路径，按行切块。
- 索引：`chunks(file_id, idx, heading_path, line_start, line_end, text)` + `chunks_fts(chunk_id UNINDEXED, file_id UNINDEXED, heading_path, text)`，与 `files_fts` 同样做 CJK 单字+二元组展开；`upsert` 时按文件重建块。
- 查询（v2，借鉴 Marguerite `kb/fusion.rs` RRF k=60、`memory/retrieval.rs` 四因子、`memory/segment.rs` 虚词过滤；agentmemory 旧版移出索引）：`search_chunks(query, limit)` 先对 `query_terms` 过滤中英虚词（全滤空回退原词），AND 查三路——A 正文+标题 BM25(8:1)、B 标题路径优先 BM25(1:0)、C 文件元信息列 `{title task tags summary}`（命中取该文件首块）；多词 AND 零命中时退 OR，且 **OR 候选项需字面命中 ≥ 一半查询词**（覆盖率闸门，防止胡乱查询破坏 absent 语义）。各路取 top 50 用 RRF(k=60) 加权（A 1.0 / B 0.6 / C 0.8）融合，再按 `final = 0.70·norm(RRF) + 0.15·retention + 0.15·norm(importance)` 排序：
  - `retention = exp(-age_days/S)`，`S = 半衰期/ln2`；半衰期 doc/card/script 90 天、report 14 天、log 7 天；
  - `importance = 0.35·ln(1+refs) + 0.15·ln(1+usage_hits) + 类型权重 + 状态加成`（候选集内 min-max 归一，全同分给 0.5）；同分按 `rel_path → 行号 → file_id` 稳定排序。`usage_hits` 来自 `usage(file_id, hits, last_hit_at)`，由每次 `recall`/`context` 记录（`record_recall`）。
  - **联想路（assoc，Hebbian）**：主路（A/B/C）融合后取前 3 个文件的 `file_id` 为种子，经 `synapse_neighbors(seeds, 5)` 取共召回邻居（权重 ≥ 0.05），以每个邻居文件的 `first_chunk_of` 作为 `assoc` 路候选，路权 **0.5** 并入 RRF；`assoc` 路候选**豁免 OR 覆盖率闸门**（邻居本来就与查询无字面重合）。OR 回退闸门对 CJK 长查询使用**强词覆盖率**：有强词（≥2 字符的词/二元组）时要求候选命中至少 `min(半数强词, 3)` 个强词，否则退回总词数 ≥ 半数；闸门后必须至少保留一个「直接命中」候选（assoc/ppr 等豁免候选不能单独伪造召回）。这样「量子纠缠与火箭推进剂回收」类无关长查询保持 absent，而「…商业模式和定价策略是什么」类自然语言问句可命中 ≥3 个强词正常召回。`synapses(a, b, weight, updated_at)`：每次 `record_recall(&ids)` 对同批命中前 5 个文件两两 `+1`（上限 `SYNAPSE_MAX_WEIGHT=8`），6 小时（`SYNAPSE_DECAY_INTERVAL_HOURS`）未重逢按区间 `×0.9` 指数衰减，`< 0.05` 剪枝；`remove()` 时同步清理该文件的 synapses/usage。
  - **扩散路（ppr，PPR 多跳）**：以主路前 5 个命中文件为种子（权重 `1/(60+名次)`，主路空时退回标题/元信息路），在通用边表（mention / supersede / tag / synonym / synapse，见 §4.20）的 `file:` / `tag:` 图上做个性化 PageRank（damping 0.5，tol 1e-9）；取非种子、非 superseded、质量 ≥ 0.01 的前 3 个文件首块作为 `ppr` 路候选，路权 **0.55** 并入 RRF，同样豁免覆盖率闸门。
  - **置信度（Hopfield softmax）**：对全部候选的**相对 RRF**（`rrf / max_rrf`）降序取前 8 个做 `softmax(β=6)`，`confidence = 1 - H_norm`；`low = confidence < 0.35`。`search_chunks_assessed` 返回 `(hits, Confidence)`，`Explain.confidence/low_confidence` 同步写入；低置信度不改召回集合，只在 CLI 打印警告 / MCP `note` 提示人工复核（见 §4.21）。
  - 默认排除 `status = superseded`（旧结论不参与召回）；`search_chunks_including(q, limit, true)` 才可见被替代的旧卡。
  - **双时态近似** `search_chunks_as_of(q, limit, as_of)`（CLI `qb recall --as-of <YYYY-MM-DD|RFC3339>` / MCP `as_of`）：只返回 `created <= as_of` 的块；`status = superseded` 的文件仅在其被替代时间（旧卡 `updated`）晚于 `as_of` 时可见（近似口径：只用 created/updated，不回溯 stale/archived 历史状态）。返回 `ChunkHit{file_id, rel_path, title, kind, status, heading_path, line_start, line_end, snippet, score}`；`snippet` 围绕首次命中位置取窗口（±70 字符，压平换行）。
- `qb recall "<query>" [--limit N] [--kind K] [--as-of 日期] [--explain] [--json]`：人读输出 `路径 › 标题路径 (Lx-Ly)` + 片段（`--explain` 追加 `[explain]` 行）；JSON 输出 `{query, found, note, hits}`，**查不到时 `found=false`、`hits=[]`、`note` 明确说明没有**（absent 态而非空数组糊弄）。检索后把命中 `file_id` 交给 `record_recall`（usage + Hebbian 突触）。
- 现状局限：v0.2 仅词法命中（无向量召回/融合排序）；`--kind` 为后置过滤（先多取再截断）。

### 4.5 过期与清理

- `tick`：`days_left < 0` 且状态 ∈ {draft, active} → 置 `stale`，写文件 + 更新索引 + 记事件。
- `gc(dry_run)`：候选 = `stale` 且 `stale_since ≥ stale_gc_days`（按 `updated` 计）且 (`refs == 0` 或 `force`)；`dry_run` 只返回清单；否则逐个 `move_to_trash`。
- `trash::purge(older_than_days=0, dry_run)`：`dry_run` 返回 `(路径, 字节)` 清单与 `freed`；执行时删除条目目录。

### 4.6 收编 `adopt`

```
for rel in rels:
  src = root/rel
  若存在 && 不在 .quillbox 内:
    loaded = load(src)                      # 保留已声明的 kind/status
    kind = declared ? loaded.meta.kind : (kind_from_name(src) ?? kind_from_ext(src))
    target = .quillbox/<kind.dir()>/<stem>.<ext>（重名加 -2/-3）
    meta = 保留 loaded.meta，仅补空：id/source=adopted/created/updated/ttl/hash/origin=rel
    dry_run ? 记入报告 : (transplant(src→target) → 删除 src)
收尾: sync() + 为每个 item 写 adopted 事件
```

### 4.7 引用图谱与总览

- 边：`sync` 末尾对受管文档两两检查——若 A 的正文包含 B 的相对路径或文件名（`file_name(rel)`），记一条有向边 `A → B`；不含自环。`links(src_id, dst_id)` 每次同步整表替换；`remove` 时清理相关边。AGENTS.md / README.md 的提及只计入 `refs`，不作为节点。
- 复杂度：O(n²·len) 的 `contains` 扫描（n 为受管文档数）；千篇量级可接受，更大规模应改为「文件名倒排表 + 一次扫描」。
- 总览（桌面端 `Overview` 组件）：一次拉取 `files + links + strays + trashList`，前端聚合 KPI（总数、生效、超期/过期、游离、回收站、占用）、状态堆积条、类型条形图、到期时间线（`days_left ≤ 14`）、**canvas 力导向图**（斥力 2400/d²、弹簧边长 120、中心引力，alpha 冷却；最多 48 个节点；悬停高亮、拖拽调整、点击节点打开文档）。

### 4.8 体检 `qb lint`

| 规则 | 严重度 | 判定 | 建议 |
| --- | --- | --- | --- |
| `broken-link` | warn | 正文出现 `*.md/.markdown/.mdx` 形式的 token，既不是受管文件名也不存在于 项目根 / docs / scripts / 源文档同目录（跳过围栏代码块、行内代码、含 `://` 的 URL；`label:foo.md` 取冒号后） | 改成实际存在的文件名或删掉引用 |
| `duplicate` | warn | 索引里正文哈希完全相同的分组（≥2 个） | 保留一份，其余归档/回收站 |
| `expired` | warn / info | 超期且仍是 draft/active → warn；已是 stale 且满 `stale_gc_days` → info | `qb tick` 或 `qb gc` 预演确认 |
| `orphan` | info | 非 archived/stale 的文档 `refs == 0` 且没有任何引用边 | 在相关文档里链接它，或归档 |
| `missing-ttl` | warn | report/log 的 `ttl_days` 为空（正常会被 sync 补齐，防手工改坏） | 补 `qb_ttl_days` |
| `stale-draft` | info | 长期资产（无 TTL）的草稿 ≥30 天没更新 | 生效 / 归档 / 回收站 |
| `broken-supersede` | warn | 知识卡 `qb_supersedes` 指向不存在或不是知识卡的条目 | 改成旧卡的 id / 相对路径 / 文件名 |
| `claim-without-evidence` | warn | 知识卡「## 结论」下的列表项没有引用任何存在的证据文件名 | 在结论里写出证据文件名并在「## 证据」汇总 |
| `duplicate-topic` | warn | 同一主题（`task` 相同，或首个 `tag` 相同）下有多张 `active` 知识卡 | 合并成一张，或用 `qb_supersedes` 显式替代旧卡 |
| `secret-leak` | warn | 正文疑似凭据：PEM 私钥头、`sk-`/`sk-ant-`/`ghp_`/`github_pat_`/`xoxb-`/`glpat-`/`npm_`/`dop_v1_`/`AIza`/`AKIA` 前缀、`Bearer <长 token>`、`api_key/password/secret/token…=值(≥8)`（占位符如 `<…>`/`your_`/`****` 不报）、URL 内 `user:pass@`（`privacy::scan_secrets`，只告警不改写） | 删除或替换为占位符；已提交则轮换凭据并检查全局库与知识包 |
| `near-duplicate` | warn | 哈希不同但正文 token 集合 Jaccard ≥ 0.65（token 集 ≥ 12；token 用 `index_tokens`，CJK 单字+二元组） | 保留一份；新旧两版用知识卡 supersede 或归档 |
| `pii-leak` | warn | 正文含邮箱 / IPv4 / 中国大陆手机号（`privacy::scan_pii`，按行报 email→ip→phone） | 确认必要性；共享前 `qb promote --redact` 或手工替换占位符 |
| `low-information` | info | 去噪（借 Marguerite `kb/denoiser.rs`）：trim 后 < 20 字符（过短）；非空字符中非字母数字标点 > 50%（标点噪声）；英文词 ≥ 20 且停用词占比 > 85%（信息量低） | 补内容或归档 / 回收站 |
| `polarity-conflict` | warn | 两文档（非归档、token 集 ≥ 12、哈希不同）一方含否定标记（不要/不能/禁止/避免/never/do not/avoid…）另一方没有，且剔除极性词后的 topic 重叠 ≥ 0.6（借 Marguerite `memory/polarity.rs`）；命中后不再重复报 near-duplicate | 确认新旧决策；用 supersede 或更新旧文档 |
| `stale-index` | warn | 索引记录的 `size` 与磁盘不一致，或索引有条目但磁盘文件已消失（借 Marguerite `kb/integrity.rs` audit_sources；修复：sync 在身份写入后重新 stat） | 运行 `qb reindex` |

输出按 severity 排序（error > warn > info），再按路径与行号。`--json` 输出 `{checked, issues[]}`。

策略扩展（`config.toml` 的 `[lint]`，详见 docs/PLUGINS.md）：`disabled = ["orphan", …]` 关闭规则；`[lint.severity]` 把某条规则覆盖为 `error | warn | info`（覆盖发生在排序之前，`error` 自然排最前）。

### 4.9 磁盘守卫 `guard::report`

`fs2::total_space/free_space`（项目所在卷）→ `free_pct`；阈值 `warn_free_pct=15`、`critical_free_pct=10` 决定 `level`（ok/warn/critical）；统计受管各目录字节数与文件数、`reclaimable`（trash 可清 + cache 可清）、重复哈希组的浪费字节；生成 `advice` 文案。

### 4.10 知识卡（L1 编译页）与显式 supersede

知识卡把多篇证据文档的结论综合成一页，放在 `.quillbox/cards/`，`kind: card`，无 TTL（长期资产）。

**约定格式**：

```markdown
---
qb_kind: card
qb_status: active
qb_supersedes: qb-旧卡id       # 可选：被本卡替代的旧卡
---

# 主题结论

## 结论

- 每条结论都要写出证据文件名（证据：缓存命中率排查报告.md）

## 证据

- 缓存命中率排查报告.md
- 性能压测报告.md
```

**显式 supersede（不覆盖）**：`sync` 末尾 `apply_supersedes`——对每张 `kind: card` 且 `supersedes` 非空的卡，在索引里按 id / 相对路径 / 文件名 / 标题解析目标；命中且状态不是 `superseded` 时，把**旧卡状态置为 `superseded`**（写回它的 frontmatter、更新索引、记 `superseded` 事件）。旧卡正文一个字不改，决策史保留；链式替代（A←B←C）自然成立。

**写入口**：CLI `qb card "<标题>" --body/--file [--name] [--supersedes] [--tags] [--task] [--status] [--json]`（正文没有一级标题时自动补 `# 标题`）；MCP `quillbox_write_doc {kind:"card", supersedes:"..."}`。

**体检**：`broken-supersede`（supersedes 指向不存在或非卡，warn）；`claim-without-evidence`（「## 结论」小节里的每个列表项都必须引用存在的证据文件名，warn，行号为正文相对行号——与 `recall`/`read` 口径一致）；被替代的卡不再做 claim 检查。

### 4.11 知识包导出（`qb export` → `.qbpkg`）

- 容器：**标准 ZIP（store，不压缩）**，零外部依赖手写写入器（local header + central directory + EOCD，UTF-8 文件名标志 `0x0800`，含 CRC32）；任何解压工具可打开，Python `zipfile.testzip()` 校验通过。
- 内容：`README.md`（人读索引：来源、时间、文件表）、`quillbox-bundle.json`（机器清单）、`files/<rel_path>`（原件字节级保留：编码、换行、身份块）。
- 默认筛选：排除 `archived / superseded / stale / trashed`；`--kind <k>`、`--tag <t>` 进一步过滤；`--all` 全量。
- `quillbox-bundle.json` 结构：`{format:"quillbox-bundle", version:1, created_at, source_project, counts:{files,cards,links}, files:[{id, rel_path, bundle_path, kind, status, title, task, tags, supersedes, sha256, size, updated}], links:[{src,dst}]}`；`links` 只保留两个端点都在包内的边。
- 返回 `BundleReport{out, files, cards, links, bytes}`；`--json` 可用。

**导入（`qb import <file.qbpkg> [--overwrite] [--dry-run]`）**：顺序解析 store-only ZIP 的 local file header；校验 manifest（`format == quillbox-bundle`、`1 <= version <= 1`）；只接受 `files/.quillbox/{docs,scripts,cards,archive}/...`（拒绝 `..`、`\`、`:` 与其它位置）；同名同内容跳过，同名不同内容默认跳过，`--overwrite` 才覆盖并**保留目标侧原 id**；导入文件的 id 若已被本项目其它文件占用 → 换发新 id；写入后执行 `sync`，索引/分块/引用边/supersede 全部重建；`--dry-run` 只预演。返回 `ImportReport{from, imported[], overwritten[], skipped[(rel, 原因)], dry_run}`。MCP 对应 `quillbox_import {bundle, overwrite?, dry_run?}`。

### 4.12 跨项目全局库（`~/.quillbox/global`）

- 位置：环境变量 `QB_GLOBAL_HOME`，否则 `~/.quillbox/global`。它**本身就是标准 Quillbox 项目**（同样的 `.quillbox/` 布局与索引），因此全局标志 `--global`（对所有子命令生效）只是把项目根换成全局库；首次使用自动 `init + sync`。
- `qb promote <id|路径|文件名|标题>`：把当前项目的受管文件复制到全局库——
  - 新副本**分配新 id**（避免两个项目同 id 冲突），保留 kind / status / task / tags / 正文与编码（经 `transplant`，保留非 `qb_*` frontmatter 键）；
  - `supersedes` 若指向源项目里的某文件，**改写为该文件名**（跨项目可解析）；`origin` 清空；
  - 目标已有同内容（hash 相同）→ 幂等 `created=false`，沿用全局 id；已有不同内容 → 覆盖正文与身份、**保留全局 id**；
  - `--global` 下禁止 `promote`（需在具体项目里执行）。
- 只读查询（reuse / MCP）用 `open_if_exists()`，不会因为一次查询就在用户目录里创建全局库。
- 语义诚实：只共享了卡片而没共享证据文档时，`qb lint --global` 会如实报 `broken-link`

### 4.13 脚本复用 `qb reuse "<关键词>"`

1. 块级全文检索 `search_chunks`，只保留 `kind == script` 的命中（脚本注释说明进入索引）；
2. 兜底：扫描所有脚本，按 `rel_path / title / task / tags` 包含匹配（脚本文件名不进全文索引）；
3. 传入全局库时合并结果，候选带 `scope: project | global`；去重后截断；
4. 查不到返回 `found=false` 并提示「新建时写到 `.quillbox/scripts/` 并补 qb_task / qb_tags」。

MCP 对应工具 `quillbox_reuse {query, limit?}`（只读，全局库存在时自动并入）。

### 4.14 审计 / 交接报告（`qb audit`）

- 输入：`events` 表（adopted / status / stale / archived / superseded / trashed）、当前受管文件（`idx.all()`）、体检提示（`lint::lint`）；`--days N` 过滤事件（0 = 全部），按时间倒序。
- `AuditReport{generated_at, project, days, totals{events,files,issues}, by_action[], events[], files[{id, rel_path, kind, status, title, task, days_left, updated}], issues[]}`。
- Markdown 渲染：`# Quillbox 审计报告 · <项目>` → 事件统计表（动作中文名 + 原始 action + 次数）→ 时间线（时间 / 动作 / 文件（id→rel_path，已删除的回退 id）/ 说明，最多 200 行）→ 文件现状表（状态 / 类型 / 路径 / 标题 / 剩余 / 任务）→ 体检提示列表。
- 输出：默认打印 Markdown；`--out <file>` 写文件；`--json` 输出/写入 JSON。MCP 对应 `quillbox_audit {days?}`。

### 4.15 上下文包（`qb context` / MCP `quillbox_context`）

在 token 预算内为智能体组装可引用的知识片段（借鉴 Marguerite `context/budget.rs`、`context/handoff.rs` 的预算硬约束与逐条装入，xerj `token_budget.rs` 的「超预算降级为 locator」）：

- **token 估算**：`estimate_tokens` = 非 ASCII 每字符 1 token + ASCII 每 4 字符 1 token（向上取整）。
- **组装**（`context::build(p, idx, query, budget, limit)`）：头部（项目 / 查询 / 预算）→ `search_chunks(query, limit)` 命中逐条尝试：
  1. 完整块（`full`）：`### 标题 · \`rel#L{start}-L{end}\` · 标题路径` + 块正文；
  2. 放不下且剩余 ≥ `MIN_PASSAGE_TOKENS(80)` + 头行 → 头截断正文（`excerpt`，以 `…` 结尾）；
  3. 再放不下 → 降级为只给出处（`locator`：`- \`cite\` · 标题 · 标题路径`）；
  4. locator 都放不下 → `excluded += 1` 并继续。
- **不变量**：`tokens_used <= budget`（`MIN_BUDGET=160`，默认 `1200`）；`truncated` 如实反映是否发生降级/截断；查不到时正文明确写「没有与查询相关的内容（found=false）…不要编造」。
- 返回 `ContextPack{query, budget, tokens_used, truncated, items[{rel_path,title,heading_path,line_start,line_end,level,tokens}], excluded, text}`；CLI `qb context "<query>" [--budget N] [--limit K] [--out 文件] [--json]`；MCP `quillbox_context {query, budget?, limit?}`。

### 4.16 解释性召回（`--explain` / MCP `explain:true`）

- 入口 `search_chunks_explained(query, limit)` → 与 `search_chunks` 同一管线，额外为每个 `ChunkHit` 填充 `explain: Option<Explain>`（默认检索为 `None`，不增加序列化体积）。
- `Explain{routes: Vec<RouteContrib>, rrf, rrf_norm, retention, importance_raw, importance_norm, score, relaxed, as_of}`；`RouteContrib{route, rank, weight, contrib}`，`route ∈ bm25|heading|meta|assoc`，`contrib = weight / (RRF_K + rank)`。
- 恒等式（测试断言）：`score = 0.70·rrf_norm + 0.15·retention + 0.15·importance_norm`。
- 约束：`--explain` 与 `--as-of` 暂不同用（CLI 返回 `Invalid`）。

### 4.17 完成前自检门禁（`qb preflight` / MCP `quillbox_preflight`）

- `preflight::run(p, idx, strict, plugins)`：`lint::lint`（全部规则，`plugins=true` 时追加 `run_external_plugins` 并排序）+ `scan_strays` 计数 + `count_pending_proposals`。
- `PreflightReport{ok, strict, errors, warns, infos, strays, pending_proposals, issues, notes}`；`ok = errors==0 && warns==0 && strays==0 && (!strict || infos==0)`。
- CLI：`ok=false` 时返回 `Error::Gate`，`main` 映射为**退出码 1**（stdout 仍输出完整报告，便于 agent 解析）；`--json` 输出报告对象。MCP 工具始终返回报告（`isError` 仅用于参数/IO 错误），agent 以 `ok` 字段判断。

### 4.18 提案-批准台账（`qb propose / approvals / approve / reject`）

- `proposals` 表：`Proposal{id("pr-<8hex>"), kind, args(JSON 字符串), reason, status(pending|approved|rejected), created_at, decided_at, decided_by, result}`。
- 受支持 `kind`：`gc`（args `{force?}`）、`trash_purge`（`{days?}`）、`adopt_all`、`cache_clean`；未知 kind 一律 `Invalid`。
- `proposals::create`：仅校验 kind + 跑一次只读 `preview`（dry-run 摘要）+ 落库 + 审计事件 `proposed`，**不产生任何文件副作用**；返回 `(Proposal, 预览摘要)`。
- `proposals::approve(id, by)`：仅 `pending` 可裁决 → 执行 → 状态 `approved` 记 `result` 与审计 `approved`；`reject(id, by, reason)` → `rejected` 记理由与审计 `rejected`。重复裁决返回 `Invalid`。
- **不对称权限**：MCP 提供 `quillbox_propose`（只写）与 `quillbox_proposals`（只读），**不提供 approve/reject**；批准只能由人执行 `qb approve <id>`（桌面端面板为后续项）。

### 4.19 交接包（`qb handoff` / MCP `quillbox_handoff`）

- `handoff::build(p, idx, days)` 复用 `preflight::run(false,false)` + `idx.events(None,200)`（按 `age_days <= days` 过滤，0 = 全部）+ `idx.all()` + `count_by_status` + `trash::list`；`HandoffPack{generated_at, project, days, ok, open_risks, pending_proposals, text}`。
- `text` 五段 Markdown：现状（状态计数、游离产物、待批准提案、回收站）→ 未决风险（preflight 问题前 10 条 + 总数提示）→ 最近变更（事件前 8 条，file_id 回映射 rel_path）→ 关键知识（生效知识卡 ≤5 + 被引用最多文档 ≤5）→ 下一步建议（待批准提案 / 游离产物 / 过期项 / 收尾跑 preflight）。
- CLI `qb handoff [--days 7] [--out 文件] [--json]`；MCP `quillbox_handoff {days?}`。

### 4.20 通用边表与 PPR 多跳扩散（G2/G3）

- 表 `edges(src, dst, kind, weight, source_counts)`，节点前缀 `file:` / `tag:`；`kind ∈ mention | supersede | tag | synonym | synapse`。`Project::sync` 末尾（`replace_links` + `apply_supersedes` 之后）调用 `idx.rebuild_edges()`；检索前 `ensure_edges()` 在边表为空且有文件时惰性重建；`remove()` 删除该文件的边；`reinforce_synapse` 增量更新 `synapse` 边（权重归一到 0..1，`source_counts={"co_recall": w}`）。
- 来源计数：mention / tag / supersede 记 `{"file:<contributor>": 1}`，synonym 记 `{"synonym": 1}`，synapse 记 `{"co_recall": w}`——边由来源派生、可回查，符合「索引可重建」原则。
- 同义边（`synonym.rs`）：对全部标签做归一化（小写、只留字母数字汉字），过滤归一化后 ≤ 2 字的短实体；相似度 = `max(char-3gram Jaccard, 1 - levenshtein/max_len)`，≥ 0.6 连边；每实体至多 100 条（按相似度降序、平局按字典序）；输出 `a < b` 去重。
- PPR（`ppr.rs`）：无向带权幂迭代 `r = (1-d)·reset + d·Σ r_u·w_uv/deg_w(u)`，damping 0.5，max 50 iters，L1 收敛阈值 1e-9；悬空节点质量回退 reset 保持总量守恒。检索 `ppr` 路：种子 = 主路（或标题/元信息路）前 5 个命中文件，权重 `1/(60+名次)` 归一化；取非种子、非 superseded、质量 ≥ `PPR_MIN_MASS=0.01` 的前 `PPR_TOP_K=3` 个文件首块；路权 `PPR_ROUTE_WEIGHT=0.55` 并入 RRF；豁免 OR 覆盖率闸门。

### 4.21 检索置信度（G1 → 尺度鲁棒校准版）

- **教训（实测场景 2）**：旧公式 `p = softmax(6·(rrf/max_rrf)); confidence = 1 - H(p)/ln(n)` 对 RRF 值域尺度敏感——RRF = `1/(60+r)`，第 1 名到第 8 名的比值被压缩在 `[0.88, 1.0]`，乘 β=6 后分布近乎均匀；且归一化熵会随候选数量增长偏高，导致大语料里 7/8 题被误判 `low`。
- **新公式（尺度鲁棒）**：`hopfield::assess(sorted_scores)` 取前 `CONFIDENCE_TOP_K=8` 个候选分数（传入原始 RRF，降序）：
  - **优势间隔** `margin = clamp((s1 − s2) / s1, 0, 1)`（对任意正比例缩放不变，适用于 RRF/BM25/余弦）；
  - **质量集中度** `concentration = clamp((HHI − 1/n) / (1 − 1/n), 0, 1)`，`HHI = Σ (s_i / Σs)^2`（均匀分布 → 0，全集中在第 1 名 → 1，长尾候选数量不再惩罚）；
  - `confidence = 0.7·margin + 0.3·concentration`；`low = confidence < CONFIDENCE_LOW=0.12`；单候选 confidence=1.0；空输入/非正分数 `low=true`。
  - 阈值 0.12 校准：真实并列/相邻名次（RRF 相对差 1–2%）→ 0.01–0.03；宽泛但头名略占优（~14%）→ ~0.10–0.11 仍判 low；明确领先（≥20%，多路命中/间隔明显）→ ≥0.14 判非 low。
- `Explain` 同步输出 `confidence_margin` / `confidence_concentration`；`Confidence{confidence, margin, concentration, low, candidates, top_attractor}` 不再含 `beta/entropy_norm`。
- `softmax` / `entropy_norm` / `refine_weights(β=6, max_steps=8, eps=1e-4)` 保留为 Modern Hopfield 分布原语与演示（默认检索排序/置信度不依赖它们）。
- 校准测试：`hopfield::tests::{clear_winner_is_high_confidence_and_dispersed_hits_are_low, confidence_is_scale_invariant_and_does_not_penalize_long_tail}`、`index::tests::{confidence_is_low_for_dispersed_hits_and_high_for_clear_winner, confidence_large_corpus_clear_leader_and_tie_plateau}`（小语料：单候选/并列；大语料：40 篇噪音 + 1 篇多路赢家 vs 5 篇同分并列）。

### 4.22 `[lint.on_fail]` 与统一 `ValidationOutcome`（G4）

- 配置：`[lint.on_fail]` 规则名 → 动作（大小写不敏感，优先级高于 `[lint.severity]`）：
  - `off` / `filter`：丢弃该规则的问题；
  - `error` / `exception`：严重度升为 error；`warn` / `reask`：warn；`info` / `noop`：info；
  - `fix` / `fix_reask`：保留原严重度，并写入 `LintIssue.fix = rule_fix(rule)`（每条规则有默认修复建议，如 `broken-link` → 修正链接、`stale-index` → `qb reindex`）。
- `lint::ValidationOutcome{passed, errors, warnings, infos, messages[], fixes[]}`：`outcome(&issues)` 由 `LintIssue` 列表生成；`passed = errors==0 && warnings==0`；`messages` 前 20 条 `[severity] rule loc — message`（可回喂给 agent 修正）；`fixes` 为带 fix 的条目。
- 接入点：`PreflightReport.outcome`（`passed` 与 `ok` 对齐，把游离产物也算入）；MCP `quillbox_write_doc` 写后对该文件跑 lint 返回 `validation`。

### 4.24 内容寻址块 ID 与索引清单（可复现性）

- `content_id(prefix, text)`：sha256(规范化换行后的文本) 前 8 字节 → `<prefix>-<16hex>`；`chunk_content_id(heading_path, text) = content_id("chk", "{heading_path}\n{text}")`。
- `chunks.content_hash` 存块 ID（旧库 `ALTER TABLE` 迁移）；`ChunkHit.chunk_hash` 随 recall（CLI/MCP JSON）返回。同一内容在不同重建/不同项目里得到同一 ID，改一字即变——便于跨会话引用块、去重与审计。
- `manifest(key, value)` 表：`schema`、`chunker`、`tokenizer`（含 `t2s:3221`）、`scoring`（RRF 路权 / 终分权重 / Hopfield β / synonym 阈值 / PPR damping）、`app_version`、`built_at`。
- `Index::manifest_status()`：缺失或不一致时 `ok=false` 并给出 `mismatches`；`Index::stamp_manifest()` 在 `sync_with` 末尾写入。
- **fail-closed 自愈**：`Project::index()` 打开索引后校验清单，不通过则调用 `sync_with(&idx)` 从磁盘全量重建一次（不再复用旧缓存）；`sync()` 内部用 `open_index()` 避免递归。`qb status`（JSON `manifest`）与 MCP `quillbox_status`（`manifest{ok,built_at}`）可观察当前清单状态。

### 4.23 写时演化建议（G6）

- `similar::evolution_hints(similar: &[(rel_path, jaccard)]) -> Vec<EvolutionHint{action, rel_path, jaccard, suggestion}>`：`jaccard ≥ EVOLVE_MERGE_JACCARD(0.65)` → `merge_or_supersede`（建议合并或用 `qb_supersedes` 替代）；`≥ ADVISORY_JACCARD(0.45)` → `strengthen_link`（建议正文互链或互相加 tags 形成引用边）。只建议，不自动修改任何文件（A-mem `strengthen` 的去 LLM 化；冲突变更一律走 supersede / 提案）。
- MCP `quillbox_write_doc` 在 `similar[]` 之外返回 `evolution[]`。

### 4.25 存储与检索引擎（Tantivy 单引擎，已脱离 SQLite）

- 索引从 `.quillbox/quillbox.db`（SQLite+FTS5）迁为目录型 `.quillbox/index/`（Tantivy 0.22）：全部实体以 `doc_type` 文档存于同一索引（file/chunk/usage/syn/proposal/event/meta），倒排字段做 BM25 多路检索，stored fields 保存 `Entry/Chunk` 数据；详见 [STORAGE_ENGINE.md](STORAGE_ENGINE.md)。
- 进程级 `Engine` 共享（弱引用注册表）；写操作延迟提交（批量 upsert 一次 commit）；`sync` 末尾 `idx.flush()` 提交并释放写锁；读入口 `sync_view()` 先提交本进程 dirty、再按 `.qb-engine-commit` 令牌检测其它进程提交并 reload reader + 重建内存镜像（MCP 与 CLI 多进程一致）；`record_recall` 的 usage/synapse 为软写入（内存立即生效、随 flush/Drop 提交）。
- `expected_manifest()` 新增 `engine: tantivy-<ver>`；旧索引/损坏/缺失时 `Project::index()` 自动重建。
- 测试：`crates/quillbox-core/tests/long_horizon.rs`（T1 多年生命周期/双时态/回收站恢复、T2 多项目 promote+知识包、T3 多会话交接/提案批准/审计、T4 脱敏共享/索引自愈、T7 并发读/持久化）。

## 5. CLI 命令表（`qb`）

| 命令 | 说明 |
| --- | --- |
| `init` | 建目录 + 写 AGENTS.md 约定块 |
| `status` | 概览：状态分布、游离产物、水位 |
| `scan` / `adopt [--all] [--dry-run]` | 发现 / 收编游离产物 |
| `ls [--status --kind --query --expired]`、`show <id\|路径>` | 列表 / 查看 |
| `recall <query> [--limit N] [--kind K] [--as-of 日期] [--explain]` | 块级知识检索（标题路径 + 行号出处；查不到 `found=false`；`--as-of` 双时态可见性；`--explain` 分数分解；JSON 带 `confidence`（Hopfield 熵置信度），低置信度打印警告；命中计入 usage/突触） |
| `preflight [--strict] [--plugins]` | 完成前自检门禁：lint + 游离产物 + 待批准提案；未通过退出码 1 |
| `propose <kind> --reason <理由> [--args JSON]` | 登记清理/收编提案（gc / trash_purge / adopt_all / cache_clean）+ 预演摘要；不执行 |
| `approvals [--all]` / `approve <id> [--by]` / `reject <id> [--reason] [--by]` | 查看 / 批准（执行并审计）/ 拒绝提案（人执行） |
| `handoff [--days N] [--out 文件]` | 结构化交接包（现状 / 未决风险 / 最近变更 / 关键知识 / 下一步） |
| `lint [--plugins]` | 体检（只读，`--json` 可用）；`--plugins` 显式运行 `[[lint.plugins]]` 外部规则 |
| `audit [--days N] [--out 文件]` | 审计 / 交接报告（Markdown；`--json` 为 JSON） |
| `context <query> [--budget N] [--limit K] [--out 文件]` | token 预算内组装上下文包（full / excerpt / locator 三级降级） |
| `card <标题> [--body\|--file] [--name] [--supersedes] [--tags] [--task] [--status]` | 新建/更新知识卡；声明替代旧卡 |
| `export <out.qbpkg> [--kind K] [--tag T] [--all] [--exporter 名]` | 导出知识包（标准 ZIP：README + manifest + 文件原件）；`--exporter` 显式运行 `[[exporters]]` 外部导出器（argv 不经 shell） |
| `import <file.qbpkg> [--overwrite] [--dry-run]` | 导入知识包（路径白名单、同名跳过、id 归一） |
| `promote <ref> [--redact]` | 把受管文件共享到跨项目全局库（新 id、幂等、supersedes 改写）；`--redact` 共享前脱敏（凭据/[REDACTED]、邮箱/IP/手机占位符，多趟不动点 fail-closed） |
| `reuse <query> [--limit N] [--no-global]` | 找可复用的脚本（项目内 + 全局库） |
| 全局标志 `--global` | 对全局库执行任意子命令（`ls --global` / `recall --global` / `lint --global` / `export --global` …） |
| `search <query>` | 中文全文检索 |
| `set-status <id> <draft\|active\|stale\|archived>` | 改状态 |
| `tick` / `gc [--yes] [--force]` / `archive <id>` | 生命周期 |
| `trash-list` / `trash-restore <id> [--to-origin]` / `trash-purge [--days N --yes]` | 回收站 |
| `reindex` / `guard` / `cache-clean [--yes]` / `events` | 索引、守卫、缓存、审计 |

全局：`--json`（机器可读输出，供 Agent 消费）、`--path <项目>`。

## 6. 桌面端命令表（Tauri IPC）

`hotkey`、`take_initial_file`、`project_state`、`open_project`、`init_project`、`pick_folder`、`sync`、`files`、`read_file`、`write_file`、`set_status`、`events`、`links`、`proposals`、`proposal_decide`、`strays`、`adopt_strays`、`tick`、`gc_run`、`archive_file`、`trash_list`、`trash_file`、`trash_restore`、`trash_purge`、`guard_report`、`cache_clean`。

- 全部走 `quillbox-core`，因此 CLI 与 GUI 的约束完全一致。
- 全局快捷键按候选列表注册：`Ctrl+Shift+Space` → `Ctrl+Alt+Q` → `Alt+Shift+Q`；全部被占用也不阻断启动，实际生效的键通过 `hotkey` 命令显示在界面上。
- 前端渲染：`markdown-it`（`html:false` 转义内嵌 HTML）+ `highlight.js/lib/common`；外部链接 `target=_blank` 交给系统浏览器，相对链接在应用内解析并打开目标文档。

**系统托盘与常驻行为（`src-tauri/src/tray.rs`）**

- 托盘图标（Tauri `tray-icon` 特性）：左键单击或菜单「显示 Quillbox」→ `show / unminimize / set_focus`；
- 菜单：显示 Quillbox · 守卫摘要（禁用态文本，后台线程每 60s 刷新）· 刷新守卫 · 退出；
- 摘要 `磁盘剩余 X% · 可用 Y · 可回收 Z`：优先当前打开的项目，其次全局库（`open_if_exists`，不创建）；都没有时显示「未打开项目」；tooltip 同步；
- 关闭主窗口 → `WindowEvent::CloseRequested` 拦截并 `hide()` 收起到托盘（进程常驻）；只有托盘菜单「退出」才 `app.exit(0)`；全局快捷键（`Ctrl+Shift+Space` → `Ctrl+Alt+Q` → `Alt+Shift+Q`）随时唤回。

**单实例与路径参数打开（`tauri-plugin-single-instance`）**

- 启动参数：`quillbox.exe <目录>` → 打开该目录所在的项目；`quillbox.exe <文件>` → 打开文件所属项目并用 `take_initial_file` 把相对路径交给前端，就绪后直接进入查看器；`quillbox.exe <.qbpkg>` → `bundle::import` 导入跨项目全局库（`open_or_init`，同名跳过）并打开全局库（`.qbpkg` 文件关联即走这条路径，`src-tauri/tauri.conf.json` 的 `bundle.fileAssociations`）。
- 第二个实例启动：单实例插件把 `argv` 交给已有实例的 `on_second_instance`——唤起主窗口；解析参数路径：若指向另一个项目则切换 `AppState` 里的项目，并 `emit("open-ref", {rel, switched})`；前端监听后切换项目/调用 `openByPath(rel)` 打开目标文档。重复启动只保留一个进程。

## 7. 安全边界

| 面 | 处理 |
| --- | --- |
| 不可信 md 内容 | `html:false`、`linkify` 只认安全 scheme；不在 WebView 执行任何文档内脚本 |
| 路径 | 所有写/删路径都经 `layout.is_inside()` 校验；收编只接受项目根下的相对路径 |
| 破坏性操作 | 默认 dry-run；GUI 二次确认；回收站兜底；agent 只能登记提案（`quillbox_propose`），批准/拒绝由人执行 |
| 二进制 / 未知编码 | 拒绝含 NUL；GB18030 回退解码；无法解码的文件跳过而不是崩溃 |

## 8. MCP 服务器（`crates/quillbox-mcp`）

- 传输：stdio，一行一条 JSON-RPC 2.0 消息；stdout 只写协议消息，启动日志走 stderr。零异步运行时，手写协议层便于单测。
- 方法：`initialize`（回显 client 的 `protocolVersion`，声明 `capabilities.tools`）、`ping`、`tools/list`、`tools/call`；通知（无 `id`）不回包；未知方法 `-32601`；非法 JSON `-32700`。
- 启动：`quillbox-mcp [--path <项目目录>]`；缺省从当前目录向上发现 `.quillbox`。找不到项目时服务照常启动，每次调用返回 `isError:true` 的友好提示。

| 工具 | 参数 | 返回要点 | 副作用 |
| --- | --- | --- | --- |
| `quillbox_status` | — | `counts / expired / strays / trash / links / project` | 只读 |
| `quillbox_recall` | `query`、`limit?(6)`、`kind?`、`as_of?`、`explain?` | `found`、`note`、`confidence{confidence,entropy_norm,low,beta,candidates,top_attractor}`、`hits[{rel_path,title,kind,status,heading_path,line_start,line_end,snippet}]`（`explain:true` 附带 `explain` 分解）；低置信度时 `note` 提示人工复核；**查不到 `found=false` 并提示不要编造**；命中计入 usage/突触 | 只读 |
| `quillbox_list` | `status?`、`kind?`、`query?`、`expired_only?` | `count`、`files[]`（id、days_left、task、tags、summary…） | 只读 |
| `quillbox_read` | `ref`（id/相对路径/文件名）、`line_start?`、`line_end?` | 正文（去身份块）、`line_count` 与切片行号 | 只读 |
| `quillbox_write_doc` | `title`、`body`、`kind?`（含 `card`）、`status?`、`task?`、`tags?`、`filename?`、`supersedes?`（仅 card） | `id`、`rel_path`、`created`、`similar[{rel_path, jaccard}]`（Jaccard ≥ 0.45）、`evolution[]`（写时演化建议：≥0.65 `merge_or_supersede` / ≥0.45 `strengthen_link`，只建议不自动改）、`validation`（`ValidationOutcome`：该文件写入后的 lint 结果与修复建议）；同名覆盖保留原 id；正文自带的 frontmatter 会被剥离；文件名经净化 | 写 `.quillbox/docs|scripts` + sync |
| `quillbox_strays` | — | `count`、`strays[]` | 只读 |
| `quillbox_adopt` | `paths?`（省略 = 全部游离产物）、`dry_run?` | `AdoptReport` | 移动文件到受管目录 + sync |
| `quillbox_guard` | — | `GuardReport` | 只读 |
| `quillbox_gc_preview` | `force?` | `GcReport{dry_run:true, trashed, skipped, note}` | **只预演，不删除** |
| `quillbox_lint` | `plugins?` | `LintReport{checked, issues[]}`；`plugins:true` 额外运行外部 lint 插件 | 只读 |
| `quillbox_reuse` | `query`、`limit?` | `{found, candidates[{scope, rel_path, title, size, tags, snippet}]}`（全局库存在时并入） | 只读 |
| `quillbox_audit` | `days?` | `AuditReport`（事件统计/时间线/文件现状/体检提示） | 只读 |
| `quillbox_import` | `bundle`、`overwrite?`、`dry_run?` | `ImportReport{imported, overwritten, skipped, dry_run}` | 写受管目录 + sync |
| `quillbox_context` | `query`、`budget?(1200)`、`limit?(8)` | `ContextPack`（带出处；超预算逐级降级）；命中计入 usage/突触 | 只读 |
| `quillbox_preflight` | `strict?`、`plugins?` | `PreflightReport{ok, errors, warns, infos, strays, pending_proposals, issues, notes}`；`ok=false` 时 agent 不得宣布完成 | 只读 |
| `quillbox_propose` | `kind`（gc / trash_purge / adopt_all / cache_clean）、`reason`、`args?` | `{proposal, preview}`：仅登记 + 预演摘要，**不执行** | 写（提案表 + 审计） |
| `quillbox_proposals` | `all?` | `{count, proposals[]}` | 只读 |
| `quillbox_handoff` | `days?(7)` | `HandoffPack{ok, open_risks, pending_proposals, text}` | 只读 |

- 不提供「执行清理」工具：真正删除必须由人操作 `qb gc --yes` 或桌面端确认。
- 不提供 approve/reject 工具：提案只能由人用 `qb approve <id>` / `qb reject <id>` 裁决（测试 `preflight_and_proposal_tools_flow` 断言 `quillbox_approve` 调用返回 isError）。
- 所有工具结果：`{ content: [{type:"text", text: <pretty JSON>}], isError: bool }`；错误以 `isError:true` + 中文原因返回。
