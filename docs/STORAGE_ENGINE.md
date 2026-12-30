# 存储与检索引擎：从 SQLite 到 Tantivy 单引擎（脱离 SQLite）

> 背景：用户指出 Quillbox 应「结合现有数据库技术和开源技术二次深度优化，脱离 SQLite 并做到更好」。本文记录选型调研、架构设计、迁移策略与实测对比（实测数据在实现完成后回填，见文末）。

## 1. 为什么不再用 SQLite（现状问题，来自三场景实测）
| 问题 | 实测/表现 |
| --- | --- |
| 索引体积膨胀 | 场景 1：6.3MB 语料 → `.quillbox/quillbox.db` ~188MB（约 30×，含 FTS5 影子表 + chunks 原文冗余）；场景 2：34MB 语料 → 272MB |
| 大规模重建慢 | 场景 2：1403 文件 / 22M 字符 `qb reindex` 4 分钟（debug）；场景 1 `qb card` 每次触发全量 sync |
| FTS5 能力有限 | 我们在 SQLite 上自行做 CJK 单字+二元组展开、RRF 排序、弃用 FTS5 BM25 数值（SQL 仅取顺序）；难以扩展向量/列式字段/自定义打分 |
| 关系 schema 迁移手工 | 多次 `ALTER TABLE` 补列；查询分散在 30+ 条 SQL 字符串，难以类型检查与复用 |
| 并发写/锁 | 单写者 + 文件锁；Windows 下多线程读吞吐已观察到 80 线程 P95 483ms（见 `showcase/EVALUATION.md`） |
| 两种数据模型耦合 | 关系表 + 全文表 + JSON 字符串（tags 用 `\u{1}` 拼接、edges.source_counts 存 JSON），查询/更新耦合在 SQL 中 |

SQLite 本身仍是优秀嵌入式关系库（FTS5 性能/单文件/事务成熟，参考业内对比：SQLite FTS5 在中小规模 10 万条 BM25 查询吞吐可达 ES 最小集群 1.8×、内存 1/7），但对 Quillbox 这种**文档+倒排+图谱小关系**的本地知识索引缓存，Rust 原生搜索引擎更契合。

## 2. 候选技术对比（调研 2026-12-29）
| 方案 | 类型 | 优点 | 缺点/取舍 |
| --- | --- | --- | --- |
| SQLite + FTS5（旧） | 嵌入式关系库+虚表 | 成熟、单文件、SQL 事务、生态广 | schema 迁移手工、体积膨胀、FTS 打分/扩展受限、并发写单点 |
| **Tantivy**（选定） | 纯 Rust 嵌入式搜索引擎（Lucene 风格） | 真 BM25、stored fields 文档存储、mmap、列式 fast field、增量 segment + 原子 commit、多线程无锁读者、Rust 原生、可扩展 tokenizer/向量字段（tantivy-vector 等生态） | 单写者；无 SQL join/事务（我们在 Rust 里做）；更新是删除+新增；二进制体积增大 |
| LMDB/heed + Tantivy | 嵌入式 KV（mmap B+tree, MVCC）+ FTS | LMDB 读极快、多进程并发读；KV 存关系元数据 | 双引擎一致性/事务边界复杂；Windows 编译 C 依赖；本次先不引入 |
| redb + Tantivy | 纯 Rust ACID KV + FTS | 纯 Rust、MVCC | 同样双引擎一致性问题；高并发多开受限 |
| DuckDB | 进程内 OLAP SQL（列式） | 分析快、Parquet、扩展多 | 面向 OLAP，逐条更新/并发写弱，不适合在线索引缓存；体积大 |
| Meilisearch/Typesense | 独立搜索服务 | 开箱即用、中文分词方案多 | 需要外部进程/端口，违背本地优先单二进制；运维成本高 |
| LanceDB / 向量库 | 列式向量库 | 语义检索强 | 词法/结构化/事务/图谱仍需另一套；本阶段先以 BM25 为主，语义作为可选 sidecar |

**结论：Tantivy 单引擎**（所有实体以带 `doc_type` 的文档存于同一索引；倒排字段做 BM25 多路检索；stored fields/JSON 做元数据、chunk 原文、图边、usage、proposals、manifest、events）。优点：单文件目录（`index/`）、原子提交、无 SQL 拼接、并发读者 mmap 无锁、未来可直接加向量字段或 HNSW 扩展。

