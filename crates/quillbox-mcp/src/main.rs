//! `quillbox-mcp` 入口：stdio 上一行一条 JSON-RPC 消息。
//!
//! 用法：`quillbox-mcp [--path <项目目录>] [--profile core|readonly|full] [--max-return-tokens <n>]`
//! 或 `quillbox-mcp --schema-stats [--profile core|readonly|full|all] [--json]`（打印账本后直接退出）。
//! stdout 只输出协议消息或显式请求的报告，诊断信息走 stderr。

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use quillbox_mcp::{normalize_profile, schema, tool_specs_for_profile, Server};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
struct LaunchOptions {
    explicit: Option<PathBuf>,
    profile: String,
    max_return_tokens: usize,
    schema_stats: bool,
    json_flag: bool,
    help: bool,
    version: bool,
    warnings: Vec<String>,
}

fn print_help() {
    eprintln!(
        "用法：quillbox-mcp [选项] [项目目录]\n\
         \n选项：\n\
         \x20 --path <目录>                指定 Quillbox 项目目录（默认从当前目录向上发现 .quillbox）\n\
         \x20 --profile <core|readonly|full> 工具白名单档位（也可用环境变量 QUILLBOX_MCP_PROFILE；默认 core，未知值回退 core）\n\
         \x20 --max-return-tokens <n>      单工具返回估算 token 预算，超出自动落盘摘要（环境变量 QUILLBOX_MCP_MAX_RETURN_TOKENS，默认 8000）\n\
         \x20 --schema-stats               只打印工具 schema token 账本到 stdout 后退出（不启动 stdio 服务）\n\
         \x20 --json                       配合 --schema-stats 输出 JSON\n\
         \x20 --version, -V                打印版本\n\
         \x20 --help, -h                   显示本帮助"
    );
}

fn parse_u64_pos(s: &str) -> Option<usize> {
    s.trim().parse::<u64>().ok().filter(|&n| n > 0).map(|n| n as usize)
}

fn parse_launch_args_with_env<I, F>(iter: I, env_lookup: F) -> LaunchOptions
where
    I: IntoIterator<Item = String>,
    F: Fn(&str) -> Option<String>,
{
    let mut it = iter.into_iter();
    let mut explicit: Option<PathBuf> = None;
    let mut cli_profile: Option<String> = None;
    let mut cli_max_tokens: Option<usize> = None;
    let mut schema_stats_flag = false;
    let mut json_flag = false;
    let mut help = false;
    let mut version = false;
    let mut warnings = Vec::new();

    while let Some(a) = it.next() {
        if a == "--path" {
            match it.next() {
                Some(v) => explicit = Some(PathBuf::from(v)),
                None => warnings.push("--path 缺少参数，已忽略".to_string()),
            }
        } else if let Some(v) = a.strip_prefix("--path=") {
            explicit = Some(PathBuf::from(v));
        } else if a == "--profile" {
            match it.next() {
                Some(v) => cli_profile = Some(v),
                None => warnings.push("--profile 缺少名称，回退默认 core".to_string()),
            }
        } else if let Some(v) = a.strip_prefix("--profile=") {
            cli_profile = Some(v.to_string());
        } else if a == "--max-return-tokens" {
            match it.next() {
                Some(v) => match parse_u64_pos(&v) {
                    Some(n) => cli_max_tokens = Some(n),
                    None => warnings.push(format!(
                        "--max-return-tokens 值无效（{v}），忽略并使用环境变量或默认值"
                    )),
                },
                None => warnings.push("--max-return-tokens 缺少数值，忽略并使用默认值".to_string()),
            }
        } else if let Some(v) = a.strip_prefix("--max-return-tokens=") {
            match parse_u64_pos(v) {
                Some(n) => cli_max_tokens = Some(n),
                None => warnings.push(format!(
                    "--max-return-tokens 值无效（{v}），忽略并使用环境变量或默认值"
                )),
            }
        } else if a == "--schema-stats" {
            schema_stats_flag = true;
        } else if a == "--json" {
            json_flag = true;
        } else if a == "--version" || a == "-V" {
            version = true;
        } else if a == "--help" || a == "-h" {
            help = true;
        } else if !a.starts_with('-') {
            explicit = Some(PathBuf::from(a));
        } else {
            warnings.push(format!("未知参数 {a}，已忽略"));
        }
    }

    let profile_raw = cli_profile
        .or_else(|| env_lookup("QUILLBOX_MCP_PROFILE"))
        .unwrap_or_else(|| "core".to_string());
    let profile = profile_raw.trim().to_string();
    if !matches!(profile.as_str(), "core" | "readonly" | "full" | "all") {
        warnings.push(format!("未知 profile「{profile}」，安全回退为 core"));
    }

    let env_max = env_lookup("QUILLBOX_MCP_MAX_RETURN_TOKENS");
    if cli_max_tokens.is_none() {
        if let Some(raw) = env_max.as_deref() {
            if raw.trim().parse::<u64>().ok().filter(|&n| n > 0).is_none() {
                warnings.push(format!(
                    "环境变量 QUILLBOX_MCP_MAX_RETURN_TOKENS={raw} 无效，使用默认 8000"
                ));
            }
        }
    }
    let max_return_tokens = cli_max_tokens
        .or_else(|| env_max.and_then(|v| parse_u64_pos(&v)))
        .unwrap_or(8000);

    LaunchOptions {
        explicit,
        profile,
        max_return_tokens,
        schema_stats: schema_stats_flag,
        json_flag,
        help,
        version,
        warnings,
    }
}

