# Quillbox 安装与 MCP 接入指南（面向 AI Agent）

本文供 AI Agent（Cline、Claude Code、Cursor 等）自动安装和配置 Quillbox 的 MCP 服务，也可供人类用户直接复制使用。所有步骤均可非交互执行，不依赖外部数据库、向量库或云 API 密钥。

- 仓库地址：https://github.com/KLJyouth1/Quillbox（MIT License）
- MCP 二进制名：`quillbox-mcp`（Windows 文件名 `quillbox-mcp.exe`）
- 官方 MCP Registry 标识：`io.github.KLJyouth1/quillbox`
- 安全边界：写操作只落在目标项目的 `.quillbox/` 受管目录内。提案批准只能由人类执行（CLI `qb approve <id>` 或桌面端），**MCP 工具列表里永远没有 `quillbox_approve`**。

## 0. 前置条件与路径约定

1. **目标项目目录**：一个已用 `qb init` 初始化过（或含有 `.quillbox/` 目录）的项目根目录。如果项目还没初始化且你能运行 `qb` CLI，先执行：
   ```powershell
   qb init --path "<项目绝对路径>"
   ```
2. **二进制路径**：下文配置示例统一用 `"C:/Users/yourname/AppData/Local/Quillbox/bin/quillbox-mcp.exe"` 作占位，请替换为你的真实二进制绝对路径（正斜杠 `/` 在 Windows JSON 中合法且无需转义，也可以用双反斜杠 `\\`）。
3. **`--path` 与工作目录（CWD）的关系**：
   - 推荐显式传 `"args": ["--path", "<项目绝对路径>", "--profile", "core"]`。
   - `quillbox-mcp` 也兼容位置参数路径（如 `quillbox-mcp <项目目录>`）以及环境变量配置 profile（见第 4 节）。
   - **为什么不用 `"."` 当默认值最保险**：若写 `"args": ["--path", "."]` 或完全省略 `--path`，服务会从**它自身进程启动时的工作目录（CWD）**开始向上查找 `.quillbox`。有的客户端把 CWD 设为项目根，有的设成客户端自己的安装目录，导致连不上目标项目。
   - 只有在确认客户端以目标项目根作为 CWD 启动 MCP 进程时，才可以省略 `--path` 或写 `"--path", "."`；其他情况一律写绝对路径。

## 1. 路径 A（最快，零 Rust 工具链）：下载预编译 Release 二进制

### A1. 直接下载 `quillbox-mcp.exe` 并安装到稳定目录

适用场景：对应 GitHub Release 页面直接提供了 `quillbox-mcp.exe` 资产（下例以 `v0.1.0` 为例，可按需把 URL 中的版本号换成最新版本）。

```powershell
$binDir = Join-Path $env:LOCALAPPDATA "Quillbox\bin"
$exe = Join-Path $binDir "quillbox-mcp.exe"
New-Item -ItemType Directory -Force -Path $binDir | Out-Null
Invoke-WebRequest -Uri "https://github.com/KLJyouth1/Quillbox/releases/download/v0.1.0/quillbox-mcp.exe" -OutFile $exe
& $exe --version
if ($LASTEXITCODE -ne 0) { throw "quillbox-mcp --version failed with exit code $LASTEXITCODE" }
```

`--version` 退出码为 `0` 且输出形如 `quillbox-mcp 0.1.0` 即成功。之后二进制路径固定为 `%LOCALAPPDATA%\Quillbox\bin\quillbox-mcp.exe`。

### A2. 若 Release 提供的是 `.mcpb` 包：直接从中提取二进制

`.mcpb` 本质是一个 zip 归档（zip 根目录下就有 `quillbox-mcp.exe`），不需要改名也能用 .NET 直接解出：

