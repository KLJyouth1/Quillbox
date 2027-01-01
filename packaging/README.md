# MCP 分发与目录上架手册（Quillbox）

本目录与根目录的分发资产面向 MCP Bundle（`.mcpb`）、官方 MCP Registry、Glama、Cline、Cursor 等生态入口。

**核心原则：真实构建、真实哈希、不伪造任何元数据。** 本仓库绝不手工编写或猜测 SHA-256、star 数或下载量；所有占位字段都有显眼的占位标记。

> 核实状态说明：下文标注「文档约定 / 调研记录」的渠道规则整理自官方文档约定与截至 **2027-01-01** 前的生态调研事实。凡是标注「待实测」的项目，表示尚未在本环境完成线上闭环（claim、审核、上架、抓取），不要把它当成已上线成果写进 README 宣传。

## 1. 相关文件与仓库信息对照

- 包构建脚本：`scripts/build-mcpb.ps1`（纯 ASCII PowerShell，兼容 Windows PowerShell 5.1，不受脚本编码/BOM 问题影响）。
- 模板文件：`packaging/server.template.json`（仅供人阅读和手改核对，**`fileSha256` 是占位串 `FILL_BY_RUNNING_scripts/build-mcpb.ps1`，严禁直接用于发布**）。
- 发布产物（运行脚本后生成，不入库提交）：`dist/mcpb/quillbox-<version>.mcpb` 与 `dist/mcpb/server.json`。
- 官方 Registry 命名空间：`io.github.KLJyouth1/quillbox`（前缀 `io.github.KLJyouth1` 绑定 GitHub 账号 `KLJyouth1`）。
- 仓库地址：`https://github.com/KLJyouth1/Quillbox`；许可证：`MIT`；版本来源：根 `Cargo.toml` workspace version（当前 `0.1.0`）。
- MCP 二进制名：`quillbox-mcp`（Windows 产物 `quillbox-mcp.exe`）。
- 桌面端标识（仅作区分，不用于 Registry namespace）：`src-tauri/tauri.conf.json` 中 `productName` 为 `Quillbox`，bundle `identifier` 为 `dev.quillbox.app`。

## 2. 使用 `scripts/build-mcpb.ps1` 生成 `.mcpb` 与真实 `server.json`

### 2.1 参数与二进制查找顺序

| 参数 | 默认值 | 说明 |
| --- | --- | --- |
| `-BinaryPath` | 空（自动定位） | 直接指定已编译的 `quillbox-mcp.exe` 路径。指定了但文件不存在时，脚本报错并以退出码 `1` 结束，绝不伪造 exe。 |
| `-Version` | `0.1.0` | 写入 `manifest.json` 和 `server.json` 的版本号，同时决定文件名和 Release URL。 |
| `-OutDir` | `dist/mcpb` | 输出目录（相对路径按仓库根解析，绝对路径原样使用）。 |
| `-SkipBuild` | 关闭（即默认会尝试构建） | 加上后不执行 `cargo build`；找不到本地二进制直接报错退出。 |

不指定 `-BinaryPath` 时的查找与构建逻辑：

1. 若设置了环境变量 `CARGO_TARGET_DIR`，查找 `<CARGO_TARGET_DIR>/release/quillbox-mcp.exe`（相对路径按仓库根拼接）；否则查找 `<仓库根>/target/release/quillbox-mcp.exe`。
2. 若文件不存在且未加 `-SkipBuild`：在仓库根执行 `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/cargo-msvc.ps1 build -p quillbox-mcp --release --offline`（该脚本不存在时回退为 `cargo build -p quillbox-mcp --release --offline`）。
3. 构建后仍找不到真实二进制文件 → 输出错误信息并 `exit 1`。

### 2.2 打包格式与自检内容

