# Quillbox 自研 100 题检索金标集与虚构语料库

本目录提供一套**全部原创、手写的虚构工程知识语料库**与配套的 **100 题检索评估金标集**，用于检验 Quillbox 的块级检索、Contextual 路径/标题前缀、`supersedes` 知识替代（knowledge update）、跨文档证据聚合以及「查无依据时拒答」等能力。

> **诚实声明**：所有业务实体、服务名、错误码、端口号、日期、参数与压测数字均为虚构演示数据，公司「蓝湾科技」及平台「远帆交易平台」纯属虚构，不对应任何真实企业或开源项目。本金标集是 **Quillbox 自研的 100 题内部评估集，不是 LongMemEval 或其他公开学术基准的官方题库**；仅借鉴「信息抽取 / 多文档推理 / 时序理解 / 知识更新 / 拒答」五类能力划分思路，所有题目与文档均自行撰写。

## 目录结构

- `vault/`：虚构研发知识库原始目录（评估器会将其载入隔离的临时测试项目，不会改动源文件）。
  - `architecture/`（6 篇 Markdown）：系统总览与端口分配、`nebula-cache` 缓存拓扑、`quill-gateway` 限流与请求头、`atoll-mq` 主题规范、`kelp-search` 索引与订单号规范、`reef-order` 订单状态机。
  - `api/`（6 篇 Markdown）：入站支付回调、令牌生命周期、创建订单、退款接口、出站 Webhook 与重放、全局错误码目录。
  - `decisions/`（9 篇 Markdown）：3 组显式替代知识卡（6 张 `card`）+ 决策演进时间线 + 对账批次窗口决策 + 序列化协议选型。
  - `runbooks/`（5 篇 Markdown）：支付补偿 SOP、认证大面积失败应急、缓存熔断恢复、蓝绿回滚、对账差异处置。
  - `ops/`（5 篇 Markdown）：值班与升级矩阵（仅岗位角色，无个人姓名/邮箱/电话）、支付外呼超时版本演进、变更窗口制度、数据库容量与备份基线、`coral-auth` 压测基线。
  - `governance/`（5 篇 Markdown）：`token` 预算与凭据治理、文档生命周期与 TTL、PII 脱敏、安全事件分级上报、双人复核与审计。
  - `scripts/`（4 个真实可执行小脚本）：
    - `scripts/check_cache.py`：检查缓存导出指标 JSON 的命中率（默认阈值 `0.85`）与 P99 延迟（默认 `25` ms）；退出码 `0` 达标、`1` 未达标、`2` 输入错误。
    - `scripts/extract_pay_errors.py`：从日志提取 `ERR_PAY_` 四位错误码与 `ORD-` 八位数字订单号，输出 `total_matches`、`affected_orders` 与按错误码计数的 `by_code` 字典。
    - `scripts/check_ports.ps1`：纯 ASCII TCP 端口连通性检查脚本（默认检查 `18080, 18081, 16379, 19443, 19090`），支持 `-AsJson`，首行带 `qb-meta:` JSON 元数据。
    - `scripts/recon_diff_summary.sh`：用 `awk` 汇总 `batch_id,order_no,expected_cents,actual_cents` 格式的差异 CSV（不一致行数、差额总分、去重订单数）。
- `golden.jsonl`：100 行评估题目（UTF-8 无 BOM、每行一条紧凑 JSON、以换行符结束）。

## 分类定义与精确数量

总计 **100 题**（80 道有答案题 + 20 道拒答题；60 道单文档金标题 + 20 道多文档金标题 + 20 道拒答题）：