```powershell
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$binDir = Join-Path $env:LOCALAPPDATA "Quillbox\bin"
$dst = Join-Path $binDir "quillbox-mcp.exe"
$mcpbFile = Join-Path $env:USERPROFILE "Downloads/quillbox-0.1.0.mcpb"
New-Item -ItemType Directory -Force -Path $binDir | Out-Null

$zip = [System.IO.Compression.ZipFile]::OpenRead($mcpbFile)
try {
    $entry = $zip.GetEntry("quillbox-mcp.exe")
    if ($null -eq $entry) { throw "quillbox-mcp.exe missing inside .mcpb" }
    [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $dst, $true)
} finally {
    $zip.Dispose()
}
& $dst --version
if ($LASTEXITCODE -ne 0) { throw "quillbox-mcp --version failed" }
```

把 `$mcpbFile` 改成你实际下载到的 `.mcpb` 文件路径即可。

## 2. 路径 B（无预编译二进制时）：从源码在 Windows 上构建

前置环境：Rust stable MSVC 工具链（`rustup default stable-x86_64-pc-windows-msvc`）、Visual Studio 2022 Build Tools（含 C++ 桌面开发工作负载）和 Windows SDK。

克隆仓库并进入根目录：

```powershell
git clone https://github.com/KLJyouth1/Quillbox.git
Set-Location Quillbox
```

以下构建命令在仓库根目录执行：

```powershell
# 常规构建（前提：link.exe 已在 PATH，例如已加载 VsDevCmd 环境）
cargo build -p quillbox-mcp --release

# 若当前终端找不到 link.exe / MSVC 库目录，用仓库自带的 MSVC 环境包装脚本：
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/cargo-msvc.ps1 build -p quillbox-mcp --release
```

产物位置：
- 未设置 `CARGO_TARGET_DIR` 时：`<仓库目录>/target/release/quillbox-mcp.exe`；
- 设置了 `CARGO_TARGET_DIR` 时：`%CARGO_TARGET_DIR%\release\quillbox-mcp.exe`。

验证：`& "<构建产物绝对路径>" --version`，退出码为 `0` 即可。仓库根 `.cargo/config.toml` 已配置 rsproxy 镜像与较长的 HTTP 超时，不需要手工改镜像。

## 3. 各 MCP 客户端可直接复制的配置片段

以下示例里的 `"command"` 路径都要换成你实际的二进制绝对路径；`"<项目绝对路径>"` 换成目标项目绝对路径（例如 `"E:/work/demo"`）。

### 3.1 Claude Code

**方式一（推荐）：项目级 `.mcp.json`**

放在目标项目根目录的 `.mcp.json`（仓库根自带的 `.mcp.json` 使用的是 `"command": "quillbox-mcp"`，假设二进制已在 `PATH` 上；若不在 PATH，请替换为绝对路径）：

```json
{
  "mcpServers": {
    "quillbox": {
      "command": "C:/Users/yourname/AppData/Local/Quillbox/bin/quillbox-mcp.exe",
      "args": ["--path", "<项目路径>", "--profile", "readonly"]
    }
  }
}
```

请把 `<项目路径>` 替换为真实项目目录绝对路径（下面各 JSON 块同理）。

**方式二：`claude mcp add` 命令**

在目标项目目录下执行（`--` 将后面的参数交给 MCP 命令）：

```powershell
claude mcp add --scope project quillbox -- "C:/Users/yourname/AppData/Local/Quillbox/bin/quillbox-mcp.exe" --path "E:/path/to/project" --profile readonly
```


### 3.2 Cursor（`.cursor/mcp.json`）

写入项目根目录 `.cursor/mcp.json`（或用户级 `~/.cursor/mcp.json`）：

```json
{
  "mcpServers": {
    "quillbox": {
      "command": "C:/Users/yourname/AppData/Local/Quillbox/bin/quillbox-mcp.exe",
      "args": ["--path", "<项目路径>", "--profile", "core"]
    }
  }
}
```

### 3.3 Cline（`cline_mcp_settings.json`）

在 Cline 的 `cline_mcp_settings.json` 中合并以下 `mcpServers` 项：

```json
{
  "mcpServers": {
    "quillbox": {
      "type": "stdio",
      "command": "C:/Users/yourname/AppData/Local/Quillbox/bin/quillbox-mcp.exe",
      "args": ["--path", "<项目路径>", "--profile", "readonly"],
      "env": {},
      "disabled": false,
      "autoApprove": [
        "quillbox_status",
        "quillbox_recall",
        "quillbox_read",
        "quillbox_context",
        "quillbox_list"
      ]
    }
  }
}
```

