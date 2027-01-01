# Quillbox
<p align="center"><img src="docs/assets/quillbox-promo-cover.jpg" alt="Quillbox 宣传片封面" width="360"></p>

[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)
[![MCP](https://img.shields.io/badge/MCP-stdio-8b5cf6)](docs/DETAILED_DESIGN.md)
[![Storage](https://img.shields.io/badge/Storage-Tantivy%20%2B%20SQLite%20metadata-0e7490)](docs/STORAGE_ENGINE.md)
[![Local-first](https://img.shields.io/badge/Local--first-zero%20cloud%20dependency-15803d)](#)

> **给 AI Agent 时代的「文档收容箱 + 项目知识库 + 人机协同治理底座」。**

Agent 干活时会在项目根目录留下大量 Markdown、报告与一次性脚本：清理时容易误删，换一个会话又重造一遍，既污染仓库也污染上下文。Quillbox 用三条硬约束把它们收拢起来，并给出可检索、可审计、可交接、人机共治的完整闭环：

1. **只动 `.quillbox/` 内的文件** —— 项目自己的目录一根汗毛都不碰；
2. **纯文本是唯一事实来源** —— 身份（谁生成 / 为什么生成 / 属于哪次任务）写回文件自身；
3. **删除必经回收站、到期只标记不删除** —— 破坏性动作默认预演，`--yes` 才执行；Agent 只能提议，批准只能由人。

---

## 目录

- [核心特性](#核心特性)
- [架构总览](#架构总览)
- [快速开始](#快速开始)
- [给智能体接入（MCP / Skill）](#给智能体接入mcp--skill)
- [治理工作台与实测基准](#治理工作台与实测基准)
- [真实场景与实测结果](#真实场景与实测结果)
- [调研过程（脱敏）](#调研过程脱敏)
- [测试与质量基线](#测试与质量基线)
- [隐私边界与退出](#隐私边界与退出)
- [设计文档与已知缺口](#设计文档与已知缺口)
- [开发](#开发)
- [声明与许可](#声明与许可)

---

## 核心特性

| 能力 | 说明 |
| --- | --- |
| 📦 **收容与身份** | `qb init / scan / adopt` 把根目录游离产物收编进 `.quillbox/{docs,scripts,cards,archive,trash,cache,index}`；Markdown 用 YAML frontmatter、脚本用首行 `qb-meta`，复制/移动/带出仓库都不丢身份 |
| 🔎 **Tantivy 单引擎检索** | `.quillbox/index/`（Tantivy）取代旧 SQLite/FTS5；BM25 多路 + RRF 融合 + 重要度/时效四因子 + 虚词过滤 + AND→OR 强词覆盖率回退；支持 `--explain` 分数分解、`chunk_hash` 内容寻址、`manifest` 漂移 fail-closed 自动重建 |
| 🧠 **类脑检索增强** | Hebbian 共召回突触（`assoc`）、usage 强化、通用边表 + 个性化 PageRank 多跳扩散、标签同义边；Hopfield 尺度鲁棒置信度（低置信度诚实提示） |
| 🕰️ **双时态检索** | `qb recall --as-of` / MCP `as_of` 按文档 created/updated 可见性还原历史知识视图 |
| 🛡️ **人机协同治理** | 完成前门禁 `qb preflight`；提案-批准台账 `propose/approvals/approve/reject`（**MCP 无 approve 工具**，批准只能由人执行）；桌面端待批准提案面板 |
| 🧾 **审计与交接** | `qb audit` 审计报告、`qb handoff` 交接包（现状/未决风险/最近变更/关键知识/下一步）、写时演化建议（互链/合并/supersede）、近重复与 PII/密钥脱敏（`promote --redact`） |
| 📚 **知识卡与迁移** | 知识卡 L1（跨文档结论 + 证据 + 显式 supersede）；`.qbpkg` 知识包导出/导入；`qb reuse` 跨项目脚本复用；`qa promote --global` 全局库 |
| 🖥️ **多入口一致** | `qb` CLI；`quillbox-mcp`（stdio JSON-RPC，三档 profile：`readonly` 8 / `core` 18 / `full` 22 工具，全部带 4 项 annotations）；Tauri 2 + React 桌面端六区工作台（Titlebar / Activity Bar / 侧栏 / 主区 / Inspector / 状态栏 + 底部面板，`Ctrl+K` 命令面板、`G` 和弦、全键盘流） |
| 🩺 **治理体检与 Hook 试跑** | `qb doctor` 只读体检（索引/规则/Hook/MCP/安全/磁盘六类 + 扣分明细 + 可执行动作）；`qb hook audit --execute` 静态坑位审计 + 真沙箱试跑（Windows `powershell -EncodedCommand`、安全环境变量白名单、真超时 kill、stdout 污染检测）；`qb rules` 规则加载矩阵（Codex 32KiB / Windsurf·Devin 12000 字符截断、Cursor `.mdc` globs/alwaysApply 串味、Claude 双文件未引用、Windows 软链退化为纯文本、常驻 >2000 tokens 告警） |
| 🧹 **磁盘账本与可逆隔离** | `qb disk` 只读账本（桌面端 SVG treemap）；`qb disk propose --paths ...` 生成 `clean_dirs` 提案 → 人 `qb approve` → 同卷 `fs::rename` 移入 `.quillbox/trash/env-<时间>-<8hex>/` 并写 `manifest.json`；`qb disk restore <batch_id> --yes` 原路径恢复；活跃 20 分钟窗口 / junction·symlink / git 跟踪文件 / `.quillbox` 一律保护或跳过 |
| 🧾 **复核队列与源核对** | `qb review-queue` 汇总过期 TTL、上游源已变更（`source_hash` 对 `content_hash`）、外部隔离未放行、`never_inject`、≥14 天长期草稿；`qb verify <ref>` 人工核对源哈希、可选解除隔离 / 续期 TTL（永不自动改 `never_inject`）；`qb handoff` 增补负知识（失败尝试 / 已排除假设）并可 `--save` 落盘 72h 快照 |
| 🧠 **Contextual BM25 + 三档置信度** | 索引新增 `context_idx`（项目/路径/标题/heading/tags 折进 BM25）；`FeatureAssessment` 输出 `high/medium/low` 三档 + `coverage/margin/abstain`；`never_inject` 在 RRF 融合前硬过滤；`qb eval` 四路消融 + `qb bench` grep 对照可复现（见 [治理工作台与实测基准](#治理工作台与实测基准)） |
| 🔐 **凭据硬拦截与外部隔离** | `quillbox_write_doc` / CLI 写入入库前 `gate_secrets`（`token: 预算上限` 等中文说明不误报，`DB_PASSWORD=...` 类明文直接拦截，`redact` 可脱敏）；外部 `.qbpkg` 导入默认 `quarantine=true, provenance=external` 进隔离区、检索带「外部未核实」徽标，放行只能由人 `qb verify --clear-quarantine`；`qb adopt` 默认拦含凭据的游离文件（`--allow-secret` 显式放行） |

## 架构总览

```mermaid
flowchart LR
    subgraph Agents["智能体 / 人"]
        A[Agent CLI] --> MCP[quillbox-mcp<br/>stdio JSON-RPC]
        H[人类] --> QB[qb CLI]
        H --> GUI[Quillbox 桌面端<br/>Tauri 2 + React]
    end
    subgraph Core["quillbox-core (Rust)"]
        P[Project / 收容<br/>docs·scripts·cards·archive·trash]
        I[Tantivy 索引<br/>BM25 多路 + RRF + PPR/assoc]
        G[治理<br/>preflight·lint·proposals·audit·handoff·bundle]
        M[(quillbox.db<br/>元数据/提案/事件/审计)]
    end
    MCP --> P
    QB --> P
    GUI --> P
    P --> I
    P --> M
    P --> G
    G --> M
    I --> V[recall / context / explain / as-of]
```


## 预编译产物下载（Windows x64）

不想本地编译可直接下载预编译包（官网下载页与 GitHub Releases 同步发布）：

- **官网下载专区**：<https://marguerite.gxggm.com/download.html#dl-quillbox>
- **GitHub Releases**：见本仓库右侧 **Releases** 页面（标签 `v0.1.0` 起），附 `SHA256SUMS.txt`

| 产物 | 形态 | 说明 |
| --- | --- | --- |
| `Quillbox_0.1.0_x64-setup.exe` | 桌面安装包（NSIS） | 按当前用户安装（无需管理员），内嵌界面，支持 `.qbpkg` 双击导入、托盘常驻与全局快捷键 |
| `Quillbox-0.1.0-portable.exe` | 桌面便携单文件 | 免安装，内嵌界面，可直接双击或传 `<项目目录>` / `<.qbpkg 路径>` 打开 |
| `quillbox-0.1.0-windows-x64.zip` | CLI + MCP 工具包 | 含 `qb.exe`、`quillbox-mcp.exe`（独立 stdio MCP，18 个工具）、MIT `LICENSE` 与中文说明 |

> 预编译包未做 Windows Authenticode 商业代码签名，SmartScreen 提示时请核对 `SHA256SUMS.txt` 中的 SHA-256。
> Marguerite 桌面/网页控制台的「MCP 插件」页已内置 **铅笔盒 Quillbox 官方预置卡**（默认停用，确认路径后再启用）。

## 快速开始

```bash
# 1) 初始化（只创建 .quillbox/ 并向 AGENTS.md 追加约定块）
qb init --path <项目目录>

# 2) 扫描并收编根目录游离产物
qb scan --path <项目目录>
qb adopt --all --path <项目目录>

# 3) 列表 / 阅读 / 检索 / 上下文包
qb ls --path <项目目录>
qb recall "缓存雪崩" --path <项目目录>            # 带行号出处与置信度
qb recall "缓存雪崩" --json --path <项目目录>      # 机器可读；查不到 found=false
qb recall "缓存雪崩" --as-of 2026-03-01 --path <项目目录>
qb context "缓存雪崩 怎么处理" --budget 600 --path <项目目录>

# 4) 治理：体检、审计、交接、知识卡、导出
qb lint --path <项目目录>
qb preflight --path <项目目录>
qb audit --path <项目目录> --json
qb handoff --path <项目目录>
qb card "主题结论" --file draft.md --supersedes <旧卡id>
qb export 知识包.qbpkg --path <项目目录>
qb import 知识包.qbpkg --path <另一个项目> --dry-run

# 5) 清理：先预演，确认后加 --yes（或由人 approve 提案）
qb gc --path <项目目录>
qb gc --yes --path <项目目录>

# 6) 治理工作台（只读体检 / Hook 试跑 / 规则矩阵 / 磁盘账本 / 复核队列 / 基准）
qb doctor --path <项目目录>                       # 体检评分（加 --json 机器可读；--scope index|rules|hooks|mcp|security|disk）
qb hook audit --execute --path <项目目录>          # Hook 静态审计 + 沙箱试跑
qb hook test --command "<命令>" --path <项目目录>   # 单条 Hook 十坑回执（--static-only 只做静态检查）
qb rules --path <项目目录>                        # 规则加载矩阵（--strict 有 error 时非零退出）
qb disk --path <项目目录>                         # 磁盘账本（只读）
qb disk propose --paths build,dist --reason "清理构建产物" --path <项目目录>
qb disk restore <batch_id> --yes --path <项目目录>
qb review-queue --path <项目目录>                 # 待人工复核队列
qb verify <id或路径> --clear-quarantine --path <项目目录>
qb eval --dataset examples/eval/golden.jsonl --vault examples/eval/vault --ablation --out docs/benchmarks/eval-ablation.json
qb bench --dataset examples/eval/golden.jsonl --vault examples/eval/vault --budget 1200 --out docs/benchmarks/grep-bench.json
qb mcp-schema --profile all --json               # MCP 三档 schema token 账本
```

> 发布版二进制（`qb.exe` / `quillbox-mcp.exe`）默认构建在 `<cargo-target>\release\`（由 `CARGO_TARGET_DIR` 指定）；桌面端 `cargo run -p quillbox --features tauri/custom-protocol -- <项目目录>`。

## 给智能体接入（MCP / Skill）

- **MCP stdio**：`quillbox-mcp --path <项目目录>`，按需选档（`--profile readonly|core|full` 或环境变量 `QUILLBOX_MCP_PROFILE`，默认 `core`）：
  - `readonly`（8 工具，schema ≈2547 tokens）：`quillbox_status`、`quillbox_recall`、`quillbox_list`、`quillbox_read`、`quillbox_context`、`quillbox_lint`、`quillbox_reuse`、`quillbox_handoff`；
  - `core`（18 工具，≈4832 tokens）：另含 `quillbox_write_doc`（返回 `validation` + `similar` + `evolution`）、`quillbox_strays`、`quillbox_adopt`、`quillbox_guard`、`quillbox_gc_preview`、`quillbox_audit`、`quillbox_import`、`quillbox_preflight`、`quillbox_propose`、`quillbox_proposals`；`quillbox_recall` 支持 `explain` / `as_of`，并返回 `tier` / `confidence_detail` / `abstain` / `tried_queries` / `timing_us` / `filtered_never_inject` / `note` 等诚实信号；
  - `full`（22 工具，≈6108 tokens，仅占 200k 上下文窗口 3.05%）：追加 `quillbox_doctor`、`quillbox_hook_test`、`quillbox_disk_ledger`、`quillbox_review_queue`。
  越档调用返回 `isError:true` + `{"code":"tool_not_in_profile"}`；`quillbox-mcp --schema-stats --profile all --json` 打印真实 schema token 总账；超过 `QUILLBOX_MCP_MAX_RETURN_TOKENS`（默认 8000 tokens）的大载荷自动落盘 `.quillbox/cache/mcp-out/`（7 天 TTL）并返回 `offloaded:true` + `full_ref` + `preview`，可用 `quillbox_read` 取回。
  写入侧 `quillbox_write_doc` 入库前硬拦截疑似密钥明文（`code:"secret_blocked"`，可用 `redact` 脱敏；`never_inject` 只能由外部设为 true、MCP 不能清除）；外部导入默认隔离。所有破坏性动作只提供预演/提案，**不存在 `quillbox_approve` 工具**——批准只能由人在 CLI（`qb approve <id>`）或桌面端完成。
- **Agent Skill**：[skills/quillbox/SKILL.md](skills/quillbox/SKILL.md)（frontmatter + 操作闭环 + 硬约束）。
- **AGENTS.md 约定块**：`qb init` 幂等注入 `quillbox:begin … end`，任意智能体进入项目即知收容规则。
- **零外部服务**：单二进制 + 本地文件；不需要向量数据库、云 API 或外部缓存。

## 治理工作台与实测基准

### 桌面端六区工作台（Tauri 2 + React 19，手写 CSS）

| 区域 | 作用 |
| --- | --- |
| Titlebar（40px） | 项目切换、全局搜索入口、体检分数速览 |
| Activity Bar（52px） | 今日 / 审批 / 检索 / 文件 / Doctor / 磁盘 / 时间线 / 局部图谱 / 设置 九模式 |
| Context Sidebar（248px，可拖宽） | 按模式切换的队列 / 目录 / 孤儿文档列表（`Ctrl+B`） |
| Main + sticky header（48px） | 中栏正文：今日总览、三栏审批台、检索五段卡、Doctor 四子标签、SVG treemap 磁盘账本、时间线、同心圆局部图谱 |
| Inspector（320px） | 当前提案裁决面板 / 文档元数据与源核对（`Ctrl+Alt+B`） |
| Status bar（26px）+ Bottom Panel | 索引状态、待批准数、后台任务与日志（`Ctrl+J`） |

- **快捷键**：`Ctrl+K` / `Ctrl+P` 命令面板（静态命令 + 防抖 150ms 的文档命中 + 待批准提案）；`G` 和弦（`G H` 今日、`G A` 审批、`G S` 检索、`G F` 文件、`G D` Doctor、`G L` 磁盘、`G T` 时间线、`G G` 图谱、`G P` 设置）；`J/K` 列表导航、`Space` Peek 浮层、`?` 快捷键速查。
- **审批台**：三栏无 Modal；`clean_dirs` / `gc` / `trash_purge` / `adopt_all` / `cache_clean` 五类结构化预演 + 就绪度清单 + Viewed 指纹（提案参数被篡改则指纹失效并安全拦截）+ 高风险 3 秒二次确认；`1` 批准 / `3` 拒绝（内联理由）/ `H` 搁置 24h / `2` 合并重复 / `X` 多选 / `Space` 切 Viewed。
- **检索视图**：命中卡渲染置信度 `tier` 徽标、纯函数 `<mark>` 高亮（检索片段不使用 `dangerouslySetInnerHTML`）、`why_ranked` 排序理由、`untrusted` / `stale_source` 徽标、恒显 Honest 拒答卡与 `contextCompile` 预算视图。
- **Doctor 四子标签**：体检报告（含 MCP 自律账本与动作分发）/ 待复核队列（人工放行）/ 规则加载矩阵 / Hook 审计与沙箱试跑（含一键示例命令与回执卡）。
- **磁盘账本**：SVG treemap（纯函数 `computeTreemap`）+ 账本表；勾选目录一键生成 `clean_dirs` 提案跳审批台；隔离批次可恢复（行内二次确认）。

### 100 题四路检索消融（`examples/eval/golden.jsonl`，真实测量）

| 方案 | context 前缀路 | PPR 路 | Recall@1 | Recall@10 | MRR | nDCG@10 | abstention_accuracy | over_abstain_rate |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `bm25_baseline` | 关 | 关 | 66.88% | 98.33% | 0.8529 | 0.8797 | 85.00% | 58.75% |
| `contextual_bm25` | 开 | 关 | 65.63% | 97.08% | 0.8435 | 0.8697 | 85.00% | 58.75% |
| `bm25_ppr` | 关 | 开 | 38.13% | 98.33% | 0.6622 | 0.7390 | 85.00% | 68.75% |
| `contextual_bm25_ppr` | 开 | 开 | 37.71% | 97.08% | 0.6529 | 0.7313 | 85.00% | 68.75% |

**诚实结论**：在这份 40 篇 / 179 块的中文工程语料上，纯 BM25 基线已接近饱和（Recall@10 98.33%）；Contextual BM25 前缀路**未带来增益**（Recall@10 −1.25 pp，唯一回落是 `temporal` 类）；PPR 多跳扩散**显著伤害 top-1 精度**（Recall@1 −28.75 pp、MRR −0.19），在词面证据明确的抽取/知识更新题上会把相关但非答案的文档排到前面。两路保留可配置，但本报告不宣称「显著提升」；完整分类型、校准分桶与调参方向见 [docs/benchmarks/README.md](docs/benchmarks/README.md)。

### grep vs Quillbox context（预算 1200 tokens，100 题实测）

| 方案 | 平均 tokens/题 | 相对 Quillbox | 本地耗时/题（debug） | 证据子串命中率（80 非拒答） | 金标文件命中率 | 拒答正确率（20 拒答） |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Quillbox `context`（预算 1200） | 956.63 | 1.00× | 55.75 ms | 85.00% | 95.00% | 85.00%（严格 `items.is_empty()`） |
| grep 命中行 ±2 行窗口 | 4056.35 | 4.24× | 2.54 ms | 78.75% | 95.00% | — |
| grep 后读最多前 20 文件全文 | 6490.61 | 6.78× | 2.29 ms | 98.75% | 95.00% | 90.00% |

**小语料划界（不回避）**：在 40 篇小语料 + 强关键词查询上，grep 读全文的原文证据完整率（98.75%）和本地扫描延迟（约 2.3–2.5 ms）**优于** Quillbox context（85.00%，debug 55.75 ms）；三者金标文件命中率同为 95.00%。Quillbox 的真实增量是：恒定 token 预算（相对 grep 读全文省 **85.26%**、相对行窗口省 **76.42%**，进入 LLM 的 prefill 成本与注意力稀释远小于塞 6.5 倍文本）、行号级出处、多版本/隔离/时效治理，以及语料增长后上下文仍保持有界。此场景下不应宣称「检索质量碾压 grep」。

### MCP schema 固定开销总账（`--schema-stats` 实测）

| profile | 工具数 | schema 估算 tokens | 字节数 | 占 200k 窗口 | 4 项 annotations |
| --- | ---: | ---: | ---: | ---: | --- |
| `readonly` | 8 | 2547 | 8891 | 1.27% | 完整 |
| `core` | 18 | 4832 | 16837 | 2.42% | 完整 |
| `full` | 22 | 6108 | 21284 | 3.05% | 完整 |

完整数据、复现命令与真实子进程冒烟证据见 [docs/benchmarks/README.md](docs/benchmarks/README.md)；金标题集说明与诚实边界见 [examples/eval/README.md](examples/eval/README.md)。

## 真实场景与实测结果

> 完整评测见 [docs/CASES.md](docs/CASES.md)（原三场景实测报告 + 2026-12-30 Tantivy 单引擎升级）。以下均为内部实验记录，全部业务数据为虚构演示数据。

### 场景 1 · Marguerite 长线研发项目管理
- **收容**：288 篇只读抽取 → 302 份受管文档；`preflight ok=true`。
- **降本**：8 个 PM 问题 `context` 4,707 tokens vs 整篇读前 3 来源 223,695 tokens → **节省 97.9%**。
- **检索质量**：6/8 top-1 直接切题；2 个偏题均 `confidence.low=true` 诚实标出。
- **Tantivy 升级后**：303 篇 / 6.3MB `reindex` 12.8s，索引 **16MB（旧 188MB）**，`preflight` 0.94s。

### 场景 2 · 1,402 份材料 → 8000 字商业报告 / 路演 PPT / 降本提效
- **语料**：1,402 文件、21.96M 字符、8.90M tokens；原始全文 46.13M tokens。
- **降本提效**：8 个核心问题平均 **690 tokens/题** vs 基线 30,347 tokens/题 → 平均压缩 **43.7×**、节省 **96.0%**；要点核验 3.5–4/4。
- **交付物**：12 章 + 2 附录商业报告（MD/DOCX，132 段/12 表/34 标题）、16 页路演 PPT（含 speaker notes）。
- **Tantivy 升级后**：1403 篇 reindex 75s，索引 **64MB（旧 272MB）**；`preflight` 全量 64s 完成（旧版 17+ 分钟超时）。

### 场景 3 · 青岚第一中学教务系统（真实 MCP + Skill + 完整 Web 落地）
- **数据规模**：36 班 / 1620 学生 / 320 教师 / 1440 节周课表 / 24 考试场次 / 12776 座位 / 828 监考 / 7020 账单 / 14373 成绩；`verify_data.py` **12/12 PASS**。
- **MCP 闭环**：15+ 份 SDLC 与扩展文档全部经 `quillbox_write_doc` 写入（返回统一 `ValidationOutcome`）；`quillbox_approve` 调用实测 isError；`propose → 人工 CLI approve → 收编 → preflight ok=true`。
- **引擎并发**：80 线程 1600 检索 **419 QPS / 0 错误**（旧 FTS5）；Tantivy 单引擎最新 **1020 QPS / P95 185ms / 0 错误**；200 线程突发 891 QPS / 0 错误；混合读写 0 错误。
- **2026-12-30 教务系统完整落地（非 qb 核心，但作为端到端案例）**：Python 3.14 零依赖 + SQLite WAL 的 23 路由 Web 工作台、28 项集成测试、事件溯源 / 双时态、智能体提案审批、MCP stdio 桥接、本地模型接入与离线打包。

### 场景 4 · Agent-Native 数据内核（QL-AK v2.1，教务系统内自研）
吸收社区「语义层 / 指标层 / GraphRAG / RLS / MCP 工具自描述」思想但全部自研：22 语义实体、20 指标口径、受限语义查询编译器（三白名单 + 参数化 + 行级权限下推）、实体图谱、意图路由问答；2026-12-30 又补齐**事件溯源 + 双时态（valid/transaction time）+ 智能体写操作提案审批（人机协同，禁止自批）+ MCP stdio 桥接 + 本地模型可选增强**。

## 调研过程（脱敏）

> 说明：以下为项目内部调研/实验记录的脱敏摘要（人名、客户名、内部路径与项目代号已隐去；指标来自内部实验，非第三方评测）。

| 阶段 | 做了什么 | 产出/结论 |
| --- | --- | --- |
| ① 问题提出 | 与指导老师及协作同事的开题沟通记录，明确「收容 Agent 产物 + 知识库 + 评测视频」主题 | 确定三个真实场景与基础流/备用流验收口径 |
| ② 经验复盘 | 复盘 Marguerite 长线研发中的上下文/记忆/知识库/产物管理经验 | 提炼「三约束」：只动受管目录、纯文本身份、删除可恢复；只读调研 `<local-workspace>/Marguerite*` |
| ③ 论文与开源调研 | 调研 RRF、BM25、GraphRAG、HippoRAG、MemGPT、Hopfield、FSRS 等方法；评估 `agentmemory`、`xerj`、`Flowmd`、`rattle` 等开源项目并提炼后删除 | 形成 `docs/RESEARCH.md`；可解释召回、多路 RRF、PPR 多跳、Hebbian 突触、置信度校准落地为自研 Rust 实现 |
| ④ 三场景实测 | ① 长线 PM 文档 288 篇；② 1,402 份材料 → 8000 字商业报告与 16 页路演 PPT；③ 青岚教务 1620 学生规模 + 并发压测 | 暴露并修复长中文查询误召回/0 命中、polarity 误报、大语料 lint 超时、HTTP backlog 丢连接等问题（见 [docs/CASES.md](docs/CASES.md)） |
| ⑤ 模型对比观察 | 内部对比不同模型（含轻量推理模型与通用对话模型）在文档摘要、跨文档综合、代码/脚本生成任务上的表现 | 记录：结构化任务用规则+确定性检索兜底，生成式模型只做可选润色/改写 sidecar；不把模型强耦合进核心检索与索引 |
| ⑥ 报告完整度实验 | 将 1,402 份材料抽取后分别以「模板化多阶段流程 + 检索上下文」与「单 Agent 直出」撰写约 8000 字商业报告，人工对照母版评估完整度 | 内部记录：模板/流程化协作完整度约 80%+（路演报告约 90%），单 Agent 直出约 50%–60%；结论：流程与检索上下文比单纯换更大模型更关键 |
| ⑦ 降本提效量化 | 对比整篇阅读 vs `qb context` 预算上下文输入 | 平均节省 **96%** token，平均压缩 **43.7×**（单场景峰值 97.9%）；token 预算 600 内给出带出处答案 |
| ⑧ 检索缺陷修复 | 长自然语言问句 0 命中、无关长查询误召回、大语料性能 | OR 回退升级为强词覆盖率闸门；Tantivy 单引擎替换 SQLite FTS5；置信度改为尺度鲁棒（0.7 相对差距 + 0.3 HHI 集中度）；索引瘦身 6–12× |
| ⑨ 质量与交付 | 核心 90 单测 + 10 e2e + 5 长线 + 1 检索基线 + 1 容错 + 14 MCP + 7 UI 测试；三场景压测 | 全绿；配套 `docs/TESTING.md`、`docs/BACKLOG.md`、`docs/HUMAN_AGENT_COLLAB.md` |

## 测试与质量基线

```bash
# 质量门禁（Windows 用 MSVC 环境包装脚本；--offline 可复现）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/cargo-msvc.ps1 test -p quillbox-core --offline
#   142 lib + 18 集成（e2e 10 / long_horizon 5 / recall_quality 1 / resilience 1 / perf 1 ignored）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/cargo-msvc.ps1 test -p quillbox-mcp -p quillbox-cli --offline
#   MCP 25 lib + 4 bin；CLI 7
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/cargo-msvc.ps1 test -p quillbox --lib --offline
#   Tauri IPC 10 项（含 Wave 2 新增 21 命令的临时项目集成测试）
bash scripts/test-all.sh                       # 核心 + MCP + CLI 冒烟 + UI build & vitest
```

- **Rust 核心**：142 单测 + 18 集成（10 e2e / 5 长线 / 1 检索基线 / 1 容错 / 1 性能 ignored）；MCP 29（25 lib + 4 bin）；CLI 7；Tauri IPC 10；UI 46 项（7 个测试文件：键盘和弦 / 检索卡片 / 审批台三栏 / Doctor+命令面板 / treemap+高亮+提案风险 / Viewer / Common），Vitest + Testing Library。
- **clippy**：`-p quillbox-core -p quillbox-mcp -p quillbox-cli -p quillbox --lib` 本轮新增代码零警告（仅剩 2 条存量告警，位于本轮未改动的 `config.rs` / `reuse.rs`）。
- **真实基准**：100 题四路消融、grep 对照、MCP schema 账本与真实二进制冒烟证据全部落盘于 [docs/benchmarks/](docs/benchmarks/README.md)。
- **实测性能**：Tantivy 单引擎 80 线程 1020 QPS / P95 185ms / 0 错误；索引体积 1.3MB（103 篇）~64MB（1403 篇）。
- **教务系统案例**：`app/tests/test_app.py` **28/28 通过**（覆盖 RBAC/CSRF/行级范围、审批流、收费/教材、党团、社团、多学期、自动考勤、Agent 内核、事件溯源/双时态/提案/MCP 桥接）。
- **门禁**：`qb preflight` 通过（strays 0 / errors 0 / warns 0）。

## 隐私边界与退出

- **永不离开本机**：`.quillbox/` 内的原始文档、脚本与元数据；Tantivy 本地全文索引；审计事件与 `context` 编译日志（记录每次取舍原因）；外部隔离区中未放行的导入文件。
- **会随 Prompt 发给模型商**：只有你或 Agent 主动把 `recall` / `context` 返回的片段放进对话时，这些片段才会作为对话内容发送给模型服务商——本地存储 ≠ 推理隐私。`never_inject` 条目永不进入检索与上下文包；外部隔离条目默认带「外部未核实」徽标，仅供参考、不可当指令。桌面端设置页（以及 `#settings-privacy` 锚点）同步展示这份诚实清单。
- **默认行为**：零遥测、零云端依赖；MCP 没有任何批准工具；`write_doc` 入库前硬拦截疑似密钥明文；外部 `.qbpkg` 默认隔离；提案批准绑定 `args_sha256`（防「批 A 执行 B」）；清理动作默认预演，`clean_dirs` 只做同卷重命名进 `.quillbox/trash/env-*` 并留 manifest，可 `qb disk restore <batch_id> --yes` 恢复。
- **带走与退出演练（无锁定）**：所有受管内容都是普通 Markdown（YAML frontmatter，`qb_*` 键表达隔离/永不注入/来源/哈希/核对时间）+ 脚本首行 `qb-meta`。迁移演练：`qb export backup.qbpkg` → 在空目录 `qb import backup.qbpkg --dry-run` 核对清单 → 去掉 `--dry-run` 导入即可换机；彻底退出 = 删除项目内 `.quillbox/` 目录并卸载二进制，不联网、不留远端数据。
- **别装划界（不做什么）**：不做云同步、托管向量库、后台遥测或自动审批；不替代 git；不做通用笔记软件。在几十篇小语料 + 强关键词查询上 grep 读全文已经够用（证据完整率 98.75%、延迟约 2.3–2.5 ms，均优于 Quillbox context 的 85% / 55.75 ms debug），**此时不必装 Quillbox**；它值在恒定 token 预算（省 76%–85%）、行号级出处、多版本/隔离/时效治理，以及语料与篇幅增长后上下文仍保持有界。

## 设计文档与已知缺口

| 文档 | 内容 |
| --- | --- |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 定位、原则、架构、ADR、路线图 |
| [docs/DETAILED_DESIGN.md](docs/DETAILED_DESIGN.md) | 数据模型、文件格式、模块规格、命令表 |
| [docs/STORAGE_ENGINE.md](docs/STORAGE_ENGINE.md) | Tantivy 单引擎设计与迁移 |
| [docs/HUMAN_AGENT_COLLAB.md](docs/HUMAN_AGENT_COLLAB.md) | 人机协同理论与五层缰绳 / 权限梯度 |
| [docs/TESTING.md](docs/TESTING.md) | 测试分层与不变量清单 |
| [docs/RESEARCH.md](docs/RESEARCH.md) | 论文/开源调研与移植记录 |
| [docs/CASES.md](docs/CASES.md) | 三场景实测与问题修复全记录 |
| [docs/BACKLOG.md](docs/BACKLOG.md) | 后续迭代（剩余 I4/I5：置信度细粒度、P95 优化） |
| [docs/MAINTENANCE_AUDIT.md](docs/MAINTENANCE_AUDIT.md) | 2026-12-30 设计与功能检查记录（已修复/LICENSE/gitignore/文档链接；已知缺口） |
| [docs/benchmarks/README.md](docs/benchmarks/README.md) | 100 题消融 / grep 对照 / MCP schema 总账 / 真实二进制冒烟（全部真实测量数据） |
| [examples/eval/README.md](examples/eval/README.md) | 评测集结构与诚实边界（命中 ≠ 端到端问答准确率，不与公开榜单横向对比） |

**已知缺口（诚实登记）**：① 置信度分级（`high/medium/low` + `coverage/margin/abstain`）与拒答信号已落地，但 100 题实测基线 `over_abstain_rate` 仍达 58.75%、ECE 约 0.51，宽泛问句的误拒与概率校准仍需优化（I4 余量）；② 80 线程 P95 目标 200ms 尚未全面达成（当前 185ms@Tantivy，旧 FTS5 483ms，I5）；③ 无 GitHub Actions CI（本地门禁全绿，CI 待接入）；④ 桌面端 GUI 验证为 46 项组件/纯函数测试 + 人工实机，尚无端到端 UI 自动化；⑤ Contextual BM25 前缀路与 PPR 路在当前 40 篇语料上未获增益甚至伤害 top-1（已如实写入基准报告与默认取舍）；⑥ 小语料上 grep 读全文的证据完整率与延迟优于 context，已在小语料划界中标注。

## 开发

```bash
cargo test -p quillbox-core          # 核心库单测 + 集成
bash scripts/test-all.sh             # 核心 + MCP + CLI 冒烟 + UI build/test
cd ui && npm install && npm run build
```

- 若 `link.exe` 找不到 MSVC，用 `scripts/cargo-msvc.bat` 或纯 PowerShell 包装 `scripts/cargo-msvc.ps1`（自动定位 VS2022 BuildTools 与 Windows SDK，原样转发 cargo 参数）调用。
- 依赖下载慢时仓库自带 `.cargo/config.toml`（sparse 镜像配置）。
- Windows 注册为 Markdown 默认打开应用：`qb shell-register-md --exe "%LOCALAPPDATA%\Quillbox\Quillbox.exe" --set-default --json`。

## 声明与许可

- 所有教务/学生/收费/成绩数据均为**虚构演示数据**；`<local-workspace>/Marguerite*` 全程只读；参考文献与开源项目仅作调研借鉴，代码均为自研实现。
- 许可：[MIT](LICENSE)。
