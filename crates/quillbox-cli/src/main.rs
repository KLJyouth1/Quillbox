//! `qb` —— Quillbox 命令行。
//!
//! 安全约定：破坏性命令（gc / trash-purge / cache-clean）默认只做预演，
//! 必须显式加 `--yes` 才真正执行。

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use quillbox_core::adopt;
use quillbox_core::audit;
use quillbox_core::bundle;
use quillbox_core::guard;
use quillbox_core::index::Filter;
use quillbox_core::lifecycle;
use quillbox_core::lint;
use quillbox_core::model::{Kind, Status};
use quillbox_core::project::{sanitize_filename, slugify};
use quillbox_core::scan;
use quillbox_core::trash;
use quillbox_core::{meta_io, Project};

mod cmds_ext;

#[derive(Parser)]
#[command(name = "qb", version, about = "Quillbox：收容 Agent 产出的文档与脚本")]
struct Cli {
    /// 以 JSON 输出，便于 Agent 解析
    #[arg(long, global = true)]
    json: bool,
    /// 项目路径（默认当前目录并向上查找）
    #[arg(long, global = true)]
    path: Option<PathBuf>,
    /// 针对跨项目全局库（默认 ~/.quillbox/global，可用 QB_GLOBAL_HOME 覆盖）
    #[arg(long, global = true)]
    global: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 初始化受管目录并向 AGENTS.md 注入约定
    Init,
    /// 项目概览：状态分布、游离产物、存储水位
    Status,
    /// 扫描散落在项目里的无主产物（只读）
    Scan,
    /// 把游离产物收编进受管目录
    Adopt {
        /// 要收编的文件（相对项目根）
        files: Vec<String>,
        /// 收编全部扫描结果
        #[arg(long)]
        all: bool,
        /// 人类显式放行含疑似凭据的游离文件（默认拦截留在原位）
        #[arg(long)]
        allow_secret: bool,
    },
    /// 列出受管文件
    Ls {
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        query: Option<String>,
        /// 只看已过期
        #[arg(long)]
        expired: bool,
    },
    /// 知识检索：按标题分块返回命中片段与出处；查不到返回 found=false
    Recall {
        /// 查询语句（中文按单字+二元组 AND 匹配）
        query: String,
        /// 最多返回多少块
        #[arg(long, default_value_t = 6)]
        limit: usize,
        /// 只看某个类型：doc | script | report | log
        #[arg(long)]
        kind: Option<String>,
        /// 双时态：只返回该时刻（YYYY-MM-DD 或 RFC3339 UTC）可见的内容
        #[arg(long)]
        as_of: Option<String>,
        /// 显示每条命中的分数分解（各路名次/贡献、RRF、时效、重要度、是否 OR 回退）
        #[arg(long)]
        explain: bool,
    },
    /// 新建/更新知识卡（L1 编译页）：把多篇证据文档的结论综合成一页
    Card {
        /// 卡片标题
        title: String,
        /// Markdown 正文（与 --file 二选一）
        #[arg(long, conflicts_with = "file")]
        body: Option<String>,
        /// 从文件读取正文（- 表示标准输入）
        #[arg(long, conflicts_with = "body")]
        file: Option<String>,
        /// 文件名（默认按标题生成）；已有同名卡则覆盖更新并保留 id
        #[arg(long)]
        name: Option<String>,
        /// 被本卡显式替代的旧卡（id / 相对路径 / 文件名）；旧卡只改状态，不改内容
        #[arg(long)]
        supersedes: Option<String>,
        /// 逗号分隔的标签
        #[arg(long)]
        tags: Option<String>,
        /// 产出任务说明
        #[arg(long)]
        task: Option<String>,
        /// 卡片状态：active（默认）| draft
        #[arg(long, default_value = "active")]
        status: String,
    },
    /// 把当前项目里的受管文件复制到跨项目全局库（新 id，内容原样）
    Promote {
        /// 文件 id / 相对路径 / 文件名 / 标题
        reference: String,
        /// 共享前脱敏：凭据 → [REDACTED]，邮箱/IP/手机 → 占位符（fail-closed）
        #[arg(long)]
        redact: bool,
    },
    /// 找可复用的脚本（项目内 + 跨项目全局库）；找不到再新建
    Reuse {
        /// 关键词（匹配脚本正文、标题、文件名、标签、任务）
        query: String,
        #[arg(long, default_value_t = 5)]
        limit: usize,
        /// 不查跨项目全局库
        #[arg(long)]
        no_global: bool,
    },
    /// 导出知识包（单文件 .qbpkg：zip 容器，含 manifest + 文件原件 + README 索引）
    Export {
        /// 输出文件路径（建议后缀 .qbpkg）
        out: PathBuf,
        /// 只导出某一类：card | doc | script | report | log
        #[arg(long)]
        kind: Option<String>,
        /// 只导出带某个标签的文件
        #[arg(long)]
        tag: Option<String>,
        /// 连 archived / superseded / stale 也一起导出
        #[arg(long)]
        all: bool,
        /// 导出后运行配置里的外部导出器（[[exporters]] name）
        #[arg(long)]
        exporter: Option<String>,
    },
    /// 生成审计 / 交接报告（Markdown；--json 为 JSON），可写文件或直接打印
    Audit {
        /// 统计最近多少天（0 = 全部）
        #[arg(long, default_value_t = 30)]
        days: i64,
        /// 把报告写到文件（.md 写 Markdown；--json 时写 JSON）；不传直接打印
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 导入知识包（.qbpkg）：把包内文件写回受管目录（同名已存在默认跳过）
    Import {
        /// 知识包路径
        bundle: PathBuf,
        /// 同名文件内容不同时覆盖（保留目标侧原 id）
        #[arg(long)]
        overwrite: bool,
        /// 只预演，不写任何文件
        #[arg(long)]
        dry_run: bool,
    },
    /// 在 token 预算内组装上下文包（Markdown，带出处；超预算降级为出处或丢弃并计数）
    Context {
        /// 查询语句
        query: String,
        /// token 预算（估算：中文每字 1、ASCII 每 4 字符 1）
        #[arg(long, default_value_t = 1200)]
        budget: usize,
        /// 最多考虑多少条命中
        #[arg(long, default_value_t = 8)]
        limit: usize,
        /// 写到文件（不传直接打印到终端）
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 体检：断链、重复内容、过期未处理、孤立页、缺失 TTL、长期未动的草稿（只读）
    Lint {
        /// 同时运行 .quillbox/config.toml 里配置的外部 lint 插件（[[lint.plugins]]，默认不跑）
        #[arg(long)]
        plugins: bool,
    },
    /// 完成前自检门禁：lint + 游离产物（+ 可选外部插件）；未通过时退出码 1
    Preflight {
        /// 连 info 级提示也视为不通过
        #[arg(long)]
        strict: bool,
        /// 同时运行配置的外部 lint 插件
        #[arg(long)]
        plugins: bool,
    },
    /// 提议一个破坏性动作（agent 用；只登记 + 预演，不执行——等人 qb approve）
    Propose {
        /// gc | trash_purge | adopt_all | cache_clean | clean_dirs
        kind: String,
        /// 提议理由（写入台账与审计）
        #[arg(long, default_value = "")]
        reason: String,
        /// JSON 参数，如 {"force":true} 或 {"days":0}
        #[arg(long)]
        args: Option<String>,
    },
    /// 列出提案（默认只列待批准；--all 列出全部）
    Approvals {
        #[arg(long)]
        all: bool,
    },
    /// 批准并执行提案（只有人能执行这一步）
    Approve {
        id: String,
        /// 批准人标识（写入台账）
        #[arg(long, default_value = "human")]
        by: String,
    },
    /// 交接包：会话结束/换人时的结构化交接（现状、未决风险、最近变更、关键知识、下一步）
    Handoff {
        /// 覆盖最近多少天的事件（0 = 全部）
        #[arg(long, default_value_t = 7)]
        days: i64,
        /// 写到文件（不传直接打印）
        #[arg(long)]
        out: Option<PathBuf>,
        /// 任务目标（传入后使用带负知识输入的交接构建器）
        #[arg(long)]
        goal: Option<String>,
        /// 明确的下一步
        #[arg(long)]
        next_step: Option<String>,
        /// 运行备注
        #[arg(long)]
        run_notes: Option<String>,
        /// 已排除的假设（负知识，可重复）
        #[arg(long)]
        exclude: Vec<String>,
        /// 失败尝试「尝试：原因」或「尝试|原因」（可重复）
        #[arg(long)]
        failed: Vec<String>,
        /// 额外写入交接快照缓存（返回 latest.json 路径打印）
        #[arg(long)]
        save: bool,
        /// 顺带清理超过 7 天的历史交接快照并打印清理数量
        #[arg(long)]
        sweep: bool,
    },
    /// （Windows）把 Quillbox 注册为 .md / .markdown 的打开方式（当前用户 HKCU，无需管理员）
    ShellRegisterMd {
        /// Quillbox 桌面端可执行文件路径（缺省自动在 qb 同目录找 quillbox.exe）
        #[arg(long)]
        exe: Option<PathBuf>,
        /// 同时写入类默认值；若系统弹出「打开方式」选择框，请选 Quillbox 并点「始终」
        #[arg(long)]
        set_default: bool,
        /// 同时打开 Windows「打开方式」选择框（给定一个示例 .md 文件）
        #[arg(long)]
        picker_sample: Option<PathBuf>,
    },
    /// 拒绝提案
    Reject {
        id: String,
        #[arg(long, default_value = "")]
        reason: String,
        #[arg(long, default_value = "human")]
        by: String,
    },
    /// 查看文件内容
    Show { id: String },
    /// 修改文件状态
    SetStatus {
        id: String,
        /// draft | active | stale | archived
        status: String,
    },
    /// 推进生命周期：到期文件标记为 stale
    Tick,
    /// 把 stale 足够久的文件移入回收站（默认预演，加 --yes 执行）
    Gc {
        #[arg(long)]
        yes: bool,
        /// 无视引用检查
        #[arg(long)]
        force: bool,
    },
    /// 归档文件
    Archive { id: String },
    /// 列出回收站
    TrashList,
    /// 从回收站恢复
    TrashRestore {
        id: String,
        /// 恢复到收编前的原始位置
        #[arg(long)]
        to_origin: bool,
    },
    /// 永久删除回收站里超期的文件（默认预演，加 --yes 执行）
    TrashPurge {
        /// 保留天数，默认取配置
        #[arg(long)]
        days: Option<i64>,
        #[arg(long)]
        yes: bool,
    },
    /// 从磁盘重建索引
    Reindex,
    /// 存储守卫报告
    Guard,
    /// 清空 .quillbox/cache（默认预演，加 --yes 执行）
    CacheClean {
        #[arg(long)]
        yes: bool,
    },
    /// 查看审计事件
    Events { id: Option<String> },
    /// Quillbox Doctor 全维体检（含 MCP schema token 账本与三段式建议）
    Doctor {
        /// 体检范围：all | index | rules | hooks | mcp | security | disk
        #[arg(long, default_value = "all")]
        scope: String,
    },
    /// Hook 配置审计与十坑测试（审计默认静态，test 默认沙箱实测）
    Hook {
        #[command(subcommand)]
        cmd: cmds_ext::HookCmd,
    },
    /// 各编码工具规则文件（AGENTS.md / CLAUDE.md / cursor 规则等）预算、矩阵与冲突审计
    Rules {
        /// 发现规则问题（ok=false）时以非零退出码退出
        #[arg(long)]
        strict: bool,
    },
    /// 生态磁盘账本；子命令 propose（clean_dirs 提案）/ restore（恢复隔离批次）
    Disk {
        #[command(subcommand)]
        cmd: Option<cmds_ext::DiskCmd>,
    },
    /// 待人工复核队列（过期/源变更/外部隔离/长期草稿/永不注入）
    ReviewQueue {
        /// 只显示指定标记：stale_source | quarantine | expired | long_draft | never_inject | all
        #[arg(long)]
        filter: Option<String>,
    },
    /// 人工核对并刷新源哈希基准/verified_at（仅限人类显式执行；可解除隔离、续期 TTL）
    Verify(cmds_ext::VerifyArgs),
    /// 金标评测：单跑指标或四路消融（支持隔离临时 vault，不污染语料目录）
    Eval(cmds_ext::EvalArgs),
    /// Quillbox context vs grep 行窗口 vs grep 读全文 三方对照基准
    Bench(cmds_ext::BenchArgs),
    /// 打印 MCP 工具 schema token 账本（core / readonly / full / all）
    McpSchema {
        #[arg(long, default_value = "all")]
        profile: String,
    },
}

fn main() -> ExitCode {
    // 资源管理器双击 qb.exe 时不会带任何子命令：clap 原本会向 stderr 打印用法并以 2
    // 立即退出，系统为其新建的控制台窗口随之关闭（表现为“双击没反应 / 黑窗一闪而过”）。
    // 仅在「无参数 + 交互式控制台（双击或在终端手敲 qb）」时显示中文引导并等待回车；
    // 带参数路径（宿主后端 / MCP / Agent / 脚本）与管道、重定向、CI 等非交互场景
    // 完全保持原有 clap 解析与退出码语义。
    if std::env::args().len() <= 1 && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        print_double_click_guide();
        return ExitCode::SUCCESS;
    }
    // Windows 主线程默认栈仅 1 MiB：全量子命令树（clap debug 构建）与 Tantivy/规则递归分析
    // 的未优化栈帧叠加会溢出 1 MiB（测试线程默认 8 MiB 所以单测不暴露）。放到 16 MiB 栈
    // 工作线程执行；退出码、Gate 退出语义与 panic 行为与原 main 完全一致。
    match std::thread::Builder::new()
        .name("qb-cli".to_string())
        .stack_size(16 * 1024 * 1024)
        .spawn(cli_entry)
    {
        Ok(handle) => match handle.join() {
            Ok(code) => code,
            Err(payload) => std::panic::resume_unwind(payload),
        },
        Err(_) => cli_entry(),
    }
}

fn cli_entry() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(quillbox_core::Error::Gate(_)) => ExitCode::from(1),
        Err(e) => {
            eprintln!("qb: {e}");
            ExitCode::FAILURE
        }
    }
}

