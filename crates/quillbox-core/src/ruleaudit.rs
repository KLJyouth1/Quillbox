//! 跨工具规则文件加载 / 遮蔽 / 预算 / 冲突静态审计与回执矩阵。
//!
//! 诚实边界（R1）：
//! - 本模块只做静态规则推演（按各工具公开文档的加载规则估算），绝不伪装成 harness 运行时抓包。
//! - 所有 matrix 行的 `basis` 固定为 `"static_rule_simulation"`，报告 `basis_note` 明确提示用 `/context` 或会话回执复核。
//! - 不编造“CLAUDE.local.md 官方静默遮蔽主文件”等未经官方确认的传闻：如实说明其为追加层及可能的团队行为漂移。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::context::estimate_tokens;
use crate::error::Result;
use crate::frontmatter::Frontmatter;
use crate::layout::rel_path;
use crate::project::Project;

const CODEX_MAX_BYTES: usize = 32_768;
const WINDSURF_DEVIN_MAX_CHARS: usize = 12_000;
const OVERSIZED_TOKEN_HINT: usize = 2_000;
const MAX_WALK_DEPTH: usize = 4;

const SKIP_DIRS: [&str; 10] = [
    ".git",
    "node_modules",
    "target",
    ".quillbox",
    "dist",
    "build",
    ".venv",
    ".idea",
    "__pycache__",
    ".next",
];

const ALLOWED_DOT_DIRS: [&str; 6] = [
    ".cursor",
    ".windsurf",
    ".devin",
    ".claude",
    ".github",
    ".qoder",
];

