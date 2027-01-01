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
- [真实场景与实测结果](#真实场景与实测结果)
- [调研过程（脱敏）](#调研过程脱敏)
- [测试与质量基线](#测试与质量基线)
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
| 🖥️ **多入口一致** | `qb` CLI、`quillbox-mcp`（stdio JSON-RPC，18 工具，带 annotations）、Tauri 2 + React 桌面端（查看/编辑/分栏/元数据/提案面板/Markdown 默认打开） |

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
```

> 发布版二进制（`qb.exe` / `quillbox-mcp.exe`）默认构建在 `<cargo-target>\release\`（由 `CARGO_TARGET_DIR` 指定）；桌面端 `cargo run -p quillbox --features tauri/custom-protocol -- <项目目录>`。

## 给智能体接入（MCP / Skill）

- **MCP stdio**：`quillbox-mcp --path <项目目录>`，18 个工具：
  `quillbox_status`、`quillbox_recall`（支持 `explain` / `as_of`）、`quillbox_list`、`quillbox_read`、`quillbox_write_doc`（返回 `validation` + `similar` + `evolution`）、`quillbox_strays`、`quillbox_adopt`、`quillbox_guard`、`quillbox_gc_preview`、`quillbox_context`、`quillbox_lint`、`quillbox_reuse`、`quillbox_audit`、`quillbox_import`、`quillbox_preflight`、`quillbox_propose`、`quillbox_proposals`、`quillbox_handoff`。
  其中所有破坏性动作只提供预演/提案，**不存在 `quillbox_approve` 工具**——批准只能由人在 CLI（`qb approve <id>`）或桌面端完成。
- **Agent Skill**：[skills/quillbox/SKILL.md](skills/quillbox/SKILL.md)（frontmatter + 操作闭环 + 硬约束）。
- **AGENTS.md 约定块**：`qb init` 幂等注入 `quillbox:begin … end`，任意智能体进入项目即知收容规则。
- **零外部服务**：单二进制 + 本地文件；不需要向量数据库、云 API 或外部缓存。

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
cargo test -p quillbox-core                    # 90 lib + 10 e2e + 5 long_horizon + 1 recall_quality + 1 resilience
cargo test -p quillbox-mcp                     # 14 项协议/工具/人机协同测试
bash scripts/test-all.sh                       # 核心 + MCP + CLI 冒烟 + UI build & vitest
```

- **Rust 核心**：90 单测 / 10 集成 / 5 长线 / 1 检索基线 / 1 容错；MCP 14 项；UI 7 项（Vitest + Testing Library）。
- **实测性能**：Tantivy 单引擎 80 线程 1020 QPS / P95 185ms / 0 错误；索引体积 1.3MB（103 篇）~64MB（1403 篇）。
- **教务系统案例**：`app/tests/test_app.py` **28/28 通过**（覆盖 RBAC/CSRF/行级范围、审批流、收费/教材、党团、社团、多学期、自动考勤、Agent 内核、事件溯源/双时态/提案/MCP 桥接）。
- **门禁**：`qb preflight` 通过（strays 0 / errors 0 / warns 0）。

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

**已知缺口（诚实登记）**：① 宽泛问句的 `confidence.low` 区分度仍可提升（I4）；② 80 线程 P95 目标 200ms 尚未全面达成（当前 185ms@Tantivy，旧 FTS5 483ms，I5）；③ 无 GitHub Actions CI（本地脚本全绿，CI 待接入）；④ 桌面端 GUI 自动化清单仍以手工+组件测试为主。

## 开发

```bash
cargo test -p quillbox-core          # 核心库单测 + 集成
bash scripts/test-all.sh             # 核心 + MCP + CLI 冒烟 + UI build/test
cd ui && npm install && npm run build
```

- 若 `link.exe` 找不到 MSVC，用 `scripts/cargo-msvc.bat` 包装调用。
- 依赖下载慢时仓库自带 `.cargo/config.toml`（sparse 镜像配置）。
- Windows 注册为 Markdown 默认打开应用：`qb shell-register-md --exe "%LOCALAPPDATA%\Quillbox\Quillbox.exe" --set-default --json`。

## 声明与许可

- 所有教务/学生/收费/成绩数据均为**虚构演示数据**；`<local-workspace>/Marguerite*` 全程只读；参考文献与开源项目仅作调研借鉴，代码均为自研实现。
- 许可：[MIT](LICENSE)。