## 3. 架构设计
### 3.1 文档模型（单索引，`doc_type` 区分）
| doc_type | uniq/键 | 主要字段 |
| --- | --- | --- |
| `file` | `file:<id>` | 存储 `Entry` JSON；索引 `title_idx/task_idx/tags_idx/summary_idx/body_idx`（值均为 `index_tokens()` 空格分隔 token）；`rel_path`、`status` 等 |
| `chunk` | `chunk:<file_id>:<idx>`（owner=file_id） | `chunk_id`(u64)、`file_id`、`idx`、`heading_path`、`line_start`、`line_end`、`text`、`content_hash`；索引 `heading_idx`、`text_idx`（BM25 分字段） |
| `usage` | `usage:<file_id>` | hits、last_hit_at |
| `syn` | `syn:<a>:<b>`（a<b） | weight、updated_at（用于 Hebbian 联想与衰减） |
| `proposal` | `proposal:<id>` | `Proposal` JSON |
| `meta` | `meta:<key>` | `manifest`、`links`、`edges`（JSON）、`events`、`next_chunk_id` |

### 3.2 并发与提交
- **进程级注册表**：`Index::open(path)` 通过全局 `OnceLock<Mutex<HashMap<PathBuf, Weak<Engine>>>>` 共享同一个 `Engine`（Tantivy `Index` + `IndexReader` + 延迟创建的 `Mutex<Option<IndexWriter>>`）。同进程 80 个线程 `Index::open` → 共享 reader，无锁并发检索（满足 `capacity_bench`）。索引目录被外部删除时自动重建句柄。
- **延迟提交（group commit）**：`upsert/remove/record_recall/...` 写入 writer 并置 `dirty`；任意读/检索入口（`search*`, `all`, `get`, `manifest_status` 等）若 `dirty` 先 `writer.commit() + reader.reload()`，使 1000 次 upsert 的 sync 只做一次 commit；`Drop` 时尝试 flush。Tantivy 单次 commit 原子可见（崩溃时旧快照仍可读；manifest 身份不符/索引损坏时 `Project::index()` 自动全量重建）。
- **删除**：按 `uniq` / `owner` 字段 term 删除（文件删除同时删其 chunks、usage、相关 syn；保留 events 审计）。

### 3.3 检索映射（保持既有语义）
- 三路：主路（`doc_type=chunk`，每 term 的 `heading_idx(boost 8) OR text_idx(boost 1)`，AND→OR 回退）、heading 路（`heading_idx`）、meta 路（`doc_type=file`，title 5 / tags 2 / task 2 / summary 3）；路由后仍进入原有 RRF(k=60) 加权、PPR/assoc 路、OR 强词覆盖率闸门、`as_of` 可见性、尺度鲁棒置信度（`hopfield::assess`）、`explain` 分解。
- 权重/排序常数 `RRF_K/W_REL/...` 不变；`expected_manifest()` 增加 `engine: "tantivy-<版本>"`，旧 SQLite 索引（无此键/新索引目录为空）manifest 校验失败 → `Project::index()` 自动 `sync_with` 重建（迁移零手工）。

### 3.4 索引目录与迁移
- 新布局：`.quillbox/index/`（Tantivy 索引目录）替代 `.quillbox/quillbox.db`。旧 `.db` 不自动删除；首次 `Project::index()` 自动构建新索引（`qb reindex` 同样）。
- `quillbox.db` 相关测试/示例改为新路径；`project.rs` 中原本用 `rusqlite` 篡改 manifest 的测试改为删除/重建索引目录等价验证。