const BASIS_NOTE_CORE: &str =
    "本矩阵为静态规则推演（按各工具公开加载规则估算），非 harness 运行时抓包；运行时以各工具 /context 或会话回执复核。";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RuleFileInfo {
    pub path: String,
    pub tool: String,
    pub bytes: u64,
    pub est_tokens: usize,
    pub is_symlink: bool,
    pub symlink_text_fallback: bool,
    pub imports: Vec<String>,
    pub import_targets_missing: Vec<String>,
    pub globs: Vec<String>,
    pub always_apply: bool,
    pub mentions_agents_md: bool,
    pub line_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RuleMatrixRow {
    pub rule_file: String,
    pub tool: String,
    pub status: String,
    pub budget_bytes: usize,
    pub effective_bytes: usize,
    pub est_tokens: usize,
    pub basis: String,
    pub issues: Vec<String>,
    pub evidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RuleAuditReport {
    pub ok: bool,
    pub files: Vec<RuleFileInfo>,
    pub matrix: Vec<RuleMatrixRow>,
    pub conflicts: Vec<String>,
    pub suggestions: Vec<String>,
    pub total_resident_tokens_estimate: usize,
    pub basis_note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuleKind {
    Agents,
    Claude,
    ClaudeLocal,
    CursorLegacy,
    CursorMdc,
    Windsurf,
    Devin,
    Gemini,
    Cline,
    Copilot,
}

impl RuleKind {
    fn primary_tool(self) -> &'static str {
        match self {
            RuleKind::Agents => "codex",
            RuleKind::Claude | RuleKind::ClaudeLocal => "claude",
            RuleKind::CursorLegacy | RuleKind::CursorMdc => "cursor",
            RuleKind::Windsurf => "windsurf",
            RuleKind::Devin => "devin",
            RuleKind::Gemini => "gemini",
            RuleKind::Cline => "cline",
            RuleKind::Copilot => "copilot",
        }
    }
}

struct ScannedRule {
    kind: RuleKind,
    info: RuleFileInfo,
    char_count: usize,
    has_description: bool,
}

pub fn audit_rules(p: &Project) -> Result<RuleAuditReport> {
    let walker = WalkDir::new(&p.root)
        .max_depth(MAX_WALK_DEPTH)
        .into_iter()
        .filter_entry(|e| {
            if !e.file_type().is_dir() {
                return true;
            }
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name().to_str().unwrap_or_default();
            if SKIP_DIRS.contains(&name) {
                return false;
            }
            if name.starts_with('.') {
                return ALLOWED_DOT_DIRS.contains(&name);
            }
            true
        });

    let mut abs_by_rel: BTreeMap<String, PathBuf> = BTreeMap::new();
    for entry in walker {
        let Ok(entry) = entry else { continue };
        let ft = entry.file_type();
        if !ft.is_file() && !ft.is_symlink() {
            continue;
        }
        let abs = entry.path();
        let rel = rel_path(&p.root, abs);
        if classify_rule_path(&rel).is_some() {
            abs_by_rel.insert(rel, abs.to_path_buf());
        }
    }

    let mut scanned: BTreeMap<String, ScannedRule> = BTreeMap::new();
    let mut files: Vec<RuleFileInfo> = Vec::new();

    for (rel, abs) in &abs_by_rel {
        let Some(kind) = classify_rule_path(rel) else {
            continue;
        };
        let Ok(raw_bytes) = fs::read(abs) else {
            continue;
        };
        let text = String::from_utf8_lossy(&raw_bytes).into_owned();
        let is_symlink = fs::symlink_metadata(abs)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let symlink_text_fallback = detect_symlink_text_fallback(abs, raw_bytes.len(), &text);

        let imports = parse_imports(&text);
        let mut import_targets_missing = Vec::new();
        for imp in &imports {
            if !import_target_exists(abs, imp) {
                import_targets_missing.push(imp.clone());
            }
        }

        let (globs, always_apply, has_description) = if kind == RuleKind::CursorMdc {
            let (fm, _) = Frontmatter::parse(&text);
            let mut g = parse_mdc_globs(&text, &fm);
            g.sort();
            g.dedup();
            let aa = fm
                .get_text("alwaysApply")
                .map(|v| v.trim().eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            let desc = fm
                .get_text("description")
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            (g, aa, desc)
        } else {
            (Vec::new(), false, false)
        };

        let bytes = raw_bytes.len() as u64;
        let info = RuleFileInfo {
            path: rel.clone(),
            tool: kind.primary_tool().to_string(),
            bytes,
            est_tokens: estimate_tokens(&text),
            is_symlink,
            symlink_text_fallback,
            imports,
            import_targets_missing,
            globs,
            always_apply,
            mentions_agents_md: text.contains("AGENTS.md"),
            line_count: text.lines().count(),
        };
        files.push(info.clone());
        scanned.insert(
            rel.clone(),
            ScannedRule {
                kind,
                info,
                char_count: text.chars().count(),
                has_description,
            },
        );
    }

    files.sort_by(|a, b| a.path.cmp(&b.path));

    let mut matrix: Vec<RuleMatrixRow> = Vec::new();
    let mut conflicts: Vec<String> = Vec::new();
    let mut suggestions: Vec<String> = Vec::new();
    let mut total_resident_tokens_estimate = 0usize;
    let mut cross_project_always_conflict = false;

    let root_claude = scanned.get("CLAUDE.md");
    let root_agents = scanned.get("AGENTS.md");

    // ── Codex / AGENTS.md 祖先链预算 ──
    for item in scanned.values().filter(|s| s.kind == RuleKind::Agents) {
        let chain_bytes = agents_chain_bytes(&scanned, &item.info.path);
        let chain_over = chain_bytes > CODEX_MAX_BYTES;
        let mut issues = Vec::new();
        if item.info.symlink_text_fallback {
            issues.push("疑似 Windows 符号链接检出为纯文本路径（symlink_text_fallback）：harness 只会读到一行文件名文本，不会加载真实规则".to_string());
        }
        if chain_over {
            issues.push(format!(
                "AGENTS.md 祖先链合计 {chain_bytes} 字节超过 Codex 默认 project_doc_max_bytes={CODEX_MAX_BYTES}（32 KiB），超出部分静默截断且终端无提示"
            ));
        }
        if !item.info.import_targets_missing.is_empty() {
            issues.push(format!(
                "@import 目标不存在：{}",
                item.info.import_targets_missing.join("、")
            ));
        }
        if !item.info.imports.is_empty() {
            issues.push(
                "Codex 对 @import 支持有限（不保证展开 @ 引用，跨工具差异）：硬约束建议直接内联进 AGENTS.md"
                    .to_string(),
            );
        }
        if item.info.est_tokens > OVERSIZED_TOKEN_HINT {
            issues.push(format!(
                "规则估算 {} tokens 超过工程建议上限 {}（常驻税每轮重复支付）",
                item.info.est_tokens, OVERSIZED_TOKEN_HINT
            ));
        }

        let status = pick_worst(&[
            item.info
                .symlink_text_fallback
                .then_some("symlink_text"),
            chain_over.then_some("truncated"),
            (!item.info.import_targets_missing.is_empty()).then_some("broken_import"),
            (item.info.est_tokens > OVERSIZED_TOKEN_HINT).then_some("oversized"),
            Some("loaded"),
        ]);

        let effective_bytes = chain_bytes.min(CODEX_MAX_BYTES);
        let nested_note = if item.info.path == "AGENTS.md" {
            let nested_count = scanned
                .values()
                .filter(|s| s.kind == RuleKind::Agents && s.info.path != "AGENTS.md")
                .count();
            if nested_count > 0 {
                format!("；另检出 {nested_count} 个嵌套 AGENTS.md 各有独立祖先链预算")
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        matrix.push(RuleMatrixRow {
            rule_file: item.info.path.clone(),
            tool: "codex".to_string(),
            status: status.to_string(),
            budget_bytes: CODEX_MAX_BYTES,
            effective_bytes,
            est_tokens: item.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence: format!(
                "AGENTS.md 祖先链合计 {} 字节（本文件 {} 字节），有效计入预算内 {} 字节 / 上限 32768 字节{nested_note}",
                chain_bytes, item.info.bytes, effective_bytes
            ),
        });
    }

    // ── Claude Code 加载矩阵 ──
    if let Some(rc) = root_claude {
        let mut issues = Vec::new();
        if rc.info.symlink_text_fallback {
            issues.push("文件内容是目标路径纯文本而非真实规则（疑似符号链接检出失败）".to_string());
        }
        if !rc.info.import_targets_missing.is_empty() {
            issues.push(format!(
                "CLAUDE.md 的 @import 目标不存在：{}（断链导入导致对应规则块静默缺失）",
                rc.info.import_targets_missing.join("、")
            ));
        }
        if rc.info.est_tokens > OVERSIZED_TOKEN_HINT {
            issues.push(format!(
                "常驻规则估算 {} tokens 超过工程建议上限 {}（常驻税每轮重复支付且稀释注意力）",
                rc.info.est_tokens, OVERSIZED_TOKEN_HINT
            ));
        }
        let status = pick_worst(&[
            rc.info.symlink_text_fallback.then_some("symlink_text"),
            (!rc.info.import_targets_missing.is_empty()).then_some("broken_import"),
            (rc.info.est_tokens > OVERSIZED_TOKEN_HINT).then_some("oversized"),
            Some("loaded"),
        ]);
        matrix.push(RuleMatrixRow {
            rule_file: rc.info.path.clone(),
            tool: "claude".to_string(),
            status: status.to_string(),
            budget_bytes: 0,
            effective_bytes: rc.info.bytes as usize,
            est_tokens: rc.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence: format!(
                "Claude Code 启动加载根 CLAUDE.md；共解析 {} 个 @import（缺失 {} 个）",
                rc.info.imports.len(),
                rc.info.import_targets_missing.len()
            ),
        });
    }

    if let Some(ra) = root_agents {
        let mut issues = Vec::new();
        if ra.info.symlink_text_fallback {
            issues.push("AGENTS.md 文件内容是纯文本目标路径（疑似符号链接检出失败）".to_string());
        }
        let mut status = "loaded";
        if let Some(rc) = root_claude {
            let referenced = rc.info.mentions_agents_md
                || rc
                    .info
                    .imports
                    .iter()
                    .any(|imp| imp.contains("AGENTS.md"));
            if !referenced {
                status = "unreferenced";
                issues.push(
                    "双文件仓库中 AGENTS.md 未被 CLAUDE.md 引用/@导入，Claude 默认只读 CLAUDE.md，红线形同虚设；建议 CLAUDE.md 加 @AGENTS.md 硬导入"
                        .to_string(),
                );
            }
        } else {
            issues.push(
                "当前只有 AGENTS.md 没有 CLAUDE.md：不同 Claude Code 版本对 AGENTS.md 直接加载支持不一，建议补薄 CLAUDE.md 首行写 @AGENTS.md"
                    .to_string(),
            );
        }
        matrix.push(RuleMatrixRow {
            rule_file: ra.info.path.clone(),
            tool: "claude".to_string(),
            status: (if ra.info.symlink_text_fallback {
                "symlink_text"
            } else {
                status
            })
            .to_string(),
            budget_bytes: 0,
            effective_bytes: ra.info.bytes as usize,
            est_tokens: ra.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence: match root_claude {
                Some(rc) => {
                    let referenced = rc.info.mentions_agents_md
                        || rc.info.imports.iter().any(|i| i.contains("AGENTS.md"));
                    if referenced {
                        format!("被根 CLAUDE.md 引用/@导入（mentions_agents_md={}）", rc.info.mentions_agents_md)
                    } else {
                        "根 CLAUDE.md 存在，但既未提及 AGENTS.md 也未 @AGENTS.md 导入".to_string()
                    }
                }
                None => "未发现根 CLAUDE.md（仅有 AGENTS.md）".to_string(),
            },
        });
    }

    // CLAUDE.local.md 与嵌套 CLAUDE.md
    for item in scanned.values().filter(|s| s.kind == RuleKind::ClaudeLocal) {
        let mut issues = vec![
            "CLAUDE.local.md 是本地私有追加层（不入 git）：官方语义为叠加注入而非替换主文件；团队规则与个人覆盖混写可能导致行为与团队不一致（不夸大为“静默遮蔽主文件”）"
                .to_string(),
        ];
        if item.info.symlink_text_fallback {
            issues.push("疑似符号链接检出为纯文本路径".to_string());
        }
        if !item.info.import_targets_missing.is_empty() {
            issues.push(format!(
                "@import 目标缺失：{}",
                item.info.import_targets_missing.join("、")
            ));
        }
        let status = pick_worst(&[
            item.info.symlink_text_fallback.then_some("symlink_text"),
            (!item.info.import_targets_missing.is_empty()).then_some("broken_import"),
            Some("loaded"),
        ]);
        matrix.push(RuleMatrixRow {
            rule_file: item.info.path.clone(),
            tool: "claude".to_string(),
            status: status.to_string(),
            budget_bytes: 0,
            effective_bytes: item.info.bytes as usize,
            est_tokens: item.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence: "存在 CLAUDE.local.md：Claude Code 会连同 CLAUDE.md 一起注入当前用户会话".to_string(),
        });
    }

    for item in scanned
        .values()
        .filter(|s| s.kind == RuleKind::Claude && s.info.path != "CLAUDE.md")
    {
        let mut issues = Vec::new();
        if !item.info.import_targets_missing.is_empty() {
            issues.push(format!(
                "@import 目标缺失：{}",
                item.info.import_targets_missing.join("、")
            ));
        }
        if item.info.symlink_text_fallback {
            issues.push("疑似符号链接检出为纯文本路径".to_string());
        }
        let status = pick_worst(&[
            item.info.symlink_text_fallback.then_some("symlink_text"),
            (!item.info.import_targets_missing.is_empty()).then_some("broken_import"),
            Some("loaded"),
        ]);
        matrix.push(RuleMatrixRow {
            rule_file: item.info.path.clone(),
            tool: "claude".to_string(),
            status: status.to_string(),
            budget_bytes: 0,
            effective_bytes: item.info.bytes as usize,
            est_tokens: item.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence: "子目录 CLAUDE.md：Claude Code 在访问该目录下文件时按需惰性加载（非会话启动常驻）".to_string(),
        });
    }

    // ── Cursor 规则矩阵（.mdc + .cursorrules + AGENTS.md） ──
    let mdc_count = scanned.values().filter(|s| s.kind == RuleKind::CursorMdc).count();
    let legacy_rules: Vec<&ScannedRule> = scanned
        .values()
        .filter(|s| s.kind == RuleKind::CursorLegacy)
        .collect();

    for item in scanned.values().filter(|s| s.kind == RuleKind::CursorMdc) {
        if item.info.always_apply {
            total_resident_tokens_estimate += item.info.est_tokens;
        }
        let mut issues = Vec::new();
        if item.info.symlink_text_fallback {
            issues.push("疑似符号链接检出为纯文本路径，规则未真实加载".to_string());
        }
        if !item.info.import_targets_missing.is_empty() {
            issues.push(format!(
                "@import 目标缺失：{}",
                item.info.import_targets_missing.join("、")
            ));
        }
        if item.info.always_apply && !item.info.globs.is_empty() {
            issues.push(
                "同时设置 alwaysApply: true 与 globs：Cursor 的 Always 规则忽略 globs 全仓库常驻注入，globs 形同虚设且易跨项目串味"
                    .to_string(),
            );
        }
        if !item.info.always_apply && item.info.globs.is_empty() && !item.has_description {
            issues.push("未开启 alwaysApply、未配 globs、也未写 description：规则可能长期不被注入".to_string());
        }

        let status = pick_worst(&[
            item.info.symlink_text_fallback.then_some("symlink_text"),
            (!item.info.import_targets_missing.is_empty()).then_some("broken_import"),
            Some("loaded"),
        ]);
        let evidence = if item.info.always_apply {
            format!(
                "alwaysApply: true → 常驻 Always 规则，每轮注入（估算 {} tokens，已计入常驻合计）",
                item.info.est_tokens
            )
        } else if !item.info.globs.is_empty() {
            format!(
                "按 glob 注入: {}（alwaysApply 未开启，命中文件才加载，非全量常驻）",
                item.info.globs.join(", ")
            )
        } else if item.has_description {
            "alwaysApply=false 且 globs 为空，但有 description：属于 Agent Requested 按需拉取规则（非每轮常驻）".to_string()
        } else {
            "无有效触发条件（alwaysApply=false、globs 空、description 缺失）".to_string()
        };

        matrix.push(RuleMatrixRow {
            rule_file: item.info.path.clone(),
            tool: "cursor".to_string(),
            status: status.to_string(),
            budget_bytes: 0,
            effective_bytes: item.info.bytes as usize,
            est_tokens: item.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence,
        });
    }

    for lr in &legacy_rules {
        total_resident_tokens_estimate += lr.info.est_tokens;
        let mut issues = Vec::new();
        if mdc_count > 0 {
            let msg = format!(
                "新旧规则并存：{} 与 {} 个 .cursor/rules/*.mdc 同时存在，可能重复注入或口径冲突",
                lr.info.path, mdc_count
            );
            issues.push(msg.clone());
            push_unique(&mut conflicts, format!(
                "{msg}；建议迁移合并到 .cursor/rules 后移除 .cursorrules"
            ));
            push_unique(
                &mut suggestions,
                "将旧版 .cursorrules 内容拆分为 .cursor/rules/*.mdc 并设置合适 globs/alwaysApply，然后删除 .cursorrules 避免双份注入"
                    .to_string(),
            );
        }
        if lr.info.symlink_text_fallback {
            issues.push("疑似符号链接检出为纯文本路径".to_string());
        }
        if !lr.info.import_targets_missing.is_empty() {
            issues.push(format!(
                "@import 目标缺失：{}",
                lr.info.import_targets_missing.join("、")
            ));
        }
        let status = pick_worst(&[
            lr.info.symlink_text_fallback.then_some("symlink_text"),
            (!lr.info.import_targets_missing.is_empty()).then_some("broken_import"),
            Some("loaded"),
        ]);
        matrix.push(RuleMatrixRow {
            rule_file: lr.info.path.clone(),
            tool: "cursor".to_string(),
            status: status.to_string(),
            budget_bytes: 0,
            effective_bytes: lr.info.bytes as usize,
            est_tokens: lr.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence: format!(
                "旧版 .cursorrules 为常驻 Always 规则：默认每轮全量注入（估算 {} tokens，已计入常驻合计）",
                lr.info.est_tokens
            ),
        });
    }

    // Cursor 视角的 AGENTS.md 与 monorepo 全量加载风险
    if let Some(ra) = root_agents {
        let nested_agents: Vec<&ScannedRule> = scanned
            .values()
            .filter(|s| s.kind == RuleKind::Agents && s.info.path != "AGENTS.md")
            .collect();
        let nested_bytes: u64 = nested_agents.iter().map(|s| s.info.bytes).sum();
        let nested_tokens: usize = nested_agents.iter().map(|s| s.info.est_tokens).sum();
        let mut issues = Vec::new();
        if nested_agents.len() >= 2 {
            issues.push(format!(
                "monorepo 全量加载风险：检测到 {} 个嵌套 AGENTS.md（嵌套合计 {} 字节 / 估算 {} tokens）；Cursor 不同版本对嵌套 AGENTS.md 加载策略不同，若全量合并加载将显著增加常驻开销",
                nested_agents.len(),
                nested_bytes,
                nested_tokens
            ));
            push_unique(
                &mut suggestions,
                format!(
                    "仓库有 {} 个嵌套 AGENTS.md：建议把子模块专属约束放进各工具的 glob 规则或按需 Skills，避免不同版本客户端把全部嵌套 AGENTS.md 一股脑塞进上下文",
                    nested_agents.len()
                ),
            );
        }
        matrix.push(RuleMatrixRow {
            rule_file: ra.info.path.clone(),
            tool: "cursor".to_string(),
            status: (if ra.info.symlink_text_fallback {
                "symlink_text"
            } else {
                "loaded"
            })
            .to_string(),
            budget_bytes: 0,
            effective_bytes: ra.info.bytes as usize,
            est_tokens: ra.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence: format!(
                "静态估算：Cursor 不同版本对 AGENTS.md（根与嵌套）加载策略不同；根 AGENTS.md {} 字节，嵌套 AGENTS.md {} 个（共 {} 字节），本行不计入 Cursor Always 常驻合计",
                ra.info.bytes,
                nested_agents.len(),
                nested_bytes
            ),
        });
    }

    // Cursor Always 串味 / monorepo 叠加冲突判定
    let monorepo_subdirs = detect_monorepo_subdirs(&p.root);
    let is_monorepo = monorepo_subdirs.len() >= 2;
    for item in scanned.values().filter(|s| s.kind == RuleKind::CursorMdc) {
        if item.info.always_apply && has_specific_dir_glob(&item.info.globs) {
            cross_project_always_conflict = true;
            push_unique(
                &mut conflicts,
                format!(
                    "跨项目 Always 串味：{} 设置 alwaysApply: true 却带目录型 globs={:?}——Cursor Always 规则忽略 globs 全仓库常驻注入，会把其它子模块规则强加到所有代码上（建议改为 alwaysApply: false 按 glob 注入，或只保留全局红线）",
                    item.info.path, item.info.globs
                ),
            );
            push_unique(
                &mut suggestions,
                format!(
                    "将 {} 的 alwaysApply 改为 false（让它按 globs 注入对应目录），或从 Always 规则中剥离特定子模块路径约束",
                    item.info.path
                ),
            );
        }
    }
    let always_mdc_count = scanned
        .values()
        .filter(|s| s.kind == RuleKind::CursorMdc && s.info.always_apply)
        .count();
    let always_total_count = always_mdc_count + legacy_rules.len();
    if (is_monorepo && always_total_count >= 2) || total_resident_tokens_estimate > 10_000 {
        cross_project_always_conflict = true;
        push_unique(
            &mut conflicts,
            format!(
                "Cursor 常驻 Always 规则叠加过重：共 {always_total_count} 条 Always/legacy 规则常驻，合计估算约 {total_resident_tokens_estimate} tokens（monorepo 检测={is_monorepo}，检测到 {} 个子模块目录：{}）。全部 Always 规则跨所有子项目无差别注入，稀释注意力并带来巨额常驻税（参考社区 600k 规则常驻教训）",
                monorepo_subdirs.len(),
                monorepo_subdirs.join("、")
            ),
        );
        push_unique(
            &mut suggestions,
            "收敛 Cursor Always 规则：只留全仓库通用红线（建议合计 ≤ 4000 tokens），模块级规则改 alwaysApply: false + globs 按需注入".to_string(),
        );
    }

    // ── Windsurf / Devin 单文件 12000 字符上限 ──
    for item in scanned.values().filter(|s| matches!(s.kind, RuleKind::Windsurf | RuleKind::Devin)) {
        let tool = if item.kind == RuleKind::Windsurf { "windsurf" } else { "devin" };
        let over_chars = item.char_count > WINDSURF_DEVIN_MAX_CHARS;
        let mut issues = Vec::new();
        if item.info.symlink_text_fallback {
            issues.push("疑似符号链接检出为纯文本路径".to_string());
        }
        if over_chars {
            issues.push(format!(
                "文件共 {} 字符，超过官方单文件 12000 字符上限，超出部分会被截断（尾部规则可能从未生效）",
                item.char_count
            ));
        }
        if !item.info.import_targets_missing.is_empty() {
            issues.push(format!(
                "@import 目标缺失：{}",
                item.info.import_targets_missing.join("、")
            ));
        }
        let status = pick_worst(&[
            item.info.symlink_text_fallback.then_some("symlink_text"),
            over_chars.then_some("truncated"),
            (!item.info.import_targets_missing.is_empty()).then_some("broken_import"),
            Some("loaded"),
        ]);
        let effective_bytes = if over_chars {
            (item.info.bytes as usize).min(WINDSURF_DEVIN_MAX_CHARS)
        } else {
            item.info.bytes as usize
        };
        matrix.push(RuleMatrixRow {
            rule_file: item.info.path.clone(),
            tool: tool.to_string(),
            status: status.to_string(),
            budget_bytes: WINDSURF_DEVIN_MAX_CHARS,
            effective_bytes,
            est_tokens: item.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence: format!(
                "{tool} 官方单文件规则上限为 12000 字符（字符数非字节数）：当前 {} 字符 / {} 字节{}",
                item.char_count,
                item.info.bytes,
                if over_chars { "，已超 12000 字符硬预算被截断" } else { "，未超 12000 字符上限" }
            ),
        });
    }

    // ── 其余扫描到的工具规则（GEMINI.md / .clinerules / copilot-instructions.md） ──
    for item in scanned.values().filter(|s| {
        matches!(s.kind, RuleKind::Gemini | RuleKind::Cline | RuleKind::Copilot)
    }) {
        let mut issues = Vec::new();
        if item.info.symlink_text_fallback {
            issues.push("疑似符号链接检出为纯文本路径".to_string());
        }
        if !item.info.import_targets_missing.is_empty() {
            issues.push(format!(
                "@import 目标缺失：{}",
                item.info.import_targets_missing.join("、")
            ));
        }
        let status = pick_worst(&[
            item.info.symlink_text_fallback.then_some("symlink_text"),
            (!item.info.import_targets_missing.is_empty()).then_some("broken_import"),
            Some("loaded"),
        ]);
        let conv = match item.kind {
            RuleKind::Gemini => "Gemini CLI 仓库级上下文文件 GEMINI.md（@ 导入语法与 Claude/Codex 不完全一致）",
            RuleKind::Cline => "Cline 规则文件 .clinerules",
            RuleKind::Copilot => "GitHub Copilot 仓库级指令 .github/copilot-instructions.md",
            _ => "规则文件",
        };
        matrix.push(RuleMatrixRow {
            rule_file: item.info.path.clone(),
            tool: item.kind.primary_tool().to_string(),
            status: status.to_string(),
            budget_bytes: 0,
            effective_bytes: item.info.bytes as usize,
            est_tokens: item.info.est_tokens,
            basis: "static_rule_simulation".to_string(),
            issues,
            evidence: format!("{conv}：按客户端公开约定静态估算会被加载"),
        });
    }

    matrix.sort_by(|a, b| {
        a.tool
            .cmp(&b.tool)
            .then_with(|| a.rule_file.cmp(&b.rule_file))
    });

    // 汇总建议与 ok
    let has_status = |st: &str| matrix.iter().any(|r| r.status == st);
    if has_status("unreferenced") {
        push_unique(
            &mut suggestions,
            "在根 CLAUDE.md 首行加入 `@AGENTS.md` 硬导入，确保 Claude 与 Codex 共用同一套红线（消除双文件静默失效）".to_string(),
        );
    }
    if has_status("broken_import") {
        push_unique(
            &mut suggestions,
            "修复或删除不存在的 @import 目标文件；建议规则文件内只用指向仓库内真实文件的相对 @ 导入".to_string(),
        );
    }
    if has_status("symlink_text") {
        push_unique(
            &mut suggestions,
            "Windows 下符号链接被检出为纯文本路径：开启系统开发者模式、设置 git config core.symlinks true 后重新检出，或直接保存真实文件内容".to_string(),
        );
    }
    if has_status("oversized") {
        push_unique(
            &mut suggestions,
            "把流程/长示例移入 Quillbox 按需检索或 Skills，规则文件只留精简约束+一行指针".to_string(),
        );
    }
    if has_status("truncated") {
        push_unique(
            &mut suggestions,
            "把超长规则压缩到硬预算内（Codex AGENTS.md 祖先链 ≤ 32768 字节 / Windsurf·Devin 单文件 ≤ 12000 字符），低频细则拆到按需加载的规则或 Quillbox 检索".to_string(),
        );
    }
    if suggestions.is_empty() {
        suggestions.push(
            "规则加载矩阵静态检查通过：建议保持一处维护、他处用 @import 引用同一事实源，避免多份复制后口径漂移".to_string(),
        );
    }

    let hard_bad_matrix = matrix.iter().any(|r| {
        matches!(
            r.status.as_str(),
            "broken_import" | "symlink_text" | "truncated" | "unreferenced"
        )
    });
    let ok = !hard_bad_matrix && !cross_project_always_conflict;

    let basis_note = format!(
        "{BASIS_NOTE_CORE} 其中 total_resident_tokens_estimate 汇总 Cursor Always（alwaysApply: true）与旧版 .cursorrules 常驻规则的 token 估算合计。"
    );

    Ok(RuleAuditReport {
        ok,
        files,
        matrix,
        conflicts,
        suggestions,
        total_resident_tokens_estimate,
        basis_note,
    })
}

// ── 解析辅助 ────────────────────────────────────────────────────────────────

fn classify_rule_path(rel: &str) -> Option<RuleKind> {
    let norm = rel.replace('\\', "/");
    let segs: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    let name = segs.last().copied().unwrap_or("");
    let parent_dirs = if segs.is_empty() { &[][..] } else { &segs[..segs.len() - 1] };

    let in_dir_pair = |dot: &str, sub: &str| {
        parent_dirs
            .windows(2)
            .any(|w| w[0] == dot && w[1] == sub)
    };

    match name {
        "AGENTS.md" => Some(RuleKind::Agents),
        "CLAUDE.md" => Some(RuleKind::Claude),
        "CLAUDE.local.md" => Some(RuleKind::ClaudeLocal),
        ".cursorrules" => Some(RuleKind::CursorLegacy),
        "GEMINI.md" => Some(RuleKind::Gemini),
        ".clinerules" => Some(RuleKind::Cline),
        "copilot-instructions.md" if parent_dirs.last().copied() == Some(".github") => {
            Some(RuleKind::Copilot)
        }
        _ if name.ends_with(".mdc") && in_dir_pair(".cursor", "rules") => Some(RuleKind::CursorMdc),
        _ if name.ends_with(".md") && in_dir_pair(".windsurf", "rules") => Some(RuleKind::Windsurf),
        _ if name.ends_with(".md") && in_dir_pair(".devin", "rules") => Some(RuleKind::Devin),
        _ => None,
    }
}

/// Windows 下符号链接常退化为「只有目标相对路径一行文本」的普通文件。
fn detect_symlink_text_fallback(abs: &Path, bytes_len: usize, text: &str) -> bool {
    if bytes_len >= 260 {
        return false;
    }
    let t = text.trim();
    if t.is_empty() || t.contains('\n') || t.contains('\r') {
        return false;
    }
    // 不含空格，像文件名/相对路径（带扩展名或分隔符），且指向同目录下另一个真实存在的文件
    if t.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    let looks_path = lower.contains(".md")
        || lower.contains(".txt")
        || t.contains('/')
        || t.contains('\\');
    if !looks_path {
        return false;
    }
    let Some(parent) = abs.parent() else {
        return false;
    };
    let candidate = parent.join(t);
    let target_name = candidate.file_name();
    let self_name = abs.file_name();
    candidate.is_file() && target_name.is_some() && target_name != self_name
}

fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_tick = false;
    for ch in line.chars() {
        if ch == '`' {
            in_tick = !in_tick;
            continue;
        }
        if !in_tick {
            out.push(ch);
        }
    }
    out
}

/// 解析 `@path` 导入：跳过围栏代码块、行内反引号代码、HTML 注释开头行与邮箱。
fn parse_imports(text: &str) -> Vec<String> {
    let mut imports: Vec<String> = Vec::new();
    let mut in_fence = false;

    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || t.starts_with("<!--") {
            continue;
        }
        let cleaned = strip_inline_code(line);
        for (idx, _) in cleaned.match_indices('@') {
            // 邮箱形式 user@domain 前一个字符为字母数字或下划线 → 跳过
            if idx > 0 {
                if let Some(prev) = cleaned[..idx].chars().next_back() {
                    if prev.is_alphanumeric() || prev == '_' {
                        continue;
                    }
                }
            }
            let rest = &cleaned[idx + 1..];
            let mut end = 0usize;
            for (off, ch) in rest.char_indices() {
                if ch.is_whitespace()
                    || matches!(
                        ch,
                        ',' | ';' | '，' | '。' | '；' | '）' | ')' | ']' | '}' | '"' | '\'' | '>' | '<'
                    )
                {
                    break;
                }
                end = off + ch.len_utf8();
            }
            if end == 0 {
                continue;
            }
            let raw_tok = &rest[..end];
            let tok = raw_tok.trim_end_matches(['.', ',', ';', ':', '*']);
            if tok.is_empty() || tok.starts_with('@') {
                continue;
            }
            let lower = tok.to_ascii_lowercase();
            let is_import = lower.ends_with(".md")
                || lower.ends_with(".mdc")
                || lower.ends_with(".txt")
                || tok.contains('/')
                || tok.contains('\\');
            if !is_import {
                continue;
            }
            if !imports.iter().any(|x| x == tok) {
                imports.push(tok.to_string());
            }
        }
    }
    imports
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn import_target_exists(rule_abs: &Path, imp: &str) -> bool {
    let resolved: PathBuf = if let Some(rest) = imp.strip_prefix("~/").or_else(|| imp.strip_prefix("~\\")) {
        match home_dir() {
            Some(h) => h.join(rest),
            None => return true, // 无法展开 HOME 时不武断报缺失
        }
    } else {
        let p = PathBuf::from(imp);
        if p.is_absolute() {
            p
        } else {
            match rule_abs.parent() {
                Some(parent) => parent.join(&p),
                None => p,
            }
        }
    };
    resolved.exists()
}

/// 解析 `.mdc` 的 `globs`：支持行内 `globs: a, b` / `globs: [a, b]` / 多行 `- ...` 列表。
fn parse_mdc_globs(text: &str, fm: &Frontmatter) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut lines = text.lines();
    let first = lines.next().unwrap_or("").trim_end();
    if first != "---" {
        return fm.get_list("globs");
    }
    let mut fm_lines = Vec::new();
    for line in lines {
        let t = line.trim_end();
        if t == "---" || t == "..." {
            break;
        }
        fm_lines.push(t);
    }

    let mut i = 0usize;
    while i < fm_lines.len() {
        let line = fm_lines[i];
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("globs:") {
            let val = rest.trim();
            if !val.is_empty() {
                for g in split_quoted_commas(val) {
                    if !g.is_empty() {
                        out.push(g);
                    }
                }
            } else {
                // 多行列表形式
                let mut j = i + 1;
                while j < fm_lines.len() {
                    let lt = fm_lines[j].trim();
                    if lt.is_empty() || lt.starts_with('#') {
                        j += 1;
                        continue;
                    }
                    if let Some(item) = lt.strip_prefix('-') {
                        let g = clean_glob_str(item);
                        if !g.is_empty() {
                            out.push(g);
                        }
                        j += 1;
                    } else {
                        break;
                    }
                }
            }
        }
        i += 1;
    }

    // 与 Frontmatter 的 get_list 结果合并去重
    for g in fm.get_list("globs") {
        if !g.is_empty() && !out.contains(&g) {
            out.push(g);
        }
    }
    out
}

fn split_quoted_commas(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in s.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch == ',' {
                    let g = clean_glob_str(&cur);
                    if !g.is_empty() {
                        out.push(g);
                    }
                    cur.clear();
                } else {
                    cur.push(ch);
                }
            }
        }
    }
    let g = clean_glob_str(&cur);
    if !g.is_empty() {
        out.push(g);
    }
    out
}