/// 双击 qb.exe（无参数）时的驻留引导页：说明它是命令行引擎、给出常用命令，并暂停让窗口停留。
fn print_double_click_guide() {
    #[cfg(windows)]
    {
        // 让中文引导在传统 GBK(936) 控制台上也按 UTF-8 正确渲染；失败可忽略（现代终端默认正常）。
        let _ = std::process::Command::new("chcp.com")
            .arg("65001")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    // 全部使用短行（中文按双宽计），避免在默认 80 列控制台里折行错位。
    println!("============================================================");
    println!("  Quillbox (qb) 知识检索引擎");
    println!("  Agent 文档收容箱 · 项目知识库命令行工具");
    println!("============================================================");
    println!();
    println!("qb.exe 是命令行程序，不是双击使用的图形界面软件。");
    println!("宿主应用或网页中的检索助手会在后台自动调用它，");
    println!("日常使用通常无需手动双击运行本程序。");
    println!();
    println!("如需在命令行使用，可在本窗口输入，例如：");
    println!();
    println!("  qb --help");
    println!("      查看全部命令与参数");
    println!();
    println!("  qb status");
    println!("      查看当前知识库状态");
    println!();
    println!("  qb recall \"排课\" --json");
    println!("      检索本地知识库（--json 输出结构化结果）");
    println!();
    println!("  qb ls");
    println!("      列出受管文档");
    println!();
    println!("  qb audit");
    println!("      生成审计 / 交接报告");
    println!();
    println!("同目录 quillbox-mcp.exe 供 MCP 客户端调用，也不需要双击。");
    println!();
    println!("按 Enter 键关闭本窗口…");
    let mut input = String::new();
    let _ = std::io::stdin().read_line(&mut input);
}

fn run(cli: &Cli) -> quillbox_core::Result<()> {
    match &cli.cmd {
        Cmd::ShellRegisterMd {
            exe,
            set_default,
            picker_sample,
        } => {
            let exe_path = match exe {
                Some(p) => p.clone(),
                None => {
                    let cur = std::env::current_exe()?;
                    let same = cur
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(|s| s.eq_ignore_ascii_case("quillbox.exe"))
                        .unwrap_or(false);
                    if same {
                        cur
                    } else {
                        let cand = cur.with_file_name("quillbox.exe");
                        if cand.is_file() {
                            cand
                        } else {
                            return Err(quillbox_core::Error::Invalid(
                                "未找到 quillbox.exe：请用 --exe 指定 Quillbox 桌面端可执行文件"
                                    .into(),
                            ));
                        }
                    }
                }
            };
            let rep = quillbox_core::shell_assoc::register_markdown(
                &exe_path,
                *set_default,
                picker_sample.as_deref(),
            )?;
            if cli.json {
                print_json(&rep)?;
            } else {
                println!("{}", rep.message);
                println!("  exe      {}", rep.exe);
                println!("  prog_id  {}", rep.prog_id);
                println!("  {}", rep.default_note);
                if rep.picker_launched {
                    println!("  已打开 Windows「打开方式」弹窗：请选择 Quillbox 并点「始终」。");
                }
            }
        }
        Cmd::Init => {
            let root = cli.path.clone().unwrap_or_else(|| PathBuf::from("."));
            let p = Project::init(&root)?;
            if cli.json {
                print_json(&serde_json::json!({
                    "root": p.root,
                    "managed": ".quillbox",
                    "agents_md": true,
                }))?;
            } else {
                println!("已初始化 {}", p.root.display());
                println!("  受管目录  .quillbox/{{docs,scripts,archive,trash,cache}}");
                println!("  约定已写入 AGENTS.md");
                println!("\n下一步：qb scan 看看根目录有哪些游离产物");
            }
        }
        Cmd::Eval(args) => {
            cmds_ext::run_eval(cli.path.as_deref(), cli.global, args, cli.json)?;
        }
        Cmd::Bench(args) => {
            cmds_ext::run_bench(cli.path.as_deref(), cli.global, args, cli.json)?;
        }
        Cmd::McpSchema { profile } => {
            cmds_ext::run_mcp_schema(profile, cli.json)?;
        }
        Cmd::Hook {
            cmd: cmds_ext::HookCmd::Test(args),
        } => {
            cmds_ext::run_hook_test(args, cli.json)?;
        }
        _ => {
            let p = open_project(cli)?;
            dispatch(cli, &p)?;
        }
    }
    Ok(())
}

fn dispatch(cli: &Cli, p: &Project) -> quillbox_core::Result<()> {
    match &cli.cmd {
        Cmd::Init => unreachable!(),
        Cmd::ShellRegisterMd { .. } => unreachable!(),
        Cmd::Eval(_) | Cmd::Bench(_) | Cmd::McpSchema { .. } => unreachable!(),
        Cmd::Hook {
            cmd: cmds_ext::HookCmd::Test(_),
        } => unreachable!(),
        Cmd::Status => {
            let idx = p.index()?;
            let counts = idx.count_by_status()?;
            let strays = scan::scan_strays(p)?;
            let g = guard::report(p, &idx)?;
            if cli.json {
                print_json(&serde_json::json!({
                    "root": p.root,
                    "status_counts": counts,
                    "strays": strays,
                    "guard": g,
                    "manifest": idx.manifest_status()?,
                }))?;
            } else {
                println!("项目  {}", p.root.display());
                println!("\n受管文件");
                if counts.is_empty() {
                    println!("  （空）");
                }
                for (status, n) in &counts {
                    println!("  {status:<10} {n}");
                }
                println!("\n游离产物  {}", strays.len());
                for s in strays.iter().take(8) {
                    println!("  {:<40} {}", s.rel_path, s.reason);
                }
                if strays.len() > 8 {
                    println!("  …… 还有 {} 个，用 qb scan 查看全部", strays.len() - 8);
                }
                println!("\n存储");
                println!(
                    "  磁盘剩余  {} / {}（{:.1}%）  {}",
                    guard::human(g.disk_free),
                    guard::human(g.disk_total),
                    g.free_pct,
                    g.level
                );
                println!("  受管占用  {}", guard::human(g.managed_bytes));
                println!("  可回收    {}", guard::human(g.reclaimable));
                if let Ok(m) = idx.manifest_status() {
                    println!(
                        "  索引清单  {}（built_at {}）",
                        if m.ok { "一致" } else { "需重建" },
                        m.built_at
                    );
                }
                for line in &g.advice {
                    println!("  · {line}");
                }
            }
        }
        Cmd::Scan => {
            let strays = scan::scan_strays(p)?;
            if cli.json {
                print_json(&strays)?;
            } else if strays.is_empty() {
                println!("没有发现游离产物。");
            } else {
                println!("发现 {} 个游离产物：", strays.len());
                for s in &strays {
                    println!(
                        "  {:<44} {:>8}  {}",
                        s.rel_path,
                        guard::human(s.size),
                        s.reason
                    );
                }
                println!("\n收编：qb adopt --all");
            }
        }
        Cmd::Adopt {
            files,
            all,
            allow_secret,
        } => {
            let targets: Vec<String> = if !files.is_empty() {
                files.clone()
            } else if *all {
                scan::scan_strays(p)?
                    .into_iter()
                    .map(|s| s.rel_path)
                    .collect()
            } else {
                return Err(quillbox_core::Error::Invalid(
                    "请指定要收编的文件，或使用 --all 收编全部扫描结果".into(),
                ));
            };
            let report = adopt::adopt_with_options(p, &targets, false, *allow_secret)?;
            if cli.json {
                print_json(&report)?;
            } else {
                for item in &report.moved {
                    println!("  {} → {}", item.from, item.to);
                }
                for (path, why) in &report.skipped {
                    println!("  跳过 {path}：{why}");
                }
                println!(
                    "\n已收编 {} 个文件，跳过 {} 个。",
                    report.moved.len(),
                    report.skipped.len()
                );
            }
        }
        Cmd::Ls {
            status,
            kind,
            query,
            expired,
        } => {
            let idx = p.index()?;
            let entries = idx.list(&Filter {
                status: status.clone(),
                kind: kind.clone(),
                query: query.clone(),
                expired_only: *expired,
            })?;
            if cli.json {
                print_json(&entries)?;
            } else if entries.is_empty() {
                println!("没有匹配的文件。");
            } else {
                for e in &entries {
                    let ttl = match e.days_left {
                        Some(d) if d < 0 => format!("过期{}天", -d),
                        Some(d) => format!("剩{d}天"),
                        None => "长期".to_string(),
                    };
                    println!(
                        "  {:<9} {:<7} {:<46} {}",
                        e.meta.status.as_str(),
                        e.meta.kind_key(),
                        e.rel_path,
                        ttl
                    );
                }
                println!("\n共 {} 个文件", entries.len());
            }
        }
        Cmd::Recall {
            query,
            limit,
            kind,
            as_of,
            explain,
        } => {
            let idx = p.index()?;
            let fetch = ((*limit).max(1) * 4).max(16);
            let (mut hits, confidence) = if *explain {
                if as_of.is_some() {
                    return Err(quillbox_core::Error::Invalid(
                        "--explain 暂不支持与 --as-of 同用".into(),
                    ));
                }
                let hits = idx.search_chunks_explained(query, fetch)?;
                let conf = hits.iter().find_map(|h| h.explain.as_ref()).map(|ex| {
                    quillbox_core::hopfield::Confidence {
                        confidence: ex.confidence,
                        margin: ex.confidence_margin,
                        concentration: ex.confidence_concentration,
                        low: ex.low_confidence,
                        candidates: hits.len(),
                        top_attractor: 1,
                    }
                });
                (hits, conf)
            } else {
                match as_of {
                    Some(a) => (
                        idx.search_chunks_as_of(query, fetch, &normalize_as_of(a))?,
                        None,
                    ),
                    None => {
                        let (h, c) = idx.search_chunks_assessed(query, fetch)?;
                        (h, Some(c))
                    }
                }
            };
            if let Some(k) = kind {
                hits.retain(|h| h.kind.eq_ignore_ascii_case(k));
            }
            hits.truncate(*limit);
            // 使用强化 + Hebbian 联想（同批命中）
            let hit_ids: Vec<String> = hits.iter().map(|h| h.file_id.clone()).collect();
            let _ = idx.record_recall(&hit_ids);
            let found = !hits.is_empty();
            if cli.json {
                print_json(&serde_json::json!({
                    "query": query,
                    "found": found,
                    "note": recall_note(found, confidence.as_ref().is_some_and(|c| c.low)),
                    "confidence": confidence,
                    "hits": hits.iter().map(|h| {
                        let mut v = serde_json::json!({
                            "file_id": h.file_id,
                            "chunk_hash": h.chunk_hash,
                            "rel_path": h.rel_path,
                            "title": h.title,
                            "kind": h.kind,
                            "status": h.status,
                            "heading_path": h.heading_path,
                            "line_start": h.line_start,
                            "line_end": h.line_end,
                            "snippet": h.snippet,
                            "score": h.score,
                        });
                        if *explain {
                            v["explain"] = serde_json::to_value(&h.explain).unwrap_or(serde_json::Value::Null);
                        }
                        v
                    }).collect::<Vec<_>>(),
                }))?;
            } else if !found {
                println!("没有找到与「{query}」相关的内容。");
            } else {
                if confidence.as_ref().is_some_and(|c| c.low) {
                    println!("  {}", recall_note(true, true));
                }
                for h in &hits {
                    let where_ = if h.heading_path.is_empty() {
                        h.rel_path.clone()
                    } else {
                        format!("{} › {}", h.rel_path, h.heading_path)
                    };
                    println!("  {}  (L{}-L{})", where_, h.line_start, h.line_end);
                    println!("    {}", h.snippet);
                    if *explain {
                        if let Some(ex) = &h.explain {
                            let rs = ex
                                .routes
                                .iter()
                                .map(|r| format!("{}#{} +{:.4}", r.route, r.rank, r.contrib))
                                .collect::<Vec<_>>()
                                .join(", ");
                            println!(
                                "    [explain] score={:.4} rrf={:.4} (norm {:.3}) ret={:.3} imp={:.2} (norm {:.3}) relaxed={} | {}",
                                ex.score, ex.rrf, ex.rrf_norm, ex.retention, ex.importance_raw, ex.importance_norm, ex.relaxed, rs
                            );
                        }
                    }
                }
                if let Some(c) = &confidence {
                    if c.low {
                        println!(
                            "\n⚠ 检索置信度较低（{:.2}；优势间隔 {:.2}，集中度 {:.2}）：命中分散，建议核对出处、人工复核或换个说法（--explain 可看分数分解）",
                            c.confidence, c.margin, c.concentration
                        );
                    }
                }
                println!("\n共 {} 条命中", hits.len());
            }
        }
        Cmd::Card {
            title,
            body,
            file,
            name,
            supersedes,
            tags,
            task,
            status,
        } => {
            let raw_body = if let Some(b) = body {
                b.clone()
            } else if let Some(f) = file {
                if f == "-" {
                    let mut buf = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)?;
                    buf
                } else {
                    std::fs::read_to_string(f)?
                }
            } else {
                return Err(quillbox_core::Error::Invalid(
                    "知识卡需要 --body 或 --file".into(),
                ));
            };
            // 正文没有一级标题时补一个
            let has_h1 = raw_body
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim_start().starts_with("# "))
                .unwrap_or(false);
            let body = if has_h1 {
                raw_body
            } else {
                format!("# {title}\n\n{raw_body}")
            };

            let idx = p.index()?;
            let dir = p.layout.cards();
            std::fs::create_dir_all(&dir)?;
            let filename = match name {
                Some(n) => {
                    sanitize_filename(n, Kind::Card).map_err(quillbox_core::Error::Invalid)?
                }
                None => format!("{}.md", slugify(title)),
            };
            let path = dir.join(&filename);
            let rel = p.rel(&path);
            let existed = idx.by_path(&rel)?;
            let ts = quillbox_core::index::now();

            let mut meta = match &existed {
                Some(e) => {
                    let mut m = e.meta.clone();
                    m.updated = ts;
                    m
                }
                None => p.new_meta(Kind::Card, "human", ""),
            };
            meta.status = Status::parse(status);
            if let Some(s) = supersedes {
                meta.supersedes = s.clone();
            }
            if let Some(t) = tags {
                meta.tags = t
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            if let Some(t) = task {
                meta.task = t.clone();
            }
            meta.hash = meta_io::content_hash(&body);
            meta_io::save(&path, &meta, &body)?;
            p.sync()?;

            if cli.json {
                print_json(&serde_json::json!({
                    "id": meta.id,
                    "rel_path": rel,
                    "created": existed.is_none(),
                    "status": meta.status.as_str(),
                    "supersedes": meta.supersedes,
                }))?;
            } else {
                println!(
                    "{} {}",
                    if existed.is_some() {
                        "已更新"
                    } else {
                        "已新建"
                    },
                    rel
                );
                if !meta.supersedes.is_empty() {
                    println!("已声明替代 {}", meta.supersedes);
                }
            }
        }
        Cmd::Promote { reference, redact } => {
            if cli.global {
                return Err(quillbox_core::Error::Invalid(
                    "promote 需要在具体项目里执行（不要加 --global）".into(),
                ));
            }
            let idx = p.index()?;
            let dst = quillbox_core::global::open_or_init()?;
            let item = quillbox_core::global::promote(p, &idx, reference, &dst, *redact)?;
            if cli.json {
                print_json(&item)?;
            } else if item.created {
                println!("已共享到全局库：{} → {}", item.from, item.to);
                println!("  全局库  {}", dst.root.display());
                println!("  新 id   {}", item.id);
            } else {
                println!(
                    "全局库里已有相同内容：{}（id {}），未重复复制",
                    item.to, item.id
                );
            }
        }
        Cmd::Reuse {
            query,
            limit,
            no_global,
        } => {
            let idx = p.index()?;
            let gpair: Option<(Project, quillbox_core::index::Index)> = if *no_global || cli.global
            {
                None
            } else {
                match quillbox_core::global::open_if_exists() {
                    Some(gp) => {
                        let gi = gp.index()?;
                        Some((gp, gi))
                    }
                    None => None,
                }
            };
            let global_ref = gpair.as_ref().map(|(gp, gi)| (gp, gi));
            let report = quillbox_core::reuse::find(p, &idx, query, *limit, global_ref)?;
            if cli.json {
                print_json(&report)?;
            } else if !report.found {
                println!("没有找到可复用的脚本。");
                println!("新建时请写到 .quillbox/scripts/ 并补 qb_task / qb_tags。");
            } else {
                for c in &report.candidates {
                    let tags = if c.tags.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", c.tags.join(","))
                    };
                    println!("  [{}] {} {}", c.scope, c.rel_path, tags);
                    println!("      {}", c.snippet);
                }
                println!(
                    "\n共 {} 个候选（优先复用，不要重写）",
                    report.candidates.len()
                );
            }
        }
        Cmd::Export {
            out,
            kind,
            tag,
            all,
            exporter,
        } => {
            let idx = p.index()?;
            let opts = bundle::ExportOptions {
                kind: kind.as_deref().map(Kind::parse),
                tag: tag.clone(),
                all: *all,
            };
            let report = bundle::export(p, &idx, &opts, out)?;
            let exported_out = match exporter {
                Some(name) => Some(bundle::run_exporter(p, name, out)?),
                None => None,
            };
            if cli.json {
                match exported_out {
                    Some(msg) => print_json(
                        &serde_json::json!({ "bundle": report, "exporter_output": msg }),
                    )?,
                    None => print_json(&report)?,
                }
            } else {
                println!(
                    "已导出 {} 个文件（知识卡 {}，引用 {} 条，{} 字节）→ {}",
                    report.files, report.cards, report.links, report.bytes, report.out
                );
                if let Some(msg) = exported_out {
                    if !msg.trim().is_empty() {
                        println!("导出器输出：{}", msg.trim());
                    }
                }
            }
        }
        Cmd::Audit { days, out } => {
            let idx = p.index()?;
            let report = audit::audit(p, &idx, *days)?;
            let body = if cli.json {
                serde_json::to_string_pretty(&report)?
            } else {
                audit::render_markdown(&report)
            };
            match out {
                Some(path) => {
                    std::fs::write(path, format!("{body}\n"))?;
                    println!("已写入 {}", path.display());
                }
                None => println!("{body}"),
            }
        }
        Cmd::Import {
            bundle,
            overwrite,
            dry_run,
        } => {
            let report = quillbox_core::bundle::import(p, bundle, *overwrite, *dry_run)?;
            if cli.json {
                print_json(&report)?;
            } else if report.dry_run {
                println!(
                    "预演：将导入 {} 个文件，覆盖 {} 个，跳过 {} 个",
                    report.imported.len(),
                    report.overwritten.len(),
                    report.skipped.len()
                );
                for r in &report.imported {
                    println!("  + {r}");
                }
                for r in &report.overwritten {
                    println!("  ~ {r}");
                }
                for (r, why) in &report.skipped {
                    println!("  - {r}（{why}）");
                }
            } else {
                println!(
                    "已导入 {} 个文件，覆盖 {} 个，跳过 {} 个",
                    report.imported.len(),
                    report.overwritten.len(),
                    report.skipped.len()
                );
                for (r, why) in &report.skipped {
                    println!("  跳过 {r}：{why}");
                }
            }
        }
        Cmd::Context {
            query,
            budget,
            limit,
            out,
        } => {
            let idx = p.index()?;
            let pack = quillbox_core::context::build(p, &idx, query, *budget, *limit)?;
            if cli.json {
                print_json(&pack)?;
            } else {
                match out {
                    Some(path) => {
                        std::fs::write(path, &pack.text)?;
                        println!(
                            "已写入 {}（{} tokens / 预算 {}，降级或丢弃={}）",
                            path.display(),
                            pack.tokens_used,
                            pack.budget,
                            pack.truncated
                        );
                    }
                    None => print!("{}", pack.text),
                }
            }
        }
        Cmd::Preflight { strict, plugins } => {
            let idx = p.index()?;
            let rep = quillbox_core::preflight::run(p, &idx, *strict, *plugins)?;
            if cli.json {
                print_json(&rep)?;
            } else {
                for i in &rep.issues {
                    let loc = match i.line {
                        Some(n) => format!("{}:{}", i.rel_path, n),
                        None => i.rel_path.clone(),
                    };
                    println!(
                        "  [{:<5}] {:<20} {} — {}",
                        i.severity, i.rule, loc, i.message
                    );
                }
                for n in &rep.notes {
                    println!("  · {n}");
                }
                println!(
                    "preflight {}（errors {} / warns {} / infos {} / strays {}）",
                    if rep.ok { "通过" } else { "未通过" },
                    rep.errors,
                    rep.warns,
                    rep.infos,
                    rep.strays
                );
            }
            if !rep.ok {
                return Err(quillbox_core::Error::Gate("preflight".into()));
            }
        }
        Cmd::Propose { kind, reason, args } => {
            let idx = p.index()?;
            let (pr, prev) = quillbox_core::proposals::create(
                p,
                &idx,
                kind,
                args.as_deref().unwrap_or(""),
                reason,
            )?;
            if cli.json {
                print_json(&serde_json::json!({ "proposal": pr, "preview": prev }))?;
            } else {
                println!("已登记提案 {}（{}）", pr.id, pr.kind);
                println!("  理由    {}", pr.reason);
                println!("  预演    {prev}");
                println!(
                    "  下一步  由人执行：qb approve {}（或 qb reject {} --reason ...）",
                    pr.id, pr.id
                );
            }
        }
        Cmd::Approvals { all } => {
            let idx = p.index()?;
            let list: Vec<_> = idx
                .proposals()?
                .into_iter()
                .filter(|x| *all || x.status == "pending")
                .collect();
            if cli.json {
                print_json(&list)?;
            } else if list.is_empty() {
                println!("没有{}提案。", if *all { "" } else { "待批准" });
            } else {
                for x in &list {
                    println!("  {:<8} {:<12} {}  {}", x.status, x.kind, x.id, x.reason);
                }
                println!(
                    "\n共 {} 条（qb approve <id> 执行 / qb reject <id> 拒绝）",
                    list.len()
                );
            }
        }
        Cmd::Handoff {
            days,
            out,
            goal,
            next_step,
            run_notes,
            exclude,
            failed,
            save,
            sweep,
        } => {
            cmds_ext::run_handoff(
                p,
                *days,
                out.as_deref(),
                &cmds_ext::HandoffExtra {
                    goal: goal.as_deref(),
                    next_step: next_step.as_deref(),
                    run_notes: run_notes.as_deref(),
                    exclude,
                    failed,
                    save: *save,
                    sweep: *sweep,
                },
                cli.json,
            )?;
        }
        Cmd::Doctor { scope } => cmds_ext::run_doctor(p, scope, cli.json)?,
        Cmd::Hook { cmd } => match cmd {
            cmds_ext::HookCmd::Audit { execute, config } => {
                cmds_ext::run_hook_audit(p, *execute, config, cli.json)?
            }
            cmds_ext::HookCmd::Test(args) => cmds_ext::run_hook_test(args, cli.json)?,
        },
        Cmd::Rules { strict } => cmds_ext::run_rules(p, *strict, cli.json)?,
        Cmd::Disk { cmd } => cmds_ext::run_disk(p, cmd.as_ref(), cli.json)?,
        Cmd::ReviewQueue { filter } => {
            cmds_ext::run_review_queue(p, filter.as_deref(), cli.json)?
        }
        Cmd::Verify(args) => cmds_ext::run_verify(p, args, cli.json)?,
        Cmd::Approve { id, by } => {
            let idx = p.index()?;
            let pr = quillbox_core::proposals::approve(p, &idx, id, by)?;
            if cli.json {
                print_json(&pr)?;
            } else {
                println!("已批准并执行 {}（{}）：{}", pr.id, pr.kind, pr.result);
            }
        }
        Cmd::Reject { id, reason, by } => {
            let idx = p.index()?;
            let pr = quillbox_core::proposals::reject(&idx, id, by, reason)?;
            if cli.json {
                print_json(&pr)?;
            } else {
                println!("已拒绝 {}（{}）", pr.id, pr.kind);
            }
        }
        Cmd::Lint { plugins } => {
            let idx = p.index()?;
            let mut report = lint::lint(p, &idx)?;
            if *plugins {
                report.issues.extend(lint::run_external_plugins(p));
                lint::sort_issues(&mut report.issues);
            }
            if cli.json {
                print_json(&report)?;
            } else if report.issues.is_empty() {
                println!("检查了 {} 个文件，没有发现问题。", report.checked);
            } else {
                for i in &report.issues {
                    let loc = match i.line {
                        Some(n) => format!("{}:{}", i.rel_path, n),
                        None => i.rel_path.clone(),
                    };
                    println!(
                        "  [{:<5}] {:<12} {} — {}",
                        i.severity, i.rule, loc, i.message
                    );
                    if !i.hint.is_empty() {
                        println!("          ↳ {}", i.hint);
                    }
                }
                println!(
                    "\n共 {} 个提示（检查了 {} 个文件）",
                    report.issues.len(),
                    report.checked
                );
            }
        }
        Cmd::Show { id } => {
            let idx = p.index()?;
            let entry = resolve(&idx, id)?;
            let loaded = meta_io::load(&p.abs(&entry.rel_path))?;
            if cli.json {
                print_json(&serde_json::json!({
                    "entry": entry,
                    "body": loaded.body,
                }))?;
            } else {
                println!("{}", loaded.body);
            }
        }
        Cmd::SetStatus { id, status } => {
            let idx = p.index()?;
            let entry = resolve(&idx, id)?;
            let new = Status::parse(status);
            if new == Status::Trashed {
                return Err(quillbox_core::Error::Invalid(
                    "删除请用 qb gc / 回收站，不要直接把状态设为 trashed".into(),
                ));
            }
            let ts = quillbox_core::index::now();
            let mut meta = entry.meta.clone();
            meta.status = new;
            meta.updated = ts.clone();
            meta_io::update_meta(&p.abs(&entry.rel_path), &meta)?;
            idx.set_status(&meta.id, new, &ts)?;
            idx.log(&meta.id, "status", new.as_str())?;
            println!("{} → {}", entry.rel_path, new.as_str());
        }
        Cmd::Tick => {
            let idx = p.index()?;
            let report = lifecycle::tick(p, &idx)?;
            if cli.json {
                print_json(&report)?;
            } else {
                println!(
                    "检查 {} 个带存活期的文件，标记 {} 个为 stale。",
                    report.checked,
                    report.marked.len()
                );
                for path in &report.marked {
                    println!("  {path}");
                }
            }
        }
        Cmd::Gc { yes, force } => {
            let idx = p.index()?;
            let report = lifecycle::gc(p, &idx, !yes, *force)?;
            if cli.json {
                print_json(&report)?;
            } else {
                if report.dry_run {
                    println!("预演（加 --yes 执行）：");
                }
                for path in &report.trashed {
                    println!(
                        "  {} {}",
                        if report.dry_run {
                            "将清理"
                        } else {
                            "已清理"
                        },
                        path
                    );
                }
                for item in &report.skipped {
                    println!("  跳过 {}：{}", item.rel_path, item.reason);
                }
                println!(
                    "\n{} {} 个，跳过 {} 个。",
                    if report.dry_run {
                        "可清理"
                    } else {
                        "已清理"
                    },
                    report.trashed.len(),
                    report.skipped.len()
                );
            }
        }
        Cmd::Archive { id } => {
            let idx = p.index()?;
            let entry = resolve(&idx, id)?;
            let to = lifecycle::archive(p, &idx, &entry.meta.id)?;
            println!("{} → {}", entry.rel_path, to);
        }
        Cmd::TrashList => {
            let items = trash::list(p)?;
            if cli.json {
                print_json(&items)?;
            } else if items.is_empty() {
                println!("回收站是空的。");
            } else {
                for i in &items {
                    println!(
                        "  {:<46} {:>8}  {}",
                        i.rel_path,
                        guard::human(i.size),
                        i.trashed_at
                    );
                }
                println!("\n共 {} 个，用 qb trash-restore <id> 恢复", items.len());
            }
        }
        Cmd::TrashRestore { id, to_origin } => {
            let to = trash::restore(p, id, *to_origin)?;
            p.sync()?;
            println!("已恢复到 {to}");
        }
        Cmd::TrashPurge { days, yes } => {
            let keep = days.unwrap_or(p.config.policy.trash_purge_days);
            let report = trash::purge(p, keep, !yes)?;
            if cli.json {
                print_json(&report)?;
            } else {
                if report.dry_run {
                    println!("预演（加 --yes 执行）：");
                }
                for (path, bytes) in &report.purged {
                    println!(
                        "  {} {}（{}）",
                        if report.dry_run {
                            "将删除"
                        } else {
                            "已删除"
                        },
                        path,
                        guard::human(*bytes)
                    );
                }
                println!(
                    "\n{} {} 个，释放 {}；保留 {} 个未满 {keep} 天的文件。",
                    if report.dry_run {
                        "可删除"
                    } else {
                        "已删除"
                    },
                    report.purged.len(),
                    guard::human(report.freed),
                    report.kept
                );
            }
        }
        Cmd::Reindex => {
            let report = p.sync()?;
            if cli.json {
                print_json(&report)?;
            } else {
                println!(
                    "索引 {} 个文件（补齐身份 {}，刷新 {}，移除 {}），重复组 {}。",
                    report.indexed,
                    report.injected,
                    report.refreshed,
                    report.removed,
                    report.duplicate_groups
                );
            }
        }
        Cmd::Guard => {
            let idx = p.index()?;
            let g = guard::report(p, &idx)?;
            if cli.json {
                print_json(&g)?;
            } else {
                println!(
                    "磁盘  {} / {}  剩余 {:.1}%  [{}]",
                    guard::human(g.disk_free),
                    guard::human(g.disk_total),
                    g.free_pct,
                    g.level
                );
                println!("\n受管目录");
                for d in &g.dirs {
                    println!(
                        "  {:<9} {:>10}  {} 个文件",
                        d.name,
                        guard::human(d.bytes),
                        d.files
                    );
                }
                println!("\n可回收  {}", guard::human(g.reclaimable));
                for line in &g.advice {
                    println!("  · {line}");
                }
            }
        }
        Cmd::CacheClean { yes } => {
            let freed = guard::clean_cache(p, !yes)?;
            if cli.json {
                print_json(&serde_json::json!({ "freed": freed, "executed": yes }))?;
            } else if *yes {
                println!("已清空缓存，释放 {}", guard::human(freed));
            } else {
                println!("预演（加 --yes 执行）：可释放 {}", guard::human(freed));
            }
        }
        Cmd::Events { id } => {
            let idx = p.index()?;
            let events = idx.events(id.as_deref(), 50)?;
            if cli.json {
                print_json(&events)?;
            } else {
                for e in &events {
                    println!("  {}  {:<10} {}  {}", e.at, e.action, e.file_id, e.detail);
                }
            }
        }
    }
    Ok(())
}