`.mcpb` 本质是 ZIP 归档，规范要求 zip **根目录直接包含 `manifest.json`**。Windows PowerShell 5.1 的 `Compress-Archive` 只接受以 `.zip` 结尾的目标文件名，因此脚本采用「先压成临时 `.zip` → 用 `Move-Item -Force` 改名为 `.mcpb` → 计算真实 SHA-256 → 删除临时 `stage-<pid>` 目录」的方式打包。

每次运行会在 staging 内生成两个文件，并在输出目录生成一个文件：`manifest.json`（MCPB `manifest_version: "0.3"`，`entry_point` 为 `quillbox-mcp.exe`，`mcp_config` 使用字面量 `${__dirname}` 与 `${workspaceFolder}`，含全部 18 个 `core` 工具的 `tools` 列表）、打包内 `README.md` 和输出目录下的 `server.json`。

运行命令示例（任选其一）：

```powershell
# 正式构建（默认输出 dist/mcpb）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-mcpb.ps1 -Version 0.1.0
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-mcpb.ps1 -BinaryPath "E:\cargo-target\release\quillbox-mcp.exe" -OutDir "$env:TEMP\qb-mcpb-check"
```

打包后建议自行校验（PowerShell 5.1 自带压缩 API 读取 zip 根条目）：

```powershell
Add-Type -AssemblyName System.IO.Compression.FileSystem
$mcpb = "dist/mcpb/quillbox-0.1.0.mcpb"
$z = [System.IO.Compression.ZipFile]::OpenRead((Resolve-Path $mcpb).Path)
$z.Entries | ForEach-Object { $_.FullName }
$z.Dispose()
(Get-FileHash -Algorithm SHA256 $mcpb).Hash.ToLowerInvariant()
```

**本机实测记录**：在本机发现预编译二进制 `E:\cargo-target\release\quillbox-mcp.exe`（6,123,520 字节，版本输出 `quillbox-mcp 0.1.0`）后，已实际运行 `scripts/build-mcpb.ps1 -BinaryPath <真实二进制> -OutDir $env:TEMP/qb-mcpb-test` 测试通过：
- zip 根目录条目精确为 `manifest.json`、`quillbox-mcp.exe`、`README.md`（二进制与原始 exe 的 SHA-256 逐字节一致，未在仓库留下测试产物）；
- `manifest.json` 含 18 个 `core` 工具且名称与顺序完全匹配，`command`/`args` 保留 `${__dirname}` 与 `${workspaceFolder}` 字面量；
- `server.json` 为无 BOM UTF-8，`json.loads` 通过，`description` 长度 **83** 字符（≤ 100），`fileSha256` 与实际 `.mcpb` 文件的 SHA-256 一致；
- 负样本测试（传入不存在的 `-BinaryPath`）确认退出码为 `1` 且不产生假 exe。
- 注意：该实测使用的是本机已有的构建产物；**对外发布前请基于打 tag 后的干净源码重新构建二进制再打包**，不要用本机旧缓存或未经核对的二进制发版。

## 3. 官方 MCP Registry（`mcp-publisher`）上架流程

核实状态：官方 Registry 的 `mcp-publisher` 工作流、GitHub 命名空间所有权证明机制、版本不可变约束属于**官方文档约定**；具体子命令参数以你下载到的 `mcp-publisher` 当期 `--help` 输出为准。

### 3.1 `mcpb` 路线 vs 官方 `cargo` 路线

- **`mcpb` 路线（本仓首发默认推荐）**：用户在 MCP 客户端里直接运行预编译二进制，**无需安装 Rust 工具链，也不依赖 crates.io**。Registry 端通过 `server.json` 中的 `packages[].identifier`（Release 资产 URL）与 `packages[].fileSha256`（SHA-256）拉取并校验归档完整性。因此包条目中的 `registryType` 字段值为 `"mcpb"`，`transport` 为 `{"type": "stdio"}`。
- **`cargo` 路线（未来可选）**：若使用 crates.io 包作为分发载体，除了要先把 crate 发布到 crates.io 外，官方 Registry 要求在该包 **crates.io 页面可见的 README 正文里** 包含可见文本 `mcp-name: io.github.KLJyouth1/quillbox` 以证明 crate 与服务器归属关系（不是只放在 Cargo.toml 注释或隐藏元数据里）。当前仓库现状：`crates/quillbox-mcp/Cargo.toml` 依赖 path 依赖 `quillbox-core` 且未配置独立发布 README，因此现阶段不走 `cargo` 路线更稳妥；未来若切 `cargo`，需先整理 workspace 发布顺序、补 README 可见文本 `mcp-name: io.github.KLJyouth1/quillbox` 并将 `registryType` 改为 `"cargo"`。

