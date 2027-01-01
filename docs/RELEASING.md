# Quillbox 发布说明

> 构建、打包、文件关联与发布前检查。所有命令在仓库根目录或注明的子目录执行。

## 1. 前置条件

| 依赖 | 说明 |
| --- | --- |
| Rust（stable，edition 2021） | 本机验证版本 1.95 |
| MSVC 链接器 | Windows 需要 VS BuildTools；**本机 BuildTools 未在 VS Installer 注册**，用 `scripts/cargo-msvc.bat` 包装调用 cargo 即可（它会先跑 `vcvars64.bat`） |
| Node.js ≥ 20 | 构建前端 `ui/` |
| cargo 镜像 | 仓库自带 `.cargo/config.toml`（sprintf sparse 镜像 rsproxy），国内网络直接可用 |
| tauri-cli（仅安装包需要） | `npm i -D @tauri-apps/cli` 或 `cargo install tauri-cli`；首次打包会下载 NSIS 工具链 |

> 磁盘提示：`CARGO_TARGET_DIR` 可指向已有缓存目录（如 `<cargo-target>`）复用编译产物；release 构建会新增约 1–2 GB。

## 2. 构建步骤

### 2.1 前端

```bash
cd ui
npm ci
npm run build          # 产出 ui/dist，会被桌面端内嵌
```

### 2.2 CLI 与 MCP（release）

```bash
cargo build --release -p quillbox-cli -p quillbox-mcp
# 产物：target/release/qb.exe、target/release/quillbox-mcp.exe
```

Windows + 本机环境：

```bat
cmd /c "scripts\cargo-msvc.bat build --release -p quillbox-cli -p quillbox-mcp"
```

### 2.3 桌面端可执行文件（release，内嵌前端）

```bash
cargo build --release -p quillbox --features tauri/custom-protocol
# 产物：target/release/quillbox.exe（单文件，前端资源已内嵌）
```

`tauri/custom-protocol` 让 `generate_context!` 把 `ui/dist` 打进二进制；不加则是 dev 模式（从 `devUrl` 加载，需要 vite dev server）。

### 2.4 安装包（NSIS，可选）

```bash
npx @tauri-apps/cli build
# 读取 src-tauri/tauri.conf.json 的 bundle 配置 → target/release/bundle/nsis/Quillbox_<version>_x64-setup.exe
```

- `bundle.targets = ["nsis"]`、`windows.nsis.installMode = "currentUser"`（按当前用户安装，无需管理员）
- 已配置 `.qbpkg` 文件关联（`fileAssociations`），安装后双击知识包即可导入并打开
- 网络受限下载不到 NSIS 时：`npx @tauri-apps/cli build --no-bundle` 只产出 exe；或换可联网环境打包

## 3. 产物清单

| 产物 | 路径 | 体积（实测） | 用途 |
| --- | --- | --- | --- |
| 桌面端 | `target/release/quillbox.exe` | 9.5 MB（debug 19.6 MB） | 查看器 / 编辑器 / 总览 / 托盘常驻；内嵌前端 |
| CLI | `target/release/qb.exe` | 2.9 MB（debug 6.5 MB） | Agent 与脚本（`--json`） |
| MCP 服务器 | `target/release/quillbox-mcp.exe` | 约 3–6 MB | stdio JSON-RPC，供智能体接入（三档 profile：readonly 8 / core 18 / full 22 工具） |
| 安装包 | `target/release/bundle/nsis/Quillbox_*_x64-setup.exe` | 可选分发形态 |
| 知识包 | 任意 `.qbpkg`（`qb export` 产出） | 跨项目 / 交接分享 |

实测构建耗时（本机、含 LTO）：CLI + MCP release ≈ 33 s；桌面端 release ≈ 2 min 07 s。release 冒烟：`qb status`、MCP `tools/list`（18 个）、`quillbox.exe <演示项目>` 启动渲染均通过。

## 4. 文件关联与命令行行为（桌面端）

| 传入参数 | 行为 |
| --- | --- |
| `quillbox.exe <项目目录>` | 打开该项目（向上查找 `.quillbox`） |
| `quillbox.exe <受管文件>`（如 `.quillbox/docs/x.md`） | 打开文件所属项目并定位到该文档查看器 |
| `quillbox.exe <知识包.qbpkg>` | 导入到跨项目全局库（`~/.quillbox/global`，可用 `QB_GLOBAL_HOME` 覆盖；同名同内容跳过）并打开全局库 |

- **单实例**：已有窗口在运行时，再次启动只把上述参数转发给已有窗口（切换项目 / 打开文档 / 导入知识包）并唤起窗口，新进程退出。
- 常驻托盘：关主窗口收起；托盘菜单显示磁盘守卫摘要；左键或全局快捷键（`Ctrl+Shift+Space` → `Ctrl+Alt+Q` → `Alt+Shift+Q`）唤回；托盘菜单「退出」才退出。

## 5. 发布前检查

1. `bash scripts/test-all.sh` 全绿（核心单测 + 集成 + MCP + CLI 冒烟 + 前端构建）。
2. release 产物冒烟：运行 `target/release/quillbox.exe <演示项目>`，窗口出现、列表/查看器可用；`target/release/qb.exe status --path <演示项目>` 正常。
3. 版本号同步：根 `Cargo.toml` 的 `workspace.package.version`、`src-tauri/tauri.conf.json` 的 `version`、`ui/package.json`。
4. 图标：`src-tauri/icons/icon.ico`、`icon.png`。
5. 文档：README / docs/ARCHITECTURE / DETAILED_DESIGN / TESTING 与本次变更一致。

## 6. 常见问题

| 现象 | 处理 |
| --- | --- |
| `link.exe` 找不到 / 链接到 Git 的 link | 用 `scripts/cargo-msvc.bat` 包装调用 cargo（vswhere 找不到 BuildTools 是本机已知问题，根治需修复 VS 安装注册） |
| crates.io 下载超时 | 仓库自带 `.cargo/config.toml` 已配镜像；仍失败时检查网络 |
| `tauri build` 卡在下载 NSIS | 换可联网环境打包，或 `--no-bundle` 只出 exe |
| 重复启动出现两个进程 | 单实例插件应保证只有一个进程；若出现两个，检查是否绕过了 exe 而直接运行了别的构建产物 |
| target 目录占用大 | 复用 `CARGO_TARGET_DIR`；必要时 `cargo clean -p quillbox` 清理单包产物 |