fn clean_glob_str(s: &str) -> String {
    let mut t = s.trim();
    if let Some(stripped) = t.strip_prefix('[') {
        t = stripped.trim_start();
    }
    if let Some(stripped) = t.strip_suffix(']') {
        t = stripped.trim_end();
    }
    t.trim_matches(|c| c == '"' || c == '\'' || c == ' ')
        .trim()
        .to_string()
}

fn has_specific_dir_glob(globs: &[String]) -> bool {
    for g in globs {
        for seg in g.split(['/', '\\']) {
            let s = seg.trim();
            if s.is_empty() || s == "**" || s == "." || s.starts_with('*') || s.starts_with('{') {
                continue;
            }
            // 形如 `src` / `packages` / `web` 这样的具体目录段（排除 `*.rs` 这类文件扩展段）
            if !s.contains('.') {
                return true;
            }
        }
    }
    false
}

fn detect_monorepo_subdirs(root: &Path) -> Vec<String> {
    const MANIFESTS: [&str; 5] = ["package.json", "Cargo.toml", "pyproject.toml", "go.mod", "pom.xml"];
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(root) else {
        return out;
    };
    for entry in rd.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
            continue;
        }
        if MANIFESTS.iter().any(|m| path.join(m).is_file()) {
            out.push(name);
        }
    }
    out.sort();
    out
}

