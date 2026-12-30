# Quillbox 总体设计

> 版本 v0.1 · 2026-12-29 · 状态：v0.1 已实现并通过实机验证

## 1. 定位

**Quillbox 是给 AI Agent 时代的「文档收容箱 + 项目知识库」。**

| 用户 | 他们得到什么 |
| --- | --- |
| C 端个人 / 开发者 | 根目录不再堆垃圾；误删可恢复；md 秒开阅读与编辑；报告到期自动提醒；把散落文档变成可检索的本地知识库 |
| B 端团队 | 每份 Agent 产物有来源与任务归属（可审计、可交接）；发布前清理有预演与回收站兜底；知识跨会话、跨项目沉淀 |
| Agent 本体 | 一套稳定的「写哪儿、怎么命名、怎么复用、怎么清理」契约（AGENTS.md + CLI `--json` + 待接入的 MCP / Skill） |

## 2. 问题从哪来

1. **根目录污染**：Agent 把 md / 脚本随手写在项目根，部署前一键清理容易把有用的文档一起删掉，或者留下断链。
2. **只增不减**：每换一个会话或 Agent 就新造脚本，不查有没有现成的；本地存储压力持续增大。
3. **磁盘压力下的鲁莽行为**：桌面端项目构建时磁盘紧张，Agent 会删文件腾空间或把构建产物四处分摊，放大垃圾。
4. **决策史丢失**：覆盖式重写把"为什么这么定"的过程文档冲掉，后来者只能看到结论。
5. **上下文污染**：把已废弃的 md 喂给新 Agent，比浪费 token 更危险——它会照着过时结论干活。
6. **敏感信息外泄**：token、内网地址混在过程日志里被一起打包提交。
7. **查看门槛高**：只想扫一眼 md，却要开 VSCode 或等 Agent 工具加载环境。

**第一性原理**：把 Agent 产物当"文件"是不够的，得给每个文件一个**身份**（谁、何时、为何产生）和**生命周期**（该活多久、何时该走）。

## 3. 设计原则（硬约束）

| # | 原则 | 含义 |
| --- | --- | --- |
| P1 | **纯文本是唯一事实来源** | 身份写回文件自身（md 用 frontmatter，脚本用首行注释）；Tantivy 索引（`.quillbox/index/`）只是派生缓存，可随时重建 |
| P2 | **只动 `.quillbox/` 内文件** | 收编 = 移动，不修改项目其它目录；扫描只读 |
| P3 | **删除必经回收站** | 任何删除先入 `.quillbox/trash/`，保留身份与审计，可原位/受管恢复 |
| P4 | **到期只标记不删除** | `tick` 只把到期文件标为 `stale`；真正的清理由 `gc` 显式触发，且默认预演 |
| P5 | **破坏性操作默认 dry-run** | CLI 需 `--yes`；GUI 先弹预演再确认 |
| P6 | **不做隐式破坏** | 收编保留已声明的 kind / status；只补空缺字段 |
| P7 | **本地优先、无损往返** | 不联网也能用；未知的 frontmatter 键原样保留；保留原文件的编码与换行风格 |

## 4. 架构总览

```
┌──────────────────────────── 使用面 ────────────────────────────┐
│  cli `qb`   │  桌面端 (Tauri 2 + React 19)  │  MCP (stdio) + Skill │
└──────┬──────┴───────────────┬───────────────┴────────┬──────────┘
       │                      │                        │
       ▼                      ▼                        ▼
┌──────────────────────── quillbox-core（纯 Rust 库） ───────────┐
│  scan ──► adopt ──► meta_io（身份读写）──► project::sync       │
│                                  │               │            │
│  lifecycle(tick/gc/archive) ◄────┴──► index(Tantivy)    │
│  trash(restore/purge)   guard(磁盘水位/可回收)   agents_md    │
└──────────────┬───────────────────────────────┬────────────────┘
               ▼                               ▼
        .quillbox/（文件系统）            index/（Tantivy，可重建）
```

