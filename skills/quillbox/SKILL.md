---
name: quillbox
description: 用 Quillbox 治理项目里的 Agent 产物：检索知识库（qb recall / MCP）、把文档写进受管目录、收编游离 md/脚本、清理前预演。适用于「项目根目录堆满 md 和脚本」「清理项目临时文件」「找项目已有资料」等场景。
license: MIT
---

# 使用 Quillbox

Quillbox 把 Agent 产出的文档和脚本收进 `.quillbox/`，每个文件带身份（谁、为何产生）与生命周期（活多久）。只需记住一句话：**读先 recall，写进受管目录，清理只预演、不亲手删。**

## 两种接入方式

- **MCP（首选）**：配置 stdio 服务器 `quillbox-mcp --path <项目目录>`，工具见下表。
- **CLI**：`qb`（全局 `--json`、`--path`）。

| 想做什么 | MCP 工具 | CLI |
| --- | --- | --- |
| 看项目现状 | `quillbox_status` | `qb status --json` |
| 找已有资料 | `quillbox_recall` | `qb recall "<关键词>" --json` |
| 按预算取上下文 | `quillbox_context`（推荐，省 token） | `qb context "<问题>" --budget 600` |
| 列出文件 | `quillbox_list` | `qb ls --json` |
| 读文件 / 片段 | `quillbox_read`（可带 `line_start` / `line_end`） | `qb show <id\|路径>` |
| 写文档 | `quillbox_write_doc` | 写入 `.quillbox/docs/` 后 `qb reindex` |
| 看游离产物 | `quillbox_strays` | `qb scan --json` |
| 收编 | `quillbox_adopt`（先 `dry_run: true`） | `qb adopt --all` |
| 磁盘守卫 | `quillbox_guard` | `qb guard --json` |
| 清理预演 | `quillbox_gc_preview` | `qb tick` 然后 `qb gc` |
| 登记清理提案 | `quillbox_propose`（只能提议） | `qb propose <gc\|trash_purge\|adopt_all\|cache_clean> --reason "…"` |
| 看提案 | `quillbox_proposals` | `qb approvals` |
| 完成前自检 | `quillbox_preflight` | `qb preflight`（未通过退出码 1） |
| 真正清理 | 不提供 —— 由用户执行 | `qb gc --yes`（需用户确认） |

## The loop

1. **开局**：`quillbox_status`，看 `strays`（根目录垃圾）、`expired`（快过期的报告）、`counts`。
2. **找资料**：先用 `quillbox_context`（带 token 预算，自动 full→excerpt→locator 降级）一次拿到带出处的上下文；需要更多细节再用 `quillbox_recall` + `quillbox_read` 的 `line_start` / `line_end` 回读原文，再动手。
   - `found: false` → **如实说「知识库里没有」**，换个说法再查或问用户；不要编造库里没有的结论。
3. **写产物**：`quillbox_write_doc`（`kind: doc | report | script | log`、`task`、`tags`）。
   - 长期知识用 `doc`；一次性排查/报告用 `report`（默认 14 天后提示清理）；日志/临时用 `log`（7 天）。
   - 同名覆盖保留原 id，不会产生重复文件。
4. **收编**：`strays` 非空时，先 `quillbox_adopt {dry_run: true}` 把清单给用户看，再 `quillbox_adopt`。
5. **清理**：先 `quillbox_gc_preview` 看将被移入回收站的文件与跳过原因（被引用的默认跳过）；需要执行时用 `quillbox_propose {kind:"gc"}`（或 `adopt_all` / `trash_purge` / `cache_clean`）登记提案并附预演，**由人执行 `qb approve <id>`**。
   - **真正删除必须由用户执行 `qb gc --yes` 或在桌面端确认**——不要替用户做破坏性清理。
   - 需要连同被引用文件一起清理时才用 `--force`，且先征得用户同意。
6. **收尾**：先跑 `quillbox_preflight`（或 `qb preflight`）——`ok=false` 时如实汇报残留问题并尽量修到通过；然后汇报变了什么（新增 / 收编 / 过期各几个），引用带上 `rel_path` 与行号出处。

## 硬约束（不要绕过）

- **不要在项目根目录创建 md 或脚本**；写受管目录（`.quillbox/docs` / `scripts` / `cache`）。
- **不要直接 `rm` `.quillbox/` 里的文件**，也不要自行执行 `qb gc --yes`：删除一律经回收站，并且要用户确认。
- 不要手写 `qb_id / qb_created / qb_updated / qb_hash / qb_ttl_days`（由 Quillbox 维护）；手写的 `qb_kind / qb_status / qb_task / qb_tags` 会被保留。
- 不要修改 `AGENTS.md` 里 `<!-- quillbox:begin -->` 与 `<!-- quillbox:end -->` 之间的块。
- 查不到就说查不到；**不要把 `found: false` 说成「没搜到但我知道」**，也不要编造引用。
- **不要尝试替用户批准提案**：MCP 没有 approve 工具；批准只能由人完成（`qb approve` / 桌面端）。
- 某个工具返回 `isError: true` 时，把错误原文告诉用户，不要假装成功。

## 数据长什么样

- 受管目录：`.quillbox/{docs,scripts,archive,trash,cache}` + `.quillbox/index/`（Tantivy 索引缓存，可 `qb reindex` 重建）。
- 身份写在文件自身：md 用 frontmatter 的 `qb_*` 键；脚本用首行注释 `# qb-meta: {json}`。
- 检索按标题分块：命中带 `heading_path`（`一级 > 二级`）与 1-based 行区间 `line_start..=line_end`。
- 引用图谱：A 正文提到 B 的文件名/路径即记一条 `A → B`，桌面端「总览」页可视化。