| category | 数量 | `expect_absent` | `gold_paths` 规则 | `gold_substr` 规则 | 考察重点 |
| --- | --- | --- | --- | --- | --- |
| `extraction` | 22（`ex-01` ~ `ex-22`） | `false` | 1 个文件 | 1 个短且具区分度的子串 | 错误码、端口、参数、枚举、路径、脚本输出字段等精确抽取 |
| `multi_doc` | 20（`md-01` ~ `md-20`） | `false` | 2～3 个真实文件 | `[]`（空数组） | 必须拼合多篇文档才能完整回答的问题（重试→死信→值班升级等） |
| `temporal` | 18（`tm-01` ~ `tm-18`） | `false` | 1 个文件 | 1 个短且具区分度的子串 | 显式日期/时期限定（如「3 月版本」「4 月 20 日调整前」）、演进顺序、替代机制 |
| `knowledge_update` | 20（`ku-01` ~ `ku-20`） | `false` | 1 个文件 | 1 个短且具区分度的子串 | 旧卡被 v2 卡替代后的现行值（12 题），以及源文档更新后的现行口径（8 题） |
| `abstention` | 20（`ab-01` ~ `ab-20`） | `true` | `[]` | `[]` | 库内完全没有的主题，正确行为是查无依据并拒答，不能强行套用擦边文档 |

## JSONL 字段规范与匹配口径

每行 JSON 对象**严格包含以下 6 个字段**（与 `quillbox-core` 的 `GoldenCase` 结构一致）：

```json
{"id":"ex-01","question":"quill-gateway 网关的管理面健康检查 admin 端口是多少？","gold_paths":["architecture/系统总览与边界.md"],"gold_substr":["18081"],"category":"extraction","expect_absent":false}
```

- `id`（字符串）：全局唯一编号（前缀 `ex-` / `md-` / `tm-` / `ku-` / `ab-`）。
- `question`（字符串）：自然语言问题。
- `gold_paths`（字符串数组）：**相对于 `vault/` 的路径**，使用正斜杠 `/`，**不带 `.quillbox/docs/` 前缀**，例如 `"decisions/缓存TTL决策-v2.md"`、`"scripts/check_cache.py"`。
  - 评估器把 `vault` 装载到隔离项目后，会拿 `gold_paths` 与命中条目的相对路径（如 `.quillbox/docs/...`）做后缀/路径匹配（或等价的库内路径归一化匹配），因此使用 `vault` 相对路径即可干净命中。
  - 所有 `gold_paths` 都经过脚本校验：100% 指向磁盘上真实存在的文件。
- `gold_substr`（字符串数组）：要求在命中片段（snippet/text）中**按字面包含**的短子串。
  - **单文档有答案题（`extraction` / `temporal` / `knowledge_update`，共 60 题）**：填 1 个非空短子串（如 `"90 秒"`、`"ERR_PAY_4091"`、`"500 ms"` 等），确保不仅找对了文件，还命中了包含关键结论的那个块。
  - **多文档题（`multi_doc`）**：填 **`[]`**。原因：评估器对每个 `gold_path` 文件分别按路径覆盖计分（credit per-file coverage）；若对 2～3 篇不同文件强加同一个子串，会漏计那些只答对子问题一部分、但内容本身完全正确的文件。
  - **拒答题（`abstention`）**：`gold_paths: []` 且 `gold_substr: []`。
  - 全部 60 个非空 `gold_substr` 都经 Python 脚本按 `crates/quillbox-core/src/chunk.rs`（ATX 标题分节 + 600 字符上限贪心切行）模拟切块验证：每个子串**完整落在目标文件至少一个块内**（不跨块断裂），且重复出现时的各块语义均指向同一答案。

## 时间演进、显式替代与知识更新设计

### 1. 三组显式 `supersedes` 知识卡（`knowledge_update` 主力）

知识卡使用精确 frontmatter 键名（与 `meta_io.rs` 的 `meta_from_frontmatter` 函数对齐）：