**一次典型的数据流**：Agent 在根目录产出 `排查报告.md` → `qb scan` 发现游离产物 → `qb adopt` 移入 `.quillbox/docs/`，按文件名推断为 `report`（TTL 14 天），补齐身份字段 → `qb reindex`/`sync` 写入索引（正文 + 中文分词 FTS）→ 桌面端/CLI 秒开阅读或检索 → 到期 `tick` 标 `stale` → `gc` 预演 → 确认后进回收站。

## 5. 模块清单与状态

| 模块 | 职责 | 状态 |
| --- | --- | --- |
| Intake 收容 | `scan` 发现游离产物，`adopt` 收编、去重、保留声明 | ✅ v0.1 |
| Provenance 身份 | `meta_io` 读写 frontmatter / 注释元数据，哈希、引用计数 | ✅ v0.1 |
| Lifecycle 生命周期 | `tick` / `gc` / `archive`，TTL 策略 | ✅ v0.1 |
| Trash 回收站 | 移入 / 恢复 / 清空（预演） | ✅ v0.1 |
| Guard 磁盘守卫 | 磁盘水位、受管占用、可回收量、建议；桌面端系统托盘常驻摘要（60s 轮询）、关窗收起托盘 | ✅ v0.1 / v0.4 托盘 |
| Viewer 查看器 | 预览 / 编辑 / 原文，元数据与审计面板；总览仪表盘（KPI、状态条、到期时间线、canvas 力导向拓扑） | ✅ v0.1 查看器；v0.2 总览 |
| Search 检索 | CJK 单字+二元组分词，FTS5 全文；标题分块 + `qb recall`（标题路径、行号出处、absent 态） | ✅ v0.1 整篇；v0.2 块级已落地 |
| Knowledge 知识库 | 标题分块、`recall`、引用图谱、总览仪表盘、`qb lint`、知识卡（L1）+ 显式 supersede、知识包导出（`.qbpkg`） | ✅ v0.2；✅ v0.3 全部 |
| Agent 接入 | CLI `--json`、MCP server（`quillbox-mcp`，stdio 9 个工具）、Agent Skill（`skills/quillbox/SKILL.md`） | ✅ v0.2 |
| Reuse 复用 | `qb reuse`（项目内 + 跨项目全局库，先查后建）、全局库 `qb promote` / `--global` | ✅ v0.4（部分） |

## 6. 存储布局

```
<项目>/
  .quillbox/
    docs/  scripts/  cards/  archive/  trash/  cache/
    index/  config.toml
  AGENTS.md        # qb init 追加一段受管块（幂等，块外内容不动）
```

- `.quillbox/index/`（Tantivy）是缓存，不是事实源：删掉后 `qb reindex`（或下次 `Project::index()` 清单校验失败自动重建）即可重建。
- `.quillbox/` 之外的任何文件只读不改；唯一例外是 `AGENTS.md` 中由 `<!-- quillbox:begin --> … <!-- quillbox:end -->` 包住的块。

## 7. 关键决策记录（ADR 摘要）

| # | 决策 | 理由 |
| --- | --- | --- |
| D1 | Rust workspace：`core` + `cli` + `src-tauri` | 核心逻辑与界面解耦；CLI 和 GUI 共享同一套约束 |
| D2 | 身份写进文件自身而非旁路数据库 | 文件可被复制/移动/带出仓库而不丢身份；符合 P1 |
| D3 | 自研极简 frontmatter 解析（不引 YAML 依赖） | `qb_*` 键都是扁平标量/列表；保留未知键与未闭合块（视为正文），避免误吞 |
| D4 | Tantivy 单引擎 + 自研 CJK 分词 | 索引侧输出「单字+相邻二元组」作为 token 写入 Tantivy 倒排字段（heading/text/meta 多字段 BM25 + 原有 RRF/PPR/置信度），零外部模型；详见 STORAGE_ENGINE.md |
| D5 | Tauri 2 + React 19 + CodeMirror 6 + markdown-it | 与 Flowmd 同栈；安装包小；查看器用 `html:false` 转义所有内嵌 HTML |
| D6 | 破坏性操作一律「默认预演 + `--yes` / GUI 二次确认」 | 清理本身高危，先把最坏情况摆出来再动手 |
| D7 | 编码兼容：UTF-8 / UTF-8 BOM / GB18030，写回保持原编码与换行 | 借鉴 Flowmd 的「无损往返」；避免老项目里的 GBK 文档一碰就坏 |