安全提示：`autoApprove` 中列出的 5 个工具（`quillbox_status`、`quillbox_recall`、`quillbox_read`、`quillbox_context`、`quillbox_list`）全部是真实存在的只读工具。**默认不要**把 `quillbox_write_doc`、`quillbox_adopt`、`quillbox_import`、`quillbox_propose` 加入 `autoApprove`。清理与破坏性操作只能靠提案，由人类在终端执行 `qb approve <id>` 或在桌面端批准。

## 4. Profile 与相关环境变量选择指南

命令行形式：`quillbox-mcp --path <项目目录> [--profile core|readonly|full]`。也可以在配置里用 `env` 传 `QUILLBOX_MCP_PROFILE`；**命令行 `--profile` 优先级高于环境变量 `QUILLBOX_MCP_PROFILE`**。

| Profile | 工具数量 | 适用场景 | 包含内容说明 |
| --- | --- | --- | --- |
| `readonly` | 8 | 日常检索、阅读与审阅，零写入风险，schema 占用最小 | `quillbox_status`、`quillbox_recall`、`quillbox_list`、`quillbox_read`、`quillbox_context`、`quillbox_lint`、`quillbox_reuse`、`quillbox_handoff` |
| `core`（默认） | 18 | 需要让 Agent 收容文档、收编游离产物、生成知识卡与登记提案 | 包含 `readonly` 的全部 8 个只读工具，外加 `quillbox_write_doc`、`quillbox_strays`、`quillbox_adopt`、`quillbox_guard`、`quillbox_import`、`quillbox_audit`、`quillbox_preflight`、`quillbox_propose`、`quillbox_proposals`、`quillbox_gc_preview` |
| `full` | 22 | 排障、Hook 沙箱试跑、磁盘账本与复核队列检查 | 18 个 `core` 工具 + `quillbox_doctor`、`quillbox_hook_test`、`quillbox_disk_ledger`、`quillbox_review_queue`（其中 doctor/disk/review 只读，`quillbox_hook_test` 仅在传入 `execute: true` 时才执行脚本） |

补充环境变量与诊断入口：
- `QUILLBOX_MCP_PROFILE`：取值 `core`、`readonly`、`full`，未传 `--profile` 时生效。用 `env` 写法示例：`"env": { "QUILLBOX_MCP_PROFILE": "readonly" }`。
- `QUILLBOX_MCP_MAX_RETURN_TOKENS`：默认 `8000`。当单次工具返回超过该阈值时，完整结果会被卸载写入项目内 `.quillbox/cache/mcp-out/`，上下文里只返回摘要、`full_ref` 文件路径与片段预览，避免撑爆上下文。
- Schema 体积自查（不启动 stdio 服务、打印完立即退出）：
  - `quillbox-mcp --schema-stats --profile core --json`
  - `qb mcp-schema --profile readonly --json`（需 `qb` 在 PATH）

## 5. 30 秒自检协议（AI Agent 零交互验证）

把下面这段 PowerShell 保存或直接粘贴运行，检查二进制是否能正常启动、完成 MCP 握手并返回预期数量的工具。脚本通过管道把三行 JSON-RPC 消息送入 stdin，**发送完毕后管道自动关闭 stdin（触发 EOF），进程会自行退出，绝不会挂起等待输入**。