fn print_schema_stats_human(st: &Value) {
    println!(
        "profile={}  工具数={}  schema tokens={}  占200k={}%  annotations完整={}",
        st["profile"].as_str().unwrap_or(""),
        st["tool_count"],
        st["total_tokens"],
        st["context_200k_pct"],
        st["annotations_complete"]
    );
    let mut groups: Vec<(String, u64)> = Vec::new();
    for t in st["tools"].as_array().into_iter().flatten() {
        let g = t["group"].as_str().unwrap_or("").to_string();
        let tok = t["tokens"].as_u64().unwrap_or(0);
        if let Some(entry) = groups.iter_mut().find(|(k, _)| k == &g) {
            entry.1 += tok;
        } else {
            groups.push((g, tok));
        }
    }
    println!(
        "  分组：{}",
        groups
            .iter()
            .map(|(g, n)| format!("{g}={n}"))
            .collect::<Vec<_>>()
            .join("，")
    );
    for t in st["tools"].as_array().into_iter().flatten() {
        println!(
            "  {:<26} {:<8} schema={:<5} desc={}",
            t["name"].as_str().unwrap_or(""),
            t["group"].as_str().unwrap_or(""),
            t["tokens"],
            t["description_tokens"]
        );
    }
}

fn main() {
    let opts = parse_launch_args_with_env(std::env::args().skip(1), |k| std::env::var(k).ok());
    for w in &opts.warnings {
        eprintln!("quillbox-mcp 参数提示：{w}");
    }
    if opts.help {
        print_help();
        return;
    }
    if opts.version {
        println!("quillbox-mcp {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    if opts.schema_stats {
        if opts.profile == "all" {
            let v = json!({
                "core": schema::schema_stats("core"),
                "readonly": schema::schema_stats("readonly"),
                "full": schema::schema_stats("full"),
            });
            if opts.json_flag {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else {
                for key in ["core", "readonly", "full"] {
                    print_schema_stats_human(&v[key]);
                }
            }
        } else {
            let p = normalize_profile(&opts.profile);
            let v = schema::schema_stats(p);
            if opts.json_flag {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else {
                print_schema_stats_human(&v);
            }
        }
        return;
    }

    let server_profile = if opts.profile == "all" {
        eprintln!("quillbox-mcp 参数提示：profile=all 仅用于 --schema-stats，服务启动回退为 core");
        "core"
    } else {
        normalize_profile(&opts.profile)
    };
    let server = Server::discover(opts.explicit.as_deref())
        .with_profile(server_profile)
        .with_max_return_tokens(opts.max_return_tokens);
    let tool_count = tool_specs_for_profile(server.profile()).len();
    match server.root() {
        Some(r) => eprintln!(
            "quillbox-mcp 已启动（profile={}，{tool_count} 工具），项目：{}",
            server.profile(),
            r.display()
        ),
        None => eprintln!(
            "quillbox-mcp 已启动（profile={}，{tool_count} 工具），但未发现 .quillbox（可用 --path 指定项目目录）",
            server.profile()
        ),
    }

    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(resp) = server.handle_line(&line) {
            if writeln!(out, "{resp}").is_err() {
                break;
            }
            let _ = out.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn parse_with(args: &[&str], envs: &[(&str, &str)]) -> LaunchOptions {
        let map: HashMap<String, String> = envs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        parse_launch_args_with_env(
            args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            move |k| map.get(k).cloned(),
        )
    }

    #[test]
    fn defaults_match_core_and_8000() {
        let o = parse_with(&[], &[]);
        assert_eq!(o.profile, "core");
        assert_eq!(o.max_return_tokens, 8000);
        assert_eq!(o.explicit, None);
        assert!(!o.schema_stats && !o.json_flag && !o.help && !o.version);
        assert!(o.warnings.is_empty());
    }

    #[test]
    fn cli_overrides_env_and_env_fallbacks() {
        let o = parse_with(
            &["--profile", "readonly", "--max-return-tokens", "3000", "--path", "/tmp/x"],
            &[
                ("QUILLBOX_MCP_PROFILE", "full"),
                ("QUILLBOX_MCP_MAX_RETURN_TOKENS", "9000"),
            ],
        );
        assert_eq!(o.profile, "readonly");
        assert_eq!(o.max_return_tokens, 3000);
        assert_eq!(o.explicit, Some(PathBuf::from("/tmp/x")));

        let e = parse_with(
            &[],
            &[
                ("QUILLBOX_MCP_PROFILE", "full"),
                ("QUILLBOX_MCP_MAX_RETURN_TOKENS", "4500"),
            ],
        );
        assert_eq!(e.profile, "full");
        assert_eq!(e.max_return_tokens, 4500);
    }

    #[test]
    fn invalid_numbers_ignored_and_unknown_profile_recorded() {
        let o = parse_with(
            &["--profile", "weird", "--max-return-tokens", "abc"],
            &[("QUILLBOX_MCP_MAX_RETURN_TOKENS", "-5")],
        );
        assert_eq!(o.profile, "weird");
        assert_eq!(normalize_profile(&o.profile), "core");
        assert_eq!(o.max_return_tokens, 8000);
        assert_eq!(o.warnings.len(), 3);

        // all 模式仅用于账本，不视为未知 profile
        let all = parse_with(&["--schema-stats", "--profile", "all", "--json"], &[]);
        assert_eq!(all.profile, "all");
        assert!(all.schema_stats && all.json_flag);
        assert!(all.warnings.is_empty());
    }

    #[test]
    fn positional_path_and_version_flags() {
        let o = parse_with(&["some/dir", "--version"], &[]);
        assert_eq!(o.explicit, Some(PathBuf::from("some/dir")));
        assert!(o.version);
    }
}