fn normalize_as_of(s: &str) -> String {
    let t = s.trim();
    if t.len() == 10 && t.as_bytes().get(4) == Some(&b'-') {
        format!("{t}T23:59:59Z")
    } else {
        t.to_string()
    }
}

fn open_project(cli: &Cli) -> quillbox_core::Result<Project> {
    if cli.global {
        return quillbox_core::global::open_or_init();
    }
    let start = cli.path.clone().unwrap_or_else(|| PathBuf::from("."));
    let abs = std::fs::canonicalize(&start).unwrap_or(start);
    match Project::discover(&abs) {
        Some(root) => Project::open(&root),
        None => Err(quillbox_core::Error::NotInitialized(abs)),
    }
}

fn resolve(
    idx: &quillbox_core::index::Index,
    id: &str,
) -> quillbox_core::Result<quillbox_core::Entry> {
    if let Some(e) = idx.get(id)? {
        return Ok(e);
    }
    if let Some(e) = idx.by_path(id)? {
        return Ok(e);
    }
    let hits: Vec<_> = idx
        .all()?
        .into_iter()
        .filter(|e| e.rel_path.ends_with(id) || e.meta.id.contains(id))
        .collect();
    match hits.len() {
        0 => Err(quillbox_core::Error::NotFound(id.to_string())),
        1 => Ok(hits.into_iter().next().unwrap()),
        _ => Err(quillbox_core::Error::Invalid(format!(
            "{id} 匹配到 {} 个文件，请用更完整的路径或 id",
            hits.len()
        ))),
    }
}

fn print_json<T: serde::Serialize>(value: &T) -> quillbox_core::Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn recall_note(found: bool, low_conf: bool) -> &'static str {
    if !found {
        "知识库里没有与查询相关的内容；请如实告知用户，不要编造。"
    } else if low_conf {
        "检索置信度较低：命中较分散，建议核对出处、人工复核或换个说法（--explain 可看分数分解）。"
    } else {
        ""
    }
}

#[cfg(test)]
mod cli_recall_note_tests {
    use super::recall_note;

    #[test]
    fn recall_note_is_non_empty_when_absent_or_low_confidence_and_empty_when_clear() {
        assert!(!recall_note(false, false).is_empty());
        assert!(recall_note(true, true).contains("置信度"));
        assert_eq!(recall_note(true, false), "");
    }
}