```powershell
# selfcheck-begin
$Exe = "C:/Users/yourname/AppData/Local/Quillbox/bin/quillbox-mcp.exe"  # 改成实际二进制绝对路径
$Project = "E:/path/to/project"                                    # 改成已初始化的目标项目目录
$Profile = "core"                                                  # 可选 core / readonly / full
$ExpectedTools = 18                                                # readonly=8, core=18, full=22

if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) {
    throw "Binary not found: $Exe"
}
$verOut = & $Exe --version
if ($LASTEXITCODE -ne 0) { throw "--version failed with code $LASTEXITCODE" }

# core 是默认 profile；仅在非 core 时追加 --profile 参数
$mcpArgs = @("--path", $Project)
if ($Profile -ne "core") { $mcpArgs += @("--profile", $Profile) }

$rpc = @(
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"self-check","version":"1.0"}}}',
    '{"jsonrpc":"2.0","method":"notifications/initialized"}',
    '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
)

# 用 2>$null 丢弃 stderr 启动横幅，避免污染 stdout 的 JSON 行，也避免在 PS 5.1 中把 stderr 当成 NativeCommandError
$lines = $rpc | & $Exe @mcpArgs 2>$null
$msgs = @($lines | Where-Object { $_ -and $_.Trim().Length -gt 0 } | ForEach-Object { $_ | ConvertFrom-Json })

if ($msgs.Count -ne 2) { throw "Expected 2 JSON-RPC responses (initialize + tools/list), got $($msgs.Count)" }
if (-not $msgs[0].result -or $msgs[0].result.serverInfo.name -ne "quillbox") { throw "Bad initialize response: $($msgs[0])" }
$toolCount = $msgs[1].result.tools.Count
if ($toolCount -ne $ExpectedTools) { throw "Expected $ExpectedTools tools for profile $Profile, got $toolCount" }
Write-Output ("PASS profile={0} tools={1} version={2}" -f $Profile, $toolCount, $verOut)
# selfcheck-end
```

非交互不挂起要点（给编写自动化脚本的 Agent）：
1. **stdin 必须关闭**：不要用交互式键盘输入或直接打开管道后放着不关。像上面一样用数组管道把全部消息一次性送入，PowerShell 枚举完数组即关闭子进程 stdin，服务读到 EOF 后自然结束。
2. **stderr 不要混入 JSON 解析**：启动横幅写在 stderr。用 `2>$null` 或单独捕获 stderr；在 PS 5.1 中若全局设了 `$ErrorActionPreference = "Stop"`，把 stderr 重定向成流对象可能触发异常，运行上面代码段时不要额外套 `Stop`（或单独使用 `System.Diagnostics.Process` 重定向流读取）。
3. **预期响应行数**：`initialize`（id=1）回 1 行，`notifications/initialized` 没有 `id` 因此不回包，`tools/list`（id=2）回 1 行，总共 2 行 JSON。

### 5.1 当客户端不支持 MCP 时的 `qb` CLI 兜底

若宿主客户端不支持 MCP，可以让 Agent 通过 shell 调用 `qb` CLI 完成等价操作（`--path` 与 `--json` 都是全局参数，可放在子命令前后）：

```powershell
qb init --path "E:/path/to/project"
qb status --path "E:/path/to/project" --json
qb recall "缓存策略" --limit 6 --path "E:/path/to/project" --json
qb recall "缓存策略" --as-of 2026-03-01 --path "E:/path/to/project"
qb context "支付超时" --budget 1200 --path "E:/path/to/project"
qb ls --path "E:/path/to/project" --status active
qb reuse "端口检查" --path "E:/path/to/project"
qb lint --path "E:/path/to/project"
qb preflight --path "E:/path/to/project"   # 未通过时退出码 1
```

提案与人工审批闭环（安全约束与 MCP 一致）：

```powershell
qb scan --path "E:/path/to/project"
qb adopt --all --path "E:/path/to/project"   # 默认拦截疑似密钥；只有人类确认安全后才显式加 --allow-secret
qb card "缓存 TTL 结论" --file draft.md --supersedes "<旧卡id或文件名>" --path "E:/path/to/project"
qb propose gc --reason "清理超期报告预演" --path "E:/path/to/project"
qb approvals --all --path "E:/path/to/project"
qb handoff --days 7 --path "E:/path/to/project"
```

提案列表子命令是 `approvals`（可选 `--all` 查看全部状态）。批准只能由人类执行：`qb approve <id>`；拒绝使用 `qb reject <id> --reason "原因"`。清理类命令（`gc`、`trash-purge`、`cache-clean`）默认只做预演，真正执行必须显式加 `--yes`。此外还提供 `doctor`、`rules`、`disk`、`review-queue`、`verify`、`mcp-schema`、`eval`、`bench` 等治理与评估子命令，具体参数可用 `qb <子命令> --help` 查看。