## 8. 参考项目与借鉴映射

| 来源 | 借鉴了什么 | 落到哪里 |
| --- | --- | --- |
| **Flowmd**（Tauri 2 md 编辑器） | 无损往返（编码 / 换行 / 未知键保留）；`encoding_rs` UTF-8→GB18030 回退；单实例与文件关联；设计文档结构 | `textio` 模块（v0.1.1）；路线图里的分栏视图、`.mdz` 类归档包 |
| **Marguerite**（记忆 / 知识库工程） | ① 受管目录（`code-wiki/` 独立于有门禁的 `docs/`）；② KB 质量闭环：去噪→索引→图谱→完整性审计→可重建；③ 分块口径：按 ATX 标题切节、块头带标题路径、记录 1-based 行区间、单块 ≤600 字符；④ 双轨检索（通用知识与业务数据分离、查不到就明说 absent）；⑤ 知识卡 L0 证据（追加不改写）→ L1 编译页（显式 supersede 不覆盖）→ 图谱 → 索引；七类 lint | `docs/ARCHITECTURE.md` §9 与 v0.2/v0.3 路线图（分块检索、引用图谱、知识卡、lint） |
| **rattle**（Anthropic 形式化验证语言） | ① Agent Skill 的写法：frontmatter + 「The loop」操作闭环 + 硬约束（宁可报告未完成，也不削弱契约）；② 契约式不变量（requires/ensures）驱动测试 | `skills/quillbox/SKILL.md`（v0.2）；`docs/TESTING.md` 的不变量清单；集成测试 |

## 9. 路线图

| 版本 | 主题 | 关键交付 |
| --- | --- | --- |
| **v0.1** ✅ | 治理：收容 / 身份 / 清理 / 守卫 | CLI、核心库、桌面端查看器与编辑器、回收站、守卫、CJK 检索 |
| **v0.1.1** | 健壮性 | 编码兼容（GB18030/BOM 无损往返）、二进制文件跳过、集成测试与测试脚本 |
| **v0.2** | 知识库 + Agent 接入 | ✅ 标题分块 + `qb recall --json`；✅ 引用图谱 + 总览可视化（canvas）；✅ MCP server + Agent Skill；✅ `qb lint` |
| **v0.3** ✅ | 知识卡与协作 | 知识卡（`qb card`，显式 supersede 不覆盖）；知识卡 lint（broken-supersede / claim-without-evidence / duplicate-topic）；知识包导出 `qb export`（`.qbpkg` = 标准 ZIP：manifest + README + 文件原件） |
| **v0.4** ✅ | 复用与跨项目 | 脚本复用 `qb reuse`；跨项目全局库（`~/.quillbox/global` / `QB_GLOBAL_HOME`，`qb promote`、`qb <cmd> --global`、MCP `quillbox_reuse`；全局库自带回收站，`qb trash-list/gc --global` 可用）；磁盘守卫托盘（tray-icon，关窗收起、快捷键唤回） |
| **v0.5** | 生态 | ✅ 单实例 + 路径参数打开（`quillbox.exe <目录|文件>`；第二实例把路径转发给已有窗口并定位文档）；✅ 团队审计 / 交接报告（`qb audit`）；✅ 知识包导入 `qb import`；✅ release 构建与发布说明（`docs/RELEASING.md`）+ `.qbpkg` 文件关联；✅ 扩展协议 v1（`docs/PLUGINS.md`：策略 `[lint]` 开关/严重度、CLI JSON 契约、MCP+Skill、数据格式）；⏳ v0.6：自定义 kind 注册表、导出器钩子 |

## 10. 非目标

- 不做云同步与账号体系（本地优先；导出/分享走文件）。
- 不做通用笔记软件（不追求双链笔记的全部形态；聚焦 Agent 产物治理）。
- 不取代版本控制（不提交、不改写 git 历史；只负责工作区里的"过程文件"）。