## 4. 实测对比（2026-12-30）
| 指标 | SQLite FTS5（旧，`showcase/EVALUATION.md`） | Tantivy 单引擎（新） |
| --- | --- | --- |
| 场景 3 索引大小（103 docs） | 14.5 MB（`.quillbox/quillbox.db`） | **1.3 MB**（`.quillbox/index/`，约 1/11） |
| 场景 3 重建/迁移 | 首次构建（旧库） | `qb reindex` 103 篇 **0.30s**（release）；旧 `.db` 自动忽略、新索引重建 |
| 场景 1 索引大小（303 docs / 6.3 MB 语料） | 188 MB（`.quillbox/quillbox.db`，约 30×） | **16 MB**（`.quillbox/index/`，约 1/12） |
| 场景 1 重建 | 首次构建（旧库，debug 21s） | `qb reindex` 303 篇 **12.8s**（release；`WRITER_HEAP` 15MB 时 103s，见下） |
| 场景 2 索引大小（1403 docs / 22M 字符） | 272 MB（`.quillbox/quillbox.db`） | **64 MB**（`.quillbox/index/`，约 1/4.25） |
| 场景 2 重建 | 4 分钟（debug，旧库） | `qb reindex` 1403 篇 **75s**（release） |
| 大语料 `preflight` | 17+ 分钟超时（旧库 + 未排除只读语料） | 排除 `docs/corpus`（`[lint] exclude_paths`）后 **0.2s `ok=true`**；即便全量体检也降到 **64s**（不再超时）；场景 1/3 分别 0.94s / 0.46s |
| 单线程 100 请求 | 282 QPS / P50 2.65ms / P95 8.13ms | **169 QPS / P50 4.11ms / P95 14.98ms / 0 错误**（多次 128–265 QPS，随机器负载波动） |
| 80 线程 1600 请求 | 419 QPS / P50 107ms / P95 483ms / 0 错误 | **1020 QPS / P50 57.4ms / P95 185.2ms / 0 错误**（多次运行 535–1693 QPS、P95 121–382ms，取决于机器并发负载） |
| 200 线程突发 1000 请求 | 347 QPS / P95 1744ms / 0 错误 | **891 QPS / P50 142.5ms / P95 395.1ms / 0 错误**（历史 662 QPS / P95 467ms） |
| 混合 800 读 + 200 写（4 写线程 record_recall） | 读 372 QPS / 写 652 QPS | 读 **187 QPS**（P95 258ms）/ 写 **12,923 QPS** / 0 错误（软写入：usage/syn 先内存生效，随 flush/Drop 落盘） |
| 并发读扩展性 | 80 线程即饱和 ~419 QPS | 16→851 QPS / 64→1014 QPS（16 核机器、受环境负载影响；同等 80 线程下相对旧引擎 QPS 1.3–4×、P95 改善） |
| 全量测试 | 88 lib + 10 e2e + 1 recall_quality + 1 resilience + 14 MCP | **90 lib + 10 e2e + 5 long_horizon + 1 recall_quality + 1 resilience + 14 MCP 全绿** |

### 4.1 实现结构（最终）
- `crates/quillbox-core/src/engine.rs`（~880 行）：Tantivy schema（`doc_type/uniq/group/file_id/chunk_id/status` + tokenized 索引字段 `heading_idx/text_idx/title_idx/task_idx/tags_idx/summary_idx/body_idx` + stored `data` JSON）、进程级共享注册表（`Weak<Engine>`）、`State{writer, mem, counters}`、`Mem` 内存镜像（files/rel_index/first_chunk/usage/synapses/links/edges/proposals/events/manifest）、延迟提交、**提交后释放 IndexWriter 锁**（跨进程可先后写）、`.qb-engine-commit` 令牌 + `refresh_if_external()` 跨进程刷新（其它进程提交后本进程读入口自动 reload reader 并重建 Mem）、`soft_dirty` 软写入（`record_recall` 的 usage/synapse 信号不触发每次读 commit）。
- `crates/quillbox-core/src/index.rs`（~2355 行）：所有公开 API 不变；BM25 路线由 Tantivy 查询（主路 heading 8 / text 1；heading 路 1/0；meta 路 title 5/tags 3/task 2/summary 2；整文档搜索 title/task/tags/summary/body）；RRF/PPR/assoc/强词闸门/尺度鲁棒置信度/explain/manifest/proposals/events 语义保持；`expected_manifest()` 增加 `engine: tantivy-<ver>`。
- 调优记录：Tantivy `IndexWriter` 内存堆从默认 15MB 提到 **128MB**（`engine.rs::WRITER_HEAP`）——大语料 `reindex` 从大量小 segment + 合并风暴（场景 1 实测 103s）降到 **12.8s**；`index/` 目录丢失/损坏时 `Project::index()`（manifest 校验失败）自动全量重建。
- `layout.rs`：`db()` 改为 `.quillbox/index` 目录（`DB="index"`）；`project.rs`：`sync_with` 末尾 `idx.flush()` 立即提交并释放写锁；索引目录丢失/损坏时 `Project::index()`（manifest 校验）自动重建。
- 验证：`tests/long_horizon.rs` T1–T4/T7 全通过；跨进程实测：MCP `quillbox_propose`（进程 A）→ `qb approve`（进程 B）→ 进程 A 不重启立即读取到批准结果与 `preflight ok=true`。

## 5. 参考
- Tantivy 与 Lucene 对比：<https://m.blog.csdn.net/gitblog_00947/article/details/151505850>
- Tantivy 性能/延迟：<https://blog.csdn.net/gitblog_00063/article/details/151506779>
- SQLite FTS5 对比参考：<https://m.toutiao.com/article/7697515099002520098/>、<https://blog.csdn.net/weixin_29722783/article/details/167864089>
