# Quillbox 真实场景验证总评（3 个场景 + 残留建议落地）

> 时间：2026-12-29 · 工程目录：`<local-quillbox>\showcase\`（实际数据落在 `<local-showcase>\`，通过目录联接映射，原因是实测 E 盘小文件 I/O 极慢：0.34 s/文件 vs C 盘 0.005 s/文件）
> 原则声明：`<local-workspace>/Marguerite`、`<local-workspace>/Marguerite_RAG` 全程**只读**；全部人员/成绩/收费数据均为**虚构演示数据**；未提交/推送 git。

## 0. 先做的“之前提过的建议”：内容寻址块 ID + 索引清单（RESEARCH §7.5 最后一项）
- `chunks.content_hash = chk-<sha256 前 16 位>`（标题路径+正文）→ recall 命中返回 `chunk_hash`；同内容跨重建/跨库稳定、改字即变。
- `manifest` 表存 `schema/chunker/tokenizer/scoring/app_version/built_at`；`Project::index()` 清单不符/缺失时 **fail-closed 自动从磁盘全量重建**（`sync_with` 内避免递归），`qb status` / MCP `quillbox_status` 输出 `manifest{ok,built_at}`。
- 测试：`index::tests::content_addressed_chunk_hash_is_stable_across_rebuild_and_manifest_detects_drift`、`project::tests::index_auto_rebuilds_when_manifest_is_missing_or_tampered`（core 单测 86 项全绿）。

---

## 1. 场景 1：Marguerite 长线研发项目管理 → `showcase/01-marguerite-pm/`
**结论：能实打实帮助智能体管理长线项目；在大语料上暴露并修复了 qb 检索与 lint 的真实缺陷。**

| 维度 | 实测结果 | 证据 |
| --- | --- | --- |
| 收容 | 288 篇 Marguerite 文档（只读抽取 6.31MB，未改原仓库）→ 302 受管（含 6 份 PM 文档、7 张知识卡）；C 盘 reindex 21s（debug）；最终 `preflight ok=true` | `01-marguerite-pm/evidence/`、`SCENARIO_REPORT.md` |
| 降本提效 | 8 个 PM 问题：context 4,707 tokens vs 整篇读前 3 来源 223,695 tokens → **节省 97.9%**；单题 ~588 tokens（预算 600） | `evidence/s1_flows.json` |
| 准确度/置信度 | 6/8 top-1 直接切题；2 个偏题均 `confidence.low=true` 诚实标出；`--explain` 给出 routes/confidence 等 11 字段 | 同上 |
| 基础流 | recall/context/card/explain/supersede/audit/handoff/lint 全通；`handoff` 2.5KB、release 17.7ms；`audit` 88KB JSON（events 13） | `evidence/handoff.md` |
| 备用流 | absent `found=false`；vague 低置信度 0.20；游离文件 → preflight 退出码 1 → propose（无副作用）→ human approve → 收编 → preflight 通过；cache_clean 提案闭环；旧卡 supersede 默认不召回 | `evidence/s1_final_preflight.json` |
| 实际用途 | 项目章程、里程碑看板、WBS 迭代计划、风险登记（含实测的 E 盘风险 R-01）、ADR 决策记录、周报、知识卡（决策史保留）、跨会话交接 | `.quillbox/docs/pm/` |

## 2. 场景 2：Marguerite_RAG 商业报告 + 路演 PPT + 降本提效 → `showcase/02-marguerite-rag-biz/`
**结论：qb 能从 1,402 份材料（372MB）里以 ~690 tokens 回答投资级问题，效率相对整篇阅读提升 43.7×；同时暴露大语料下的性能与检索质量改进点。**

| 维度 | 实测结果 | 证据 |
| --- | --- | --- |
| 语料 | 1,402 文件、21.96M 字符、8.90M tokens（原始全文 46.13M tokens）；抽取 8.9s；`reindex` 240s（debug，1403 文件）；DB 272MB | `evidence/corpus-manifest.json`、`SCENARIO_REPORT.md` |
| 降本提效 | 8 个核心问题：平均 **690 tokens/题** vs 基线 30,347 tokens/题 → 平均压缩 **43.7×**、节省 **96.0%**；recall 平均 99ms、context 105ms（debug）；要点核验 3.5–4/4 | `evidence/metrics.json`、`deliverables/降本提效分析.md` |
| 交付物 | `商业报告.md`（12 章+2 附录）+ `商业报告.docx`（132 段/12 表/34 标题）；`路演PPT.pptx` **16 页**（含 speaker notes，94.7KB）；均标注来源路径与假设 | `deliverables/` |
| 备用流 | absent `found=false` 且 context 提示不要编造；vague `low=true`（但 note 未给文字提示）；**preflight/lint 大语料下超时（17+ 分钟 / 60s 超时）**；handoff 190s 失败 → 已作为问题记录 | `SCENARIO_REPORT.md` §4/§6 |
| 发现的问题 | ①长自然语言问句 0 命中；②`confidence.low` 区分度低（8 题 7 low）；③chunk 含 frontmatter/空标题挤占预算；④reindex/preflight 慢；⑤DB 体积大（约语料 8×）；⑥3 个含 `token` 字样的治理文档被敏感名规则误跳；⑦偶发孤立代理字符 | `SCENARIO_REPORT.md` §6 |

## 3. 场景 3：青岚第一中学高中教务系统（真实 MCP + Skill） → `showcase/03-high-school/`
**结论：qb 的 MCP + Skill 闭环在庞大 SDLC 项目中真实可用；本地 SQLite WAL + FTS5 + qb 方案可满足 320 教师 / 80 在线 / 1000+ 并发检索，无需外部数据库与缓存中间件。**

| 维度 | 实测结果 | 证据 |
| --- | --- | --- |
| 数据规模 | 36 班、**1620 学生**、**320 教师**、1440 节周课表（教师冲突 0）、24 考试场次、12776 考场座位、828 监考（回避违规 0）、320 职称评审（符合 48）、团员 551/申请 170、党员 58/发展 54、收费 7020 行（应缴 414.54 万 − 实缴 370.21 万 = 欠费 44.33 万）、书单 23/订单 549、成绩 14373 | `data/`、`evidence/data_checks.json`（**12/12 PASS**） |
| 文档/试卷/调研 | 15 份 SDLC/业务文档（**全部经 MCP `quillbox_write_doc` 写入 active**）；9 科模拟试卷 224 题 + 2 篇写作；调研 24 条可追溯来源 | `docs_src/`、`exams/`、`research/`、`mcp_summary.json` |
| MCP 工具链 | 18 工具（无 `quillbox_approve`）；15 份文档写入返回 `validation`（ValidationOutcome）；8 问 recall/context 全 found（547–600 tokens）；`quillbox_approve` 调用返回 isError；propose→人工 CLI approve→收编→最终 `preflight ok=true`（warns 0/strays 0） | `evidence/mcp_transcript.jsonl`、`mcp_summary.json`、`final_preflight.json` |
| 引擎并发 | 80 线程 1600 检索：**3.82s、419 QPS、0 错误**（P50 107ms / P95 483ms）；200 线程 1000 请求：2.88s、347 QPS、0 错误；混合 800 读 + 200 写：2.15s、读 372 QPS / **写 652 QPS、0 错误**；单线程 P50 2.65ms | `evidence/capacity_bench*.json` |
| HTTP 原型 | 80 在线 keep-alive 用户、1000 请求：**0.836s、1176 QPS、0 错误**（P50 13ms / P95 255ms）；修掉 backlog=5 丢连接与课表映射 404 | `evidence/http_bench.json` |
| 本地化可行性 | **可以脱离外部 DB/缓存**：正常 80 在线只需 8–16 QPS（余量 >25×）；1000+ 请求突发 2–4s 内完成；若要求 1000 连接同一毫秒并发则受单机极限（~350–420 QPS）需预编译语句/连接池/LRU/只读副本；**小参数向量模型非必需**，只作可选 query 改写/重排 sidecar | `docs_src/15_本地化容量与可行性实测报告.md` |
| SDLC 专业流程 | 立项可研→SRS→计划/里程碑/风险→总体架构(ADR)→详细设计→测试计划/用例/报告→部署运维→用户手册→验收报告→数据治理 → 职称评审规则→考务方案→党群表单→收费书单→容量可研（15 份） | `.quillbox/docs/` |

## 4. 三场景基础流 / 备用流覆盖矩阵
| 能力 | 场景1 | 场景2 | 场景3（MCP） |
| --- | --- | --- | --- |
| 收容→索引（incl. manifest 自愈） | ✅ 288 篇 | ✅ 1403 篇 | ✅ 103 篇 |
| recall / context / explain | ✅ | ✅ | ✅ |
| absent（found=false + 不编造提示） | ✅ | ✅ | ✅ |
| 低置信度提示（Hopfield 熵） | ✅（2 偏题均标 low） | ⚠️ 区分度低（7/8 low），note 无提示（待改） | ✅ 3/8 low=false，5/8 low=true |
| 知识卡 + supersede | ✅ v1→v2 | —（未用卡） | ✅ 15 文档（未用卡） |
| lint / preflight 门禁 | ✅ 最终 ok=true | ⚠️ 大语料超时（已优化 O(n²)+exclude_paths，待大规模回归） | ✅ 最终 ok=true |
| 提案-批准台账（MCP 无 approve） | ✅ adopt_all / cache_clean | — | ✅ adopt_all（MCP propose + 拒调用 approve + 人批准） |
| handoff / audit | ✅ | ⚠️ 大语料 handoff 失败（已优化） | ✅ ok=true |
| 并发/容量压测 | 未测（文档规模小） | 未单独测 | ✅ 引擎 + HTTP 双压测 |

## 5. 实测发现的问题与已落地修复（改在本仓库源码）
| # | 问题 | 修复 | 回归测试 |
| --- | --- | --- | --- |
| 1 | 长中文无关查询被单字覆盖率/豁免候选（assoc/ppr）误召回；长自然语言问句 0 命中 | OR 回退改**强词覆盖率**（≥2 字符，至少 `min(半数,3)` 个强词；纯单字才退回总覆盖）；闸门后必须有直接命中候选 | core 单测 + 三场景回归 |
| 2 | 大语料 lint 噪声（polarity 354/56 误报、近重复 O(n²) 超时、导入只读语料污染 preflight） | 极性冲突加对称平衡 0.3；near-duplicate 尺寸剪枝 + topic 预计算 + 单侧计数；`[lint] exclude_paths`（链接合法性仍用全量文件名单） | `lint::tests::*`（13 项）+ 场景1/3 最终 ok=true |
| 3 | 回环/文档 IP（127.0.0.1 等）被 PII 误报 | `privacy::is_benign_ip` 跳过回环/文档地址段 | privacy 测试 + 场景3 PII 归零 |
| 4 | E 盘小文件 I/O 0.34s/个导致 reindex 卡死 | 工程迁移至 C 盘（junctions 保持路径）；风险登记 R-01 | 场景1 耗时对比 |
| 5 | HTTP 原型 80 并发 backlog=5 丢 149/1000 连接；课表键 404 | `request_queue_size=256`；班级名→编号映射；样本用真实学号 | `http_bench.json` 0 错误 |
| 6 | 内容寻址 + manifest 缺失（研究遗留项） | `chk-<16hex>` + `manifest` + 自动重建 | 单测 2 项 |
| 7 | `quillbox_approve` 不存在/批准只能由人 | 实测 isError 正向证据 | `mcp_summary.json` |

## 6. 仍待改进（下一迭代 backlog）
1. **检索质量**：`confidence.low` 在宽泛/大语料下区分度偏低（场景 2 核心 8 题 7 low；场景 1 6 low）；低置信度时 MCP `note` 提示目前只在部分路径触发（场景 2 记录为空，需核对版本）；chunk 含 YAML frontmatter / 纯标题块挤占 context 预算；查询自动去问句词/本地小模型 query 重写。
2. **性能**：80 线程引擎 P95 483ms（目标 200ms）→ 预编译语句复用、FTS 路由裁剪、LRU；大语料 `reindex`/`card`/`preflight` 增量索引与并行；`quillbox.db` 体积（场景1 188MB / 6.3MB 语料；场景2 272MB / 34MB 语料）→ VACUUM/分库/压缩。
3. **体验**：`qb import-corpus` 一键收容只读语料（自动 exclude_paths + 脱敏 + 体积报告）；输出清理孤立代理字符；抽取脚本敏感词规则区分治理文档与凭据。
4. **生产化**：Python 原型仅验证可行性；生产服务建议 Rust（或 Tauri 内嵌）+ 认证/HTTPS/审计 + 只读副本；备份与恢复演练纳入运维。

## 7. 目录导航
```
<local-quillbox>\showcase\            （目录联接 → <local-showcase>\）
├── EVALUATION.md                （本文件）
├── 01-marguerite-pm\           场景1：qb 工程、PM 文档(.quillbox/docs/pm)、cards、evidence、SCENARIO_REPORT.md、scripts
├── 02-marguerite-rag-biz\      场景2：语料(.quillbox/docs/corpus 1402 篇)、deliverables(商业报告 md/docx、路演PPT.pptx、降本提效分析)、evidence、SCENARIO_REPORT.md
└── 03-high-school\             场景3：data(20 个 CSV/JSON)、exams(9 科试卷)、research(24 来源)、docs_src(15 份 SDLC)、app(HTTP 原型+压测)、scripts、evidence、SCENARIO_REPORT.md
```

---

## 8. 后续修复与升级（2026-12-30）

### 8.1 场景 2 `confidence.low` 7/8 根因与修复
- 根因：`index.rs` 曾把 `rrf / max_rrf` 交给 `softmax(6·x)` + 归一化熵。RRF=1/(60+r) 值域压缩、β 过小使分布近乎均匀；归一化熵又惩罚候选数量。
- 修复：`hopfield::assess` 改为**尺度鲁棒**：`confidence = 0.7·(s1−s2)/s1 + 0.3·(HHI归一化集中度)`，阈值校准 0.12；`Explain` 输出 `confidence_margin/confidence_concentration`；新增小/大语料校准测试（`hopfield::tests::confidence_is_scale_invariant_and_does_not_penalize_long_tail`、`index::tests::confidence_large_corpus_clear_leader_and_tie_plateau`）。
- 实测复核（新 release `qb recall --json`）：场景 2 `Marguerite 发行验收 测试 风险` margin=0.240、confidence=0.169、low=false（旧公式下所有题几乎恒 low）；同路由相邻名次的真并列（RRF 相对差 1–2%、BM25 差 1–3%）仍正确判 low。

### 8.2 脱离 SQLite：Tantivy 单引擎（`docs/STORAGE_ENGINE.md`）
- 索引目录 `.quillbox/index/`（Tantivy 0.22）替代 `quillbox.db`（SQLite/FTS5）；全部实体以文档存储在单索引；BM25 多路 + 原有 RRF/PPR/assoc/置信度/explain 语义保持；`manifest.engine=tantivy-<ver>` 旧缓存自动重建。
- 场景 3：103 篇 reindex **0.30s**（release），索引 **1.3MB vs 旧 14.5MB**；80 线程并发检索 0 错误（最新 **1020 QPS / P95 185ms**，多次 535–1693 QPS，vs 旧 419 QPS/P95 483ms）；200 线程突发 0 错误（891 QPS / P95 395ms）；单线程 169 QPS；混合读写 0 错误；跨进程实测 MCP 提议 → CLI 人工批准 → MCP 不重启即时可见且 `preflight ok=true`。
- 场景 1：303 篇 / 6.3MB 语料 reindex **12.8s**（`WRITER_HEAP` 128MB；15MB 时 103s），索引 **16MB vs 旧 188MB**；`preflight` 0.94s `ok=true`。
- 场景 2：1403 篇 / 22M 字符 reindex **75s**，索引 **64MB vs 旧 272MB**；`preflight` 全量体检 64s 完成（旧版 17+ 分钟超时）；配置 `[lint] exclude_paths = [".quillbox/docs/corpus"]` 排除只读语料后 **0.2s `ok=true`**。
- 新增 `crates/quillbox-core/tests/long_horizon.rs`（T1–T4/T7，5 项全绿）；全量：90 lib + 10 e2e + 5 long_horizon + 1 recall_quality + 1 resilience + 14 MCP。

### 8.3 桌面端体验与 `.md` 默认应用
- 修复 qb 桌面界面无法滚轮下滚（`.main` 补 `min-height:0; overflow:hidden`）。
- `qb shell-register-md` / `Quillbox.exe --register-md` 注册 `.md/.markdown`（22 个 HKCU 值）；桌面端新增独立文件模式（非项目 md 预览/编辑/保存）；Windows UserChoice 需用户在弹窗点一次「始终」。

