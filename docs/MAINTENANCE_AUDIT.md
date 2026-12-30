# Quillbox 设计与功能检查记录（2026-12-30）

> 按「检查 qb 内设计与功能是否有缺漏和问题」执行的一次维护审计。检查范围：仓库结构、README 与文档一致性、`.gitignore`、许可证、可发布性、Backlog 待办、实际调用 qb release 二进制与三场景案例。

## 1. 本次发现与已修复

| # | 级别 | 问题 | 处理 |
| ---: | --- | --- | --- |
| 1 | 高 | 仓库无 `LICENSE` 文件，但 `Cargo.toml` 声明 `license = "MIT"` | 新增 MIT `LICENSE`（Copyright 2026 Quillbox Contributors） |
| 2 | 高 | `<local-quillbox>` 未初始化 Git 仓库；`showcase/` 为指向 `<local-showcase>` 的目录联接（含 3 个场景与测试产物），若直接 `git add` 会把外部工程整体纳入仓库 | `.gitignore` 增加 `/showcase/`、`.qoder-credits/`、`artifacts/`、`dist/`、`*.zip`；把 `showcase/EVALUATION.md` 复制为受控文档 `docs/CASES.md`，README 改链 `docs/CASES.md`，案例数据保留在文档中可独立阅读 |
| 3 | 中 | `.gitignore` 仅忽略 `.quillbox/quillbox.db`，未忽略新的可重建索引目录 `.quillbox/index/`、WAL/SHM 文件及演示临时目录 | 补充 `.quillbox/index/`、`.quillbox/cache/`、`.quillbox/trash/`、`*.db-wal`、`*.db-shm` |
| 4 | 中 | README 原「真实场景验证」段落链接到外部联接路径 `showcase/EVALUATION.md`，克隆仓库后链接失效 | README 重写：徽章、目录、架构图、核心特性、三场景实测、调研过程（脱敏）、测试基线、文档索引、已知缺口；案例链接改为 `docs/CASES.md` |
| 5 | 低 | `.qoder-credits/` 为本机工具生成目录（含 report.json 与 canvas.tsx），不应入库 | 加入 `.gitignore` |
| 6 | 低 | 未记录维护审计与 GitHub 推送前置条件 | 新增本文件；GitHub 推送说明见 §3 |

## 2. 检查结论：未发现功能性缺陷（真实调用验证）

- `qb.exe --version` → `qb 0.1.0`；`qb status --path <local-showcase>\03-high-school --json` 正常返回 `guard` 结构（docs 108 文件、0 游离产物、一切正常）。
- `qb preflight --path <local-showcase>\03-high-school --json` → `ok=true, strays=0, errors=0, warns=0`。
- 文档与实现一致性：README 所列 18 个 MCP 工具与 `crates/quillbox-mcp` 一致；存储引擎说明（`.quillbox/index/` Tantivy，旧 `quillbox.db` 不再使用）与 `docs/STORAGE_ENGINE.md`、`docs/CASES.md §8` 一致；`quillbox_approve` 不存在（正向安全设计）。
- `docs/BACKLOG.md` 中 A–H 已全部 DONE，仅余两条明确登记于 `showcase/EVALUATION.md §6` 的 TODO：
  - **I4**：`confidence.low` 区分度、chunk 含 frontmatter 挤占 context 预算、抽取对含 token 字样治理文档的误跳——属检索质量优化项，非阻塞缺陷；
  - **I5**：80 线程引擎 P95 目标 200ms（Tantivy 单引擎最新实测 185ms@1020 QPS，已基本达成；旧 FTS5 为 483ms）——属性能深化项。
- 代码内未发现 `TODO / FIXME / unimplemented!` 残留（`grep -rn` 为空）。

## 3. GitHub 上传状态（如实记录）

- 本次已在 `<local-quillbox>` 执行 `git init` 并创建首个本地提交（见提交记录），远程 `origin` **未配置**。
- 本机**没有可用的 GitHub 凭据**：`gh` CLI 不存在（配置的 helper 路径 `…\AppData\Local\gh-cli\bin\gh.exe` 目录缺失）、无 `~/.git-credentials`、无 `GH_TOKEN/GITHUB_TOKEN` 环境变量、Windows 凭据管理器无 github 条目；`git credential fill` 返回无法读取用户名。
- 因此无法代为创建远端仓库或执行 `git push`。在有凭据的环境可执行：
  ```bash
  cd <local-quillbox>
  git remote add origin https://github.com/<your-account>/<repo>.git
  git push -u origin main
  ```
  推送前请确认不要包含 `showcase/`（已 `.gitignore`）、`.qoder-credits/`、`.quillbox/index/`、模型/压缩包等大文件。

## 4. 后续建议

1. 增加 GitHub Actions CI：`cargo test -p quillbox-core -p quillbox-mcp` + `ui build/test`（需处理 MSVC/Tauri Linux 依赖）；
2. 完成 BACKLOG 的 I4/I5 并补充检索质量回归基线；
3. 为 `showcase/` 三场景提供脱敏后的精选快照（而非外部联接）作为 `examples/`。