fn agents_chain_bytes(scanned: &BTreeMap<String, ScannedRule>, rel: &str) -> usize {
    // rel 形如 "AGENTS.md" 或 "packages/web/AGENTS.md"：其所在目录的祖先目录集合（含根与自身目录）
    let dir = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let mut dirs: BTreeSet<String> = BTreeSet::new();
    dirs.insert(String::new());
    if !dir.is_empty() {
        let parts: Vec<&str> = dir.split('/').collect();
        for i in 1..=parts.len() {
            dirs.insert(parts[..i].join("/"));
        }
    }
    let mut sum = 0usize;
    for d in dirs {
        let key = if d.is_empty() {
            "AGENTS.md".to_string()
        } else {
            format!("{d}/AGENTS.md")
        };
        if let Some(item) = scanned.get(&key) {
            sum += item.info.bytes as usize;
        }
    }
    sum
}

fn status_rank(s: &str) -> u8 {
    match s {
        "symlink_text" => 0,
        "truncated" => 1,
        "unreferenced" => 2,
        "broken_import" => 3,
        "oversized" => 4,
        _ => 10,
    }
}

fn pick_worst(cands: &[Option<&'static str>]) -> &'static str {
    cands
        .iter()
        .filter_map(|c| *c)
        .min_by_key(|s| status_rank(s))
        .unwrap_or("loaded")
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project(name: &str) -> (std::path::PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-ruleaudit-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    fn row<'a>(rep: &'a RuleAuditReport, tool: &str, file: &str) -> Option<&'a RuleMatrixRow> {
        rep.matrix
            .iter()
            .find(|r| r.tool == tool && r.rule_file == file)
    }

    fn cleanup(root: &std::path::Path) {
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn dual_file_unreferenced_and_import_fix() {
        let (root, p) = temp_project("dual");
        fs::write(root.join("CLAUDE.md"), "# 团队规则\n\n不要直接删库。\n").unwrap();

        let rep = audit_rules(&p).unwrap();
        assert!(!rep.ok, "AGENTS.md 未被引用时 ok 应为 false");
        assert!(rep.basis_note.contains(BASIS_NOTE_CORE));
        let r = row(&rep, "claude", "AGENTS.md").unwrap();
        assert_eq!(r.status, "unreferenced");
        assert_eq!(r.basis, "static_rule_simulation");
        assert!(r.issues.iter().any(|i| i.contains("红线形同虚设")));
        let cl = row(&rep, "claude", "CLAUDE.md").unwrap();
        assert_eq!(cl.status, "loaded");
        // Codex 视角根 AGENTS.md 正常加载
        assert_eq!(row(&rep, "codex", "AGENTS.md").unwrap().status, "loaded");

        // CLAUDE.md 加入 @AGENTS.md 后恢复 loaded 且 ok=true
        fs::write(root.join("CLAUDE.md"), "@AGENTS.md\n\n# 团队规则\n\n不要直接删库。\n").unwrap();
        let rep2 = audit_rules(&p).unwrap();
        assert_eq!(row(&rep2, "claude", "AGENTS.md").unwrap().status, "loaded");
        assert!(rep2.ok, "issues={:?} conflicts={:?}", rep2.matrix, rep2.conflicts);
        let cl_info = rep2.files.iter().find(|f| f.path == "CLAUDE.md").unwrap();
        assert!(cl_info.imports.iter().any(|i| i == "AGENTS.md"));
        assert!(cl_info.import_targets_missing.is_empty());
        assert!(cl_info.mentions_agents_md);

        cleanup(&root);
    }

    #[test]
    fn codex_byte_budget_truncation_and_broken_import() {
        let (root, p) = temp_project("budget");
        let big = format!("# 规则\n\n{}\n", "a".repeat(34_000));
        fs::write(root.join("AGENTS.md"), big).unwrap();

        let rep = audit_rules(&p).unwrap();
        let r = row(&rep, "codex", "AGENTS.md").unwrap();
        assert_eq!(r.status, "truncated");
        assert_eq!(r.budget_bytes, 32_768);
        assert_eq!(r.effective_bytes, 32_768);
        assert!(r.issues.iter().any(|i| i.contains("静默截断")));
        assert!(!rep.ok);

        // 缩减 AGENTS.md，测试 @import 缺失断链
        fs::write(root.join("AGENTS.md"), "# 精简规则\n\n短小约束。\n").unwrap();
        fs::write(
            root.join("CLAUDE.md"),
            "@AGENTS.md\n@rules/missing-deep.md\n\n# 规则\n\n参考 `@not-an-import.md` 与邮箱 a@b.com。\n\n```\n@fenced-code.md\n```\n",
        )
        .unwrap();
        let rep2 = audit_rules(&p).unwrap();
        let cl_info = rep2.files.iter().find(|f| f.path == "CLAUDE.md").unwrap();
        assert_eq!(cl_info.import_targets_missing, vec!["rules/missing-deep.md".to_string()]);
        assert!(!cl_info.imports.iter().any(|i| i.contains("not-an-import")), "{:?}", cl_info.imports);
        assert!(!cl_info.imports.iter().any(|i| i.contains("fenced-code")));
        let cl_row = row(&rep2, "claude", "CLAUDE.md").unwrap();
        assert_eq!(cl_row.status, "broken_import");
        assert!(!rep2.ok);

        cleanup(&root);
    }

    #[test]
    fn symlink_text_fallback_detected() {
        let (root, p) = temp_project("symlink");
        // Project::init 已创建真实 AGENTS.md；把 CLAUDE.md 写成只有目标路径的纯文本（Windows symlink checkout 经典产物）
        fs::write(root.join("CLAUDE.md"), "AGENTS.md").unwrap();
        let rep = audit_rules(&p).unwrap();
        let info = rep.files.iter().find(|f| f.path == "CLAUDE.md").unwrap();
        assert!(info.symlink_text_fallback);
        assert!(!info.is_symlink);
        assert_eq!(row(&rep, "claude", "CLAUDE.md").unwrap().status, "symlink_text");
        assert!(!rep.ok);
        cleanup(&root);
    }

    #[test]
    fn cursor_mdc_frontmatter_globs_always_and_legacy_coexist() {
        let (root, p) = temp_project("cursor");
        fs::create_dir_all(root.join(".cursor/rules")).unwrap();
        fs::write(
            root.join(".cursor/rules/web.mdc"),
            "---\ndescription: Web 专属规则\nglobs:\n  - \"packages/web/**\"\nalwaysApply: true\n---\n\n# Web 规则\n\n组件必须用函数式。\n",
        )
        .unwrap();
        fs::write(
            root.join(".cursor/rules/rust.mdc"),
            "---\nglobs: \"**/*.rs\", \"src/**/*.rs\"\nalwaysApply: false\n---\n\n# Rust 规则\n\n禁止 unwrap。\n",
        )
        .unwrap();

        let rep = audit_rules(&p).unwrap();
        let web_info = rep.files.iter().find(|f| f.path.ends_with("web.mdc")).unwrap();
        assert_eq!(web_info.globs, vec!["packages/web/**".to_string()]);
        assert!(web_info.always_apply);

        let rust_info = rep.files.iter().find(|f| f.path.ends_with("rust.mdc")).unwrap();
        assert_eq!(rust_info.globs.len(), 2);
        assert!(rust_info.globs.contains(&"**/*.rs".to_string()));
        assert!(rust_info.globs.contains(&"src/**/*.rs".to_string()));
        assert!(!rust_info.always_apply);

        let web_row = row(&rep, "cursor", ".cursor/rules/web.mdc").unwrap();
        assert_eq!(web_row.status, "loaded");
        assert!(web_row.evidence.contains("alwaysApply: true"));
        let rust_row = row(&rep, "cursor", ".cursor/rules/rust.mdc").unwrap();
        assert_eq!(rust_row.status, "loaded");
        assert!(rust_row.evidence.contains("按 glob 注入: "));

        // Always + 目录型 globs → 跨项目串味冲突
        assert!(rep.conflicts.iter().any(|c| c.contains("跨项目 Always 串味")));
        assert!(!rep.ok);
        assert_eq!(rep.total_resident_tokens_estimate, web_info.est_tokens);

        // 加入 .cursorrules → 新旧并存冲突 + 计入常驻合计
        fs::write(root.join(".cursorrules"), "# 旧规则\n\n全部使用 tabs 缩进。\n").unwrap();
        let rep2 = audit_rules(&p).unwrap();
        assert!(rep2.conflicts.iter().any(|c| c.contains("新旧规则并存")));
        let legacy_info = rep2.files.iter().find(|f| f.path == ".cursorrules").unwrap();
        assert_eq!(
            rep2.total_resident_tokens_estimate,
            web_info.est_tokens + legacy_info.est_tokens
        );
        assert!(rep2.suggestions.iter().any(|s| s.contains(".cursorrules")));

        // 把 web.mdc 的 globs 去掉后只剩纯 Always，不再触发目录 glob 串味
        fs::write(
            root.join(".cursor/rules/web.mdc"),
            "---\nalwaysApply: true\n---\n\n# 全局 Web 约定\n\n函数式组件。\n",
        )
        .unwrap();
        let _ = fs::remove_file(root.join(".cursorrules"));
        let rep3 = audit_rules(&p).unwrap();
        assert!(!rep3.conflicts.iter().any(|c| c.contains("跨项目 Always 串味")));
        assert!(rep3.ok, "去掉冲突后应 ok：conflicts={:?}", rep3.conflicts);

        cleanup(&root);
    }

    #[test]
    fn windsurf_devin_char_limit_not_byte_limit() {
        let (root, p) = temp_project("windsurf");
        fs::create_dir_all(root.join(".windsurf/rules")).unwrap();
        fs::create_dir_all(root.join(".devin/rules")).unwrap();

        // 11000 个中文字符 = 33000 字节（>12000 字节），但字符数 < 12000 → 不应截断
        let under_chars = "规".repeat(11_000);
        fs::write(root.join(".windsurf/rules/under.md"), &under_chars).unwrap();
        // 12001 字符 → 超字符上限 → truncated
        let over_chars = format!("{}\n", "则".repeat(12_000));
        assert_eq!(over_chars.chars().count(), 12_001);
        fs::write(root.join(".devin/rules/over.md"), &over_chars).unwrap();

        let rep = audit_rules(&p).unwrap();
        let under_row = row(&rep, "windsurf", ".windsurf/rules/under.md").unwrap();
        assert_eq!(under_row.status, "loaded", "字符上限检查不应误按字节截断");
        let over_row = row(&rep, "devin", ".devin/rules/over.md").unwrap();
        assert_eq!(over_row.status, "truncated");
        assert_eq!(over_row.budget_bytes, 12_000);
        assert!(over_row.evidence.contains("12000 字符"));
        assert!(!rep.ok);

        cleanup(&root);
    }

    #[test]
    fn oversized_resident_suggestion_and_claude_local_honest_note() {
        let (root, p) = temp_project("oversize");
        let mut body = String::from("# 超长规则\n\n");
        for _ in 0..900 {
            body.push_str("这是一条必须遵守的工程规范约束说明。\n");
        }
        fs::write(root.join("CLAUDE.md"), &body).unwrap();
        fs::write(root.join("CLAUDE.local.md"), "# 个人偏好\n\n本地调试口令在桌面。\n").unwrap();

        let rep = audit_rules(&p).unwrap();
        assert_eq!(row(&rep, "claude", "CLAUDE.md").unwrap().status, "oversized");
        assert!(rep.suggestions.iter().any(|s| s.contains("Quillbox 按需检索或 Skills")));
        assert!(row(&rep, "claude", "CLAUDE.local.md").unwrap().issues.iter().any(|i| i.contains("本地私有追加层")));

        cleanup(&root);
    }
}
