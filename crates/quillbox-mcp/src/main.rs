//! `quillbox-mcp` 入口：stdio 上一行一条 JSON-RPC 消息。
//!
//! 用法：`quillbox-mcp [--path <项目目录>]`；缺省时从当前目录向上发现 `.quillbox`。
//! stdout 只输出协议消息，诊断信息走 stderr。

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use quillbox_mcp::Server;

fn main() {
    let mut explicit: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--path" {
            explicit = args.next().map(PathBuf::from);
        } else if a == "--version" || a == "-V" {
            println!("quillbox-mcp {}", env!("CARGO_PKG_VERSION"));
            return;
        } else if a == "--help" || a == "-h" {
            eprintln!("用法：quillbox-mcp [--path <项目目录>]（stdio JSON-RPC 2.0，MCP tools 协议）");
            return;
        } else if !a.starts_with('-') {
            explicit = Some(PathBuf::from(a));
        }
    }

    let server = Server::discover(explicit.as_deref());
    match server.root() {
        Some(r) => eprintln!("quillbox-mcp 已启动，项目：{}", r.display()),
        None => eprintln!("quillbox-mcp 已启动，但未发现 .quillbox（可用 --path 指定项目目录）"),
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