- `qb_id` → 映射到 `meta.id`
- `qb_kind: card` → 映射到 `Kind::Card`（`project.rs` 的 `apply_supersedes` 只处理 `kind == Card` 的卡）
- `qb_status: active` → 显式声明现行状态（否则 `Status` 默认是 `Draft`）
- `qb_tags: [a, b]` → 行内列表（匹配 `Frontmatter::get_list` 按逗号切分的实现）
- `qb_supersedes: <v1文件名>` → 映射到 `meta.supersedes`；`apply_supersedes` 会拿它匹配目标文档的 `meta.id`、`rel_path`、文件名 `file_name(rel_path)` 或标题 `title`，匹配成功后**仅把旧卡状态改为 `superseded`**，旧卡正文与文件保留不动；默认检索排除 `superseded` 文件。

三组卡片链路：

| 旧卡（同步后被置为 `superseded`） | 现行卡（`active`） | 旧值 → 现行值 | 现行卡生效日期 |
| --- | --- | --- | --- |
| `decisions/缓存TTL决策-v1.md`（`card-cache-ttl-v1`） | `decisions/缓存TTL决策-v2.md`（`card-cache-ttl-v2`） | 固定 30 秒无抖动 → 90 秒 + 0 至 15 秒抖动（90～105 秒） | `2026-03-20` |
| `decisions/数据库连接池决策-v1.md`（`card-db-pool-v1`） | `decisions/数据库连接池决策-v2.md`（`card-db-pool-v2`） | 上限 50 / 空闲 5 / 超时 1500 毫秒 → 上限 120 / 空闲 10 / 超时 800 毫秒 | `2026-04-12` |
| `decisions/灰度发布比例决策-v1.md`（`card-rollout-v1`） | `decisions/灰度发布比例决策-v2.md`（`card-rollout-v2`） | 首批 5% / 观察 15 分钟 → 首批 20% / 观察 30 分钟 | `2026-05-08` |

重要细节：**v2 现行卡正文刻意不复述旧版数值**（不写成「由 5% 上调到 20%」），避免旧数字借 active 文档混入检索结果。`ku-01` ~ `ku-12` 只把 `gold_paths` 指向 v2 卡（且 `gold_paths` 中不含 v1 路径），从而直接检验「被 `superseded` 的旧卡是否被默认检索正确排除」。

### 2. 时间演进与源信息更新（`temporal` 与 `ku-13` ~ `ku-20`）

普通文档（非 card）通过「分日期小节 + `变更记录` + `更新时间` 头部」保存版本演进，文件本身保持 `active`：

- `ops/payment-retry-timeout.md`：`tide-pay` 外呼超时三版演进（`2026-02-01` 版 `800 / 2500 ms` → `2026-03-15` 三月版 `500 / 1800 ms` → `2026-08-01` 现行版 `600 / 2000 ms` 且最大尝试 1 次）。
- `api/auth-token-lifecycle.md`：`access_token` 初版 `30 分钟` → `2026-04-02` 加固后现行 `15 分钟`。
- `architecture/reef-order-state-machine.md`：未支付关单 `15 分钟` → `2026-04-25` 起 `30 分钟`。
- `api/refund-api.md`：部分退款旧上限 2 次 → `2026-06-30` 起 3 次。
- `api/webhook-replay-guide.md`：出站重试旧上限 5 次 → `2026-07-09` 起 3 次（间隔 10/30/90 秒）。
- `architecture/quill-gateway-routing.md`（单租户默认 QPS `400` → `2026-06-18` 起 `600`）与 `decisions/对账批次窗口决策.md`（日终对账旧启动 `00:30` → `2026-05-21` 起 `01:30`）等。

因为历史值与现行值都在各自 `active` 文档的独立小节中，问「2026 年 3 月版本是多少」或「5 月 10 日当时执行什么值」时，不依赖已 `superseded` 的卡片也能检索到对应小节。

### 3. 秘密门禁负样本与虚构主题隔离