### 3.2 严格发布顺序（首发 `v0.1.0` 示例）

1. **核对源码与版本**：在干净 checkout（打 tag 后）上确认 `Cargo.toml` workspace version 为 `0.1.0`，`quillbox-mcp --version` 输出 `quillbox-mcp 0.1.0`。
2. **运行打包脚本**：`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-mcpb.ps1 -Version 0.1.0`。产物位于 `dist/mcpb/quillbox-0.1.0.mcpb` 和 `dist/mcpb/server.json`。
3. **发布前人工核对 `server.json` 四要素**（Registry 版本一旦发布**不可原地覆盖修改**）：
   - `name` = `"io.github.KLJyouth1/quillbox"`；
   - `version` = `"0.1.0"`（与 Release tag `v0.1.0` 对应）；
   - `description` = `"Local-first MCP knowledge base and document inbox with human-in-the-loop governance"`（长度 83 字符，符合 Registry ≤ 100 字符限制；若有改动请重新数字符数）；
   - `packages[0].identifier` = `"https://github.com/KLJyouth1/Quillbox/releases/download/v0.1.0/quillbox-0.1.0.mcpb"`，且 `fileSha256` 等于你刚打包出来的 `.mcpb` 文件的 SHA-256（`packaging/server.template.json` 只是模板，不要拿它发）。
4. **先上传 Release 资产**：在 `KLJyouth1/Quillbox` 创建 GitHub Release `v0.1.0` 并将 `dist/mcpb/quillbox-0.1.0.mcpb` 作为 Release asset 上传，把 Release 设为公开可访问（draft 或 private 会导致 Registry 服务器拉取不到文件而校验失败）。
5. **上传后冻结资产**：上传完成后不要重打包替换同一个 `.mcpb` 文件——文件字节一变 SHA-256 就会变，已上传哈希立刻失效。如果确实改了二进制，必须递增版本号并生成新的 Release 与新 `server.json`。
6. **登录并发布到官方 Registry**：
   - 从官方 `modelcontextprotocol/registry` 仓库获取 `mcp-publisher` 二进制；
   - 执行 `mcp-publisher login github`，按提示完成 GitHub OAuth 授权（证明你拥有 `KLJyouth1` 账号，因而有权发布 `io.github.KLJyouth1/*` 命名空间）；
   - 进入 `server.json` 所在目录执行发布（默认读取当前目录 `server.json`；参数支持情况以 `mcp-publisher --help` 为准）：
     ```powershell
     Push-Location dist/mcpb
     mcp-publisher publish
     Pop-Location
     ```
7. **发布后验证与不可变性提醒**：用 Registry 公共 API 或 `mcp-publisher` 的查询功能确认 `io.github.KLJyouth1/quillbox` 已出现。若首发后发现描述或元数据有误：**不能原地修改同一 `version`**，只能递增 `version`（如 `0.1.1`）走完整流程发新版本；已发布条目按 Registry 支持的弃用（deprecate）/标记机制处理。

## 4. 各生态目录上架策略与准备状态（截至 2027-01-01 调研记录）