- `governance/token预算与凭据治理规范.md` 专门包含以下容易误触敏感词告警的散文表达：`token 预算为 ... tokens`、`tokens_used`、`access_token` 的刷新周期，以及占位符 `<API_KEY>`、`<YOUR_TOKEN>`、`${API_KEY}`。
- 全库 40 个文件经与 `crates/quillbox-core/src/privacy.rs` 等价的规则脚本扫描：**0 条凭据命中、0 条真实 PII 命中**（不包含 `sk-`、`ghp_`、`AKIA` 等真实密钥前缀，不包含 `token=真实值` 赋值，IP 示例只用 `127.0.0.1` 与 RFC 5737 文档保留段）。因此该文档既检验「讨论 token/凭据的文档能否正常入库被检索」，也是秘密门禁零误报的负样本。
- 20 道 `abstention` 题的主题（Kubernetes 注解、火星氧气 SLA、2028 股权激励、QKD 专线报价、南极冰芯甲烷等）在库内完全无答案，且经词元重合度审计：每道题与任意单篇库内文档的共享非通用二元词组（bigram）不超过 2 个（仅剩「中的」「百分」等功能碎片），避免词法检索被密集同词擦边干扰。

## 释义/同义替换（paraphrase）题目清单

为检验纯词法检索（BM25）在「用户换了一种说法」时的语义鸿沟，我们在 `extraction` 与 `knowledge_update` 中刻意安排了 **15 道同义改写题**（用与文档原文不同的自然措辞提问）：

`ex-02`, `ex-05`, `ex-08`, `ex-09`, `ex-11`, `ex-15`, `ex-19`, `ex-20`, `ex-22`, `ku-01`, `ku-06`, `ku-10`, `ku-14`, `ku-16`, `ku-19`

例如 `ex-15` 用「商品有破损质量问题」对应文档枚举描述中的 `QUALITY_ISSUE`，`ku-06` 用「每个实例现在最多能同时借出多少条数据库连接」对应文档中的「最大连接数上限」。如果纯 BM25 在这部分题上召回弱于全文改写更贴近的题，属于**预期暴露的真实短板**，可用 `--ablation` 观察 Contextual 路径前缀与 PPR 分别能补回多少。

## 如何运行评估

以下命令使用仓库已规划的 `qb` 子命令接口（在仓库根目录执行）：

```bash
# 1) 基本评估（默认 dataset 与 vault 就在本目录，显式写出更稳妥）
qb eval --dataset examples/eval/golden.jsonl --vault examples/eval/vault --k 20 --json --out eval-report.json

# 2) 四格消融评估：纯 BM25 基线 / Contextual BM25（仅开 context 前缀）/ +PPR（仅开 PPR） / Contextual+PPR（全开）
qb eval --dataset examples/eval/golden.jsonl --vault examples/eval/vault --ablation --json --out ablation-report.json

# 3) Token 预算、时延与证据命中对照：Quillbox context vs 递归子串 grep 后读命中行 vs grep 后读命中文件全文
qb bench --dataset examples/eval/golden.jsonl --vault examples/eval/vault --budget 1200 --json --out bench-report.json
```

`qb eval` 会在隔离临时项目中装载 `vault`（不会把本目录改造成 `.quillbox` 项目，也不会污染源语料文件）。

## 结果解读须知（诚实边界）

1. **检索命中 ≠ 端到端问答准确率**：`gold_substr` 只验证命中的片段里是否出现了目标关键事实字符串，并不自动判断一个 LLM 最后生成的回答是否通顺、完整或没有幻觉。`abstention` 的「拒答率」取决于评估器如何判定系统在无相关命中时是否表达「查无依据」（例如 `found=false` 或显式拒答标记）。
2. **不要与公开权威榜单横向对比**：这 100 题是自研、中文为主、规模适中的工程验收集，题目数量和领域分布都不同于 LongMemEval 等公开基准。不要把这里的 Recall@K / nDCG / 拒答率写成「超越某公开榜单 SOTA」的结论。
3. **分类间难度差异是刻意设计的**：`multi_doc` 一篇问题需要多篇证据同时进入前 K 条，召回难度天然高于单文档 `extraction`；`knowledge_update` 依赖索引同步后 `superseded` 状态过滤是否生效；`abstention` 的关键词与库内低重合是故意的（用于测试拒答而非强行命中）。