| 渠道 | 机制与关键要求（基于调研记录/文档约定） | 本仓当前准备 | 核实状态与行动结论 |
| --- | --- | --- | --- |
| **官方 MCP Registry** | `mcp-publisher` + GitHub 登录证明 `io.github.KLJyouth1/*` 归属；`mcpb` 免 Rust 工具链，走 `identifier` + `fileSha256` 校验；版本不可变 | `scripts/build-mcpb.ps1`、模板 `packaging/server.template.json` | 工具链与模板已就绪并通过本地实测；线上 `mcp-publisher publish` 待发 Release 后执行 |
| **Glama** | 自动索引 GitHub 仓库 → 维护者 `claim`（认领）→ 计算 TDQS（Tool Description Quality Score，工具描述质量分）。根目录放 `glama.json` 声明 `maintainers` | 根目录 `glama.json`（maintainer `KLJyouth1`）已就绪 | 机制为调研记录；claim 与 TDQS 实测分需线上认领后查看。当前 `lib.rs` 18 个核心工具均带 `annotations`（`readOnlyHint` 等），后续维护工具描述务必保持**何时用 / 何时不要用 / 输出形状**三要素清晰，以支撑 TDQS |
| **PulseMCP** | 2026-09 后改走 `/.well-known/ai-catalog.json` 目录发现机制；本地 stdio 型 MCP 在该机制下的收录与展示方式尚不完全明确 | 暂无专属配置（不强造未经证实的 schema） | **待实测**：本地 stdio 支持度需实测官方目录说明后再接入，首发不阻塞 |
| **Cline** | 需要根目录 `llms-install.md`（供 AI Agent 自动安装）+ **400×400 PNG** logo + 在 Cline GitHub 仓库提交上架 issue；低星新项目可能被延后处理 | 根目录 `llms-install.md` + `assets/logo-400.png`（400×400）已就绪 | 文件格式已备好；需提 GitHub issue 等待人工审核。新项目早期 star 较少属预期，先积累真实用户再跟催 |
| **cursor.directory** | 爬虫发现依赖仓库根目录的 `.mcp.json` | 根目录 `.mcp.json` 已就绪（`command: "quillbox-mcp"`，`args: ["--path", ".", "--profile", "core"]`） | 有效 JSON。注意该文件假设 `quillbox-mcp` 在 `PATH` 中或客户端工作目录为项目根；否则用户需按 `llms-install.md` 把 `command` 换成绝对路径 |
| **mcp.so** | 免费收录之外提供付费徽章/曝光（调研价格 **$69 / $99**） | 不购买、不预置徽章 | **后置决策**：付费徽章只影响曝光不影响产品本身；等真实用户与星标积累后再评估是否值得投入，首发阶段一分钱不花 |
| **Smithery** | 据调研记录：**2026-10-31 关闭 proxy / CLI 路径且账号体系暂停** | 无任何 Smithery 配置文件或命令 | **不投入**：暂停一切 Smithery 接入与上架投入；仓库所有安装文档均**不写 Smithery 安装命令**。未来若官方全面恢复再重评 |
| **Product Hunt** | 属于「放大已有势能」的平台而非冷启动渠道；反刷票规则严格 | 仅在真实用户与案例素材成熟后准备发布物料 | **暂缓**：待有真实外部用户后再作为放大动作；提前准备示例知识库/演示项目与真实数据截图；**严禁索票、买票、互投群或提供任何激励换票** |

## 5. 关于根目录 `.mcp.json` 与 `llms-install.md` 的配合

- 根目录 `.mcp.json` 面向「已经把 `quillbox-mcp.exe` 放进 PATH」或希望直接运行的客户端（满足 cursor.directory 抓取要求），其内容是 `"command": "quillbox-mcp", "args": ["--path", ".", "--profile", "core"]`。
- 如果客户端启动 MCP 进程时不把项目根作为工作目录，或者 `quillbox-mcp` 未加入 `PATH`，用户和 AI Agent 应按根目录 **`llms-install.md`** 的指引：下载 Release 二进制到固定绝对路径（如 `%LOCALAPPDATA%\Quillbox\bin\quillbox-mcp.exe`），把 `command` 替换为绝对路径，并把 `--path` 指向目标项目的绝对路径。
