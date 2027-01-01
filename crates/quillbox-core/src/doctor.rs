//! Quillbox Doctor：索引 / 规则 / Hook / MCP 四合一只读体检与回执（并含安全与磁盘水位分类）。
//!
//! 不变量：
//! - 只读：Doctor 绝不自动修改、删除、收编或执行任何 Hook 脚本；只给出人类可复制的建议命令与跳转 payload。
//! - `lint::lint` 在一次 `run` 中最多调用一次，按规则分桶映射为体检项，避免重复扫描与重复扣分。
//! - 评分：起始 100，每条 `error` −15、每条 `warn` −5、`info`/`ok` 不扣分，最低 0 分；
//!   `score_breakdown` 只记录负分项。`ok = (summary.errors == 0)`（warn 会扣分但不翻转 `ok`）。
//! - `mcp_self` 固定为 `None` 占位，由 MCP / Tauri / CLI 调用层合并真实 schema 账本后填充；核心层绝不编造 token 数。

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use walkdir::WalkDir;

use crate::error::{Error, Result};
use crate::guard;
use crate::hookcheck::{self, PitfallResult};
use crate::index::Index;
use crate::layout;
use crate::lint::{self, LintIssue};
use crate::meta_io;
use crate::project::Project;
use crate::ruleaudit::{self, RuleMatrixRow};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DoctorCheck {
    pub id: String,
    pub category: String,
    pub title: String,
    pub severity: String,
    pub conclusion: String,
    pub impact: String,
    pub evidence: Vec<String>,
    pub action_label: String,
    pub action_kind: String,
    pub action_payload: Value,
    pub fix_command: Option<String>,
}

impl DoctorCheck {
    fn impact(mut self, s: impl Into<String>) -> Self {
        self.impact = s.into();
        self
    }

    fn evidence(mut self, v: Vec<String>) -> Self {
        self.evidence = v;
        self
    }

    fn action(mut self, label: &str, kind: &str, payload: Value) -> Self {
        self.action_label = label.to_string();
        self.action_kind = kind.to_string();
        self.action_payload = payload;
        self
    }

    fn fix(mut self, cmd: &str) -> Self {
        self.fix_command = Some(cmd.to_string());
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScoreDeduction {
    pub item: String,
    pub points: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DoctorSummary {
    pub errors: usize,
    pub warns: usize,
    pub infos: usize,
    pub oks: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DoctorReport {
    pub ok: bool,
    pub score: u32,
    pub score_breakdown: Vec<ScoreDeduction>,
    pub generated_at: String,
    pub duration_ms: u64,
    pub checks: Vec<DoctorCheck>,
    pub summary: DoctorSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_self: Option<Value>,
}

fn base_check(
    id: &str,
    category: &str,
    title: &str,
    severity: &str,
    conclusion: impl Into<String>,
) -> DoctorCheck {
    DoctorCheck {
        id: id.to_string(),
        category: category.to_string(),
        title: title.to_string(),
        severity: severity.to_string(),
        conclusion: conclusion.into(),
        impact: String::new(),
        evidence: Vec::new(),
        action_label: "无需处理".to_string(),
        action_kind: "none".to_string(),
        action_payload: json!({}),
        fix_command: None,
    }
}

fn severity_rank(s: &str) -> u8 {
    match s {
        "error" => 0,
        "warn" => 1,
        "info" => 2,
        "ok" => 3,
        _ => 4,
    }
}

/// 运行只读体检。
///
/// `scope`：空或 `"all"` 跑全部；也可指定 `"index" | "rules" | "hooks" | "mcp" | "security" | "disk"`。
/// 指定子集时只计算该分类检查（并附带一条 `category` 等于该子集的 `doctor.scope` 说明项），评分只基于已包含检查。
/// `mcp_self` 恒为 `None` 占位，等待调用层填充真实 MCP schema 账本。
pub fn run(p: &Project, idx: &Index, scope: &str) -> Result<DoctorReport> {
    let start = Instant::now();
    let scope_norm = scope.trim().to_ascii_lowercase();
    let scope_final = if scope_norm.is_empty() {
        "all".to_string()
    } else {
        scope_norm
    };
    let valid_scopes = ["all", "index", "rules", "hooks", "mcp", "security", "disk"];
    if !valid_scopes.contains(&scope_final.as_str()) {
        return Err(Error::Invalid(format!(
            "未知 doctor scope「{scope}」；可用：all / index / rules / hooks / mcp / security / disk"
        )));
    }
    let want_all = scope_final == "all";
    let in_scope = |cat: &str| want_all || scope_final == cat;

    let want_index = in_scope("index");
    let want_security = in_scope("security");

    // 全程最多调用一次 lint
    let lint_issues: Vec<LintIssue> = if want_index || want_security {
        lint::lint(p, idx)?.issues
    } else {
        Vec::new()
    };

    let mut checks: Vec<DoctorCheck> = Vec::new();

    // ── Index 分类 ──
    if want_index {
        let ms = idx.manifest_status()?;
        if ms.ok {
            checks.push(
                base_check(
                    "index.manifest",
                    "index",
                    "索引清单一致性",
                    "ok",
                    "索引清单一致",
                )
                .impact("索引 schema/构建身份与当前程序匹配，检索结果可信")
                .evidence(vec![format!("built_at: {}", ms.built_at)]),
            );
        } else {
            let mut ev: Vec<String> = ms.mismatches.iter().take(8).cloned().collect();
            if ev.is_empty() {
                ev.push(format!("built_at: {}", ms.built_at));
            }
            checks.push(
                base_check(
                    "index.manifest",
                    "index",
                    "索引清单一致性",
                    "error",
                    "索引清单缺失或与当前版本不一致",
                )
                .impact("继续使用漂移索引会导致检索漏结果或字段错位；索引是派生物，重建不会改动文件真源")
                .evidence(ev)
                .action("重建索引（qb reindex）", "sync", json!({"target": "index"}))
                .fix("qb reindex"),
            );
        }

        // 索引体积与文档体积比（小库设 2 MiB 下限，避免 Tantivy 基础段开销对几十 KB 笔记误报膨胀）
        let index_bytes = stat_dir_bytes(&p.layout.index_dir());
        let docs_bytes = stat_dir_bytes(&p.layout.dir(layout::DOCS))
            + stat_dir_bytes(&p.layout.dir(layout::SCRIPTS))
            + stat_dir_bytes(&p.layout.dir(layout::CARDS));
        let ratio = if docs_bytes > 0 {
            index_bytes as f64 / docs_bytes as f64
        } else {
            0.0
        };
        let bloat_warn = docs_bytes > 0 && index_bytes >= 2 * 1024 * 1024 && ratio > 3.0;
        let mut bloat_c = if bloat_warn {
            base_check(
                "index.bloat",
                "index",
                "索引体积膨胀比",
                "warn",
                format!("索引体积为文档体积 {:.1} 倍（阈值 3.0 倍）", ratio),
            )
        } else {
            base_check(
                "index.bloat",
                "index",
                "索引体积膨胀比",
                "ok",
                format!("索引体积占比正常（约 {:.2} 倍文档体积，或文档区为空/索引 < 2 MiB）", ratio),
            )
        }
        .impact("Tantivy 索引可随时从 `.quillbox` 下文档/脚本/卡片真源重建派生，删除后执行 `qb reindex` 即可恢复，文件真源不动（Doctor 本身绝不删除）")
        .evidence(vec![
            format!("索引目录 {} 字节", index_bytes),
            format!("文档+脚本+卡片合计 {} 字节", docs_bytes),
            format!("比值 {:.2}（告警条件：索引 ≥ 2 MiB 且比值 > 3.0）", ratio),
        ])
        .action("查看索引体积说明", "none", json!({
            "index_bytes": index_bytes,
            "docs_bytes": docs_bytes,
            "ratio": (ratio * 100.0).round() / 100.0,
        }));
        if bloat_warn {
            bloat_c = bloat_c
                .action("运行 qb reindex 重建精简索引", "none", json!({
                    "index_bytes": index_bytes,
                    "docs_bytes": docs_bytes
                }))
                .fix("qb reindex");
        }
        checks.push(bloat_c);

        // lint 非安全类规则按 rule 分桶
        let mut buckets: BTreeMap<String, Vec<&LintIssue>> = BTreeMap::new();
        for issue in &lint_issues {
            if matches!(issue.rule.as_str(), "secret-leak" | "pii-leak") {
                continue;
            }
            buckets.entry(issue.rule.clone()).or_default().push(issue);
        }
        for (rule, items) in buckets {
            checks.push(lint_bucket_check(&rule, &items, "index"));
        }
    }

    // ── Rules 分类 ──
    if in_scope("rules") {
        let rr = ruleaudit::audit_rules(p)?;
        let total_resident = rr.total_resident_tokens_estimate;
        let total_files = rr.files.len();
        let mut sorted_bad: Vec<&RuleMatrixRow> = rr
            .matrix
            .iter()
            .filter(|r| r.status != "loaded")
            .collect();
        sorted_bad.sort_by(|a, b| {
            rule_row_rank(&a.status)
                .cmp(&rule_row_rank(&b.status))
                .then_with(|| a.tool.cmp(&b.tool))
                .then_with(|| a.rule_file.cmp(&b.rule_file))
        });

        let tax_sev = if total_resident > 4_000 {
            "warn"
        } else if rr.ok {
            "ok"
        } else {
            "info"
        };
        let mut tax_ev: Vec<String> = vec![
            rr.basis_note.clone(),
            format!("静态异常状态矩阵行共 {} 个", sorted_bad.len()),
        ];
        for c in rr.conflicts.iter().take(3) {
            tax_ev.push(format!("冲突提示：{c}"));
        }
        tax_ev.truncate(8);

        checks.push(
            base_check(
                "rules.resident_tax",
                "rules",
                "常驻规则 Token 税",
                tax_sev,
                format!("常驻规则约 {total_resident} tokens / 共 {total_files} 个规则文件"),
            )
            .impact("常驻规则每轮对话重复支付 token 且易稀释注意力；加载链断裂的规则还会让红线静默失效")
            .evidence(tax_ev)
            .action("查看规则加载矩阵", "none", json!({
                "resident_tokens": total_resident,
                "rule_files": total_files,
                "matrix_failures": sorted_bad.len(),
            })),
        );

        for r in sorted_bad.iter().take(12) {
            let sev = if matches!(
                r.status.as_str(),
                "broken_import" | "symlink_text" | "truncated" | "unreferenced"
            ) {
                "error"
            } else {
                "warn"
            };
            let mut ev = vec![r.evidence.clone()];
            for issue in &r.issues {
                if ev.len() >= 8 {
                    break;
                }
                ev.push(issue.clone());
            }
            let (label, fix_hint) = rule_action_hint(&r.status, &r.rule_file);
            let managed = r.rule_file.starts_with(".quillbox/");
            let action_kind = if managed { "open_file" } else { "cli" };
            let payload = json!({
                "rel_path": r.rule_file,
                "tool": r.tool,
                "status": r.status,
                "fix_hint": fix_hint,
            });
            let id = format!(
                "rules.{}.{}",
                r.tool,
                r.rule_file.replace(['/', '\\'], ".")
            );
            checks.push(
                base_check(
                    &id,
                    "rules",
                    &format!("[{}] {} 规则加载异常（{}）", r.tool, r.rule_file, status_cn(&r.status)),
                    sev,
                    format!(
                        "静态状态 {}：有效 {} 字节 / 预算 {} 字节（估算 {} tokens）",
                        r.status, r.effective_bytes, r.budget_bytes, r.est_tokens
                    ),
                )
                .impact(if r.issues.is_empty() {
                    "规则可能未被目标客户端加载或被截断，约束形同虚设"
                } else {
                    r.issues[0].as_str()
                })
                .evidence(ev)
                .action(label, action_kind, payload),
            );
        }

        if sorted_bad.is_empty() && rr.ok {
            checks.push(
                base_check(
                    "rules.matrix",
                    "rules",
                    "规则加载矩阵",
                    "ok",
                    "规则加载矩阵静态推演通过（无未引用/断链导入/截断/符号链接文本退化）",
                )
                .evidence(vec![rr.basis_note.clone()]),
            );
        }
    }

    // ── Hooks 分类（严格只读静态审计，execute=false） ──
    if in_scope("hooks") {
        let ha = hookcheck::audit_configs(p, None, false)?;

        let group_has_critical_fail = ha.groups.iter().any(|g| {
            g.issues.iter().any(|i| {
                i.status == "fail" && matches!(i.severity.as_str(), "critical" | "high")
            })
        });
        let cross_has_critical_fail = ha.cross_hook_issues.iter().any(|i| {
            i.status == "fail" && matches!(i.severity.as_str(), "critical" | "high")
        });
        let cross_has_warn = ha.cross_hook_issues.iter().any(|i| i.status == "warn");

        let h_sev = if group_has_critical_fail || cross_has_critical_fail {
            "error"
        } else if cross_has_warn {
            "warn"
        } else {
            "ok"
        };
        let h_conclusion = match h_sev {
            "ok" => "未发现 Hook 配置或配置静态检查通过".to_string(),
            "error" => format!(
                "Hook 静态审计发现静默失效/高危风险（共 {} 条注册）",
                ha.total_hooks
            ),
            _ => format!(
                "Hook 配置存在膨胀/重复/冲突提示（共 {} 条注册）",
                ha.total_hooks
            ),
        };

        let mut h_ev: Vec<String> = Vec::new();
        if ha.configs_scanned.is_empty() {
            h_ev.push("未找到 .claude/settings.json、.claude/settings.local.json、.cursor/hooks.json".to_string());
        } else {
            for c in ha.configs_scanned.iter().take(4) {
                h_ev.push(format!("已扫描配置：{c}"));
            }
        }
        for issue in ha.cross_hook_issues.iter().take(4) {
            if h_ev.len() >= 8 {
                break;
            }
            h_ev.push(format!("[{}] {} — {}", issue.status, issue.name, issue.evidence));
        }
        h_ev.truncate(8);

        checks.push(
            base_check(
                "hooks.registry",
                "hooks",
                "Hook 注册表静态健康",
                h_sev,
                h_conclusion,
            )
            .impact("本次为只读静态审计，未执行任何 Hook 脚本；试跑六坑请用 qb hook test 或 Doctor 页面试跑按钮。Hook 崩溃/脚本缺失/JSON 层级错误在默认策略下会静默放行。")
            .evidence(h_ev)
            .action("查看静态 Hook 审计明细", "none", json!({
                "total_hooks": ha.total_hooks,
                "configs_scanned": ha.configs_scanned,
                "executed_samples": ha.executed_samples,
                "summary": ha.summary,
            })),
        );

        let mut cross_sorted: Vec<&PitfallResult> = ha
            .cross_hook_issues
            .iter()
            .filter(|i| i.status == "fail" || i.status == "warn")
            .collect();
        cross_sorted.sort_by_key(|i| pitfall_sev_rank(i));
        for (pos, issue) in cross_sorted.into_iter().take(8).enumerate() {
            let sev = if issue.status == "fail"
                && matches!(issue.severity.as_str(), "critical" | "high")
            {
                "error"
            } else {
                "warn"
            };
            checks.push(
                base_check(
                    &format!("hooks.cross.{}.{}", issue.id, pos + 1),
                    "hooks",
                    &format!("Hook 风险：{}", issue.name),
                    sev,
                    format!("静态检查发现（{}）：{}", issue.severity, snippet(&issue.evidence, 120)),
                )
                .impact("Hook 配置不当会让安全拦截静默失效、重复并行执行或拖慢每次工具调用")
                .evidence(vec![issue.evidence.clone()])
                .action(&format!("建议：{}", snippet(&issue.advice, 120)), "cli", json!({
                    "pitfall_id": issue.id,
                    "status": issue.status,
                    "severity": issue.severity,
                })),
            );
        }

        if ha.total_hooks > 0 {
            checks.push(
                base_check(
                    "hooks.static_only",
                    "hooks",
                    "Hook 审计口径说明",
                    "info",
                    format!(
                        "已静态审计 {} 个配置、{} 条 Hook；本次未真实执行任何脚本（executed_samples=false）",
                        ha.configs_scanned.len(),
                        ha.total_hooks
                    ),
                )
                .impact("静态通过不代表运行时无坑；请以沙箱试跑回执（qb hook test）确认真实拦截/漏放行为")
                .evidence(ha.summary.iter().take(4).cloned().collect())
                .action("在沙箱试跑验证（execute=true）", "cli", json!({"action": "hook_test"})),
            );
        }
    }

    // ── Security 分类（含安全类 lint 桶 + quarantine / never_inject / 上游新鲜度） ──
    if want_security {
        let mut secret_items: Vec<&LintIssue> = Vec::new();
        let mut pii_items: Vec<&LintIssue> = Vec::new();
        for issue in &lint_issues {
            match issue.rule.as_str() {
                "secret-leak" => secret_items.push(issue),
                "pii-leak" => pii_items.push(issue),
                _ => {}
            }
        }
        if !secret_items.is_empty() {
            checks.push(lint_bucket_check("secret-leak", &secret_items, "security"));
        } else {
            checks.push(
                base_check(
                    "security.secrets",
                    "security",
                    "凭据泄漏静态扫描",
                    "ok",
                    "未在受管文档中检出疑似密钥/凭据（基于 lint 规则）",
                )
                .action("无需处理", "none", json!({})),
            );
        }
        if !pii_items.is_empty() {
            checks.push(lint_bucket_check("pii-leak", &pii_items, "security"));
        }

        let entries = idx.all()?;
        let quarantine_cnt = entries.iter().filter(|e| e.meta.quarantine).count();
        if quarantine_cnt > 0 {
            let ev: Vec<String> = entries
                .iter()
                .filter(|e| e.meta.quarantine)
                .take(8)
                .map(|e| format!("{}（{}）", e.rel_path, e.title))
                .collect();
            checks.push(
                base_check(
                    "security.quarantine",
                    "security",
                    "未审外部来源隔离区",
                    "info",
                    format!("{quarantine_cnt} 篇外部未审来源条目处于隔离区（quarantine / untrusted）"),
                )
                .impact("隔离是保护机制在生效：这些条目带有不可信标记，未经人工审阅不应作为高可信结论直接注入")
                .evidence(ev)
                .action("查看隔离/待复核队列", "view_review_queue", json!({"filter": "quarantine"})),
            );
        } else {
            checks.push(
                base_check(
                    "security.quarantine",
                    "security",
                    "未审外部来源隔离区",
                    "ok",
                    "当前无处于 quarantine 隔离状态的条目",
                )
                .action("无需处理", "none", json!({})),
            );
        }

        let never_inject_cnt = entries.iter().filter(|e| e.meta.never_inject).count();
        checks.push(
            base_check(
                "security.never_inject",
                "security",
                "永不注入（never_inject）保护",
                if never_inject_cnt > 0 { "info" } else { "ok" },
                if never_inject_cnt > 0 {
                    format!("{never_inject_cnt} 篇条目显式开启 never_inject（保护开启中，非故障）")
                } else {
                    "无 never_inject 特殊标记条目".to_string()
                },
            )
            .impact("never_inject 防止敏感文件被自动塞进模型上下文；这是用户/治理主动设置的保护标记，不计异常扣分")
            .action("无需处理", "none", json!({"never_inject_count": never_inject_cnt})),
        );

        let mut stale_ev: Vec<String> = Vec::new();
        let mut stale_count = 0usize;
        let mut tracked_count = 0usize;
        for e in &entries {
            if e.meta.source_path.trim().is_empty() {
                continue;
            }
            tracked_count += 1;
            let f = meta_io::source_freshness(&p.root, &e.meta);
            if !f.fresh {
                stale_count += 1;
                if stale_ev.len() < 8 {
                    let reason = if f.reason.trim().is_empty() {
                        "源文件内容哈希不一致或已丢失".to_string()
                    } else {
                        f.reason.clone()
                    };
                    stale_ev.push(format!("{}（来源 {}）— {}", e.rel_path, f.source_path, reason));
                }
            }
        }
        if stale_count > 0 {
            checks.push(
                base_check(
                    "security.stale_source",
                    "security",
                    "上游来源新鲜度",
                    "warn",
                    format!("{stale_count} 篇条目的上游源文件已变更或丢失"),
                )
                .impact("旧结论可能已过期并误导下游，检索已降级标注")
                .evidence(stale_ev)
                .action("打开待复核队列", "view_review_queue", json!({"filter": "stale_source", "stale_count": stale_count}))
                .fix("qb review-queue"),
            );
        } else {
            checks.push(
                base_check(
                    "security.stale_source",
                    "security",
                    "上游来源新鲜度",
                    "ok",
                    format!("带来源追踪的条目上游均新鲜（共追踪 {tracked_count} 篇）"),
                )
                .action("无需处理", "none", json!({"tracked": tracked_count})),
            );
        }
    }

    // ── Disk 分类 ──
    if in_scope("disk") {
        let g = guard::report(p, idx)?;
        let free_sev = match g.level.as_str() {
            "critical" => "error",
            "warn" => "warn",
            _ => "ok",
        };
        let mut free_c = base_check(
            "disk.free",
            "disk",
            "磁盘剩余空间水位",
            free_sev,
            format!(
                "磁盘剩余 {:.1}%（可用 {} / 总 {}）",
                g.free_pct,
                guard::human(g.disk_free),
                guard::human(g.disk_total)
            ),
        )
        .impact("磁盘写满会导致 Tantivy 索引提交失败、文件原子写入失败甚至数据损坏")
        .evidence(g.advice.iter().take(8).cloned().collect())
        .action("查看存储守卫详情", "cli", json!({"level": g.level, "free_pct": g.free_pct}));
        if free_sev != "ok" {
            free_c = free_c.fix("qb guard");
        }
        checks.push(free_c);

        let reclaimable_info = g.reclaimable > 0 || g.trash_files > 0;
        let dir_ev: Vec<String> = g
            .dirs
            .iter()
            .map(|d| format!("{}：{}（{} 个文件）", d.name, guard::human(d.bytes), d.files))
            .collect();
        checks.push(
            base_check(
                "disk.reclaimable",
                "disk",
                "缓存与回收站可回收空间",
                if reclaimable_info { "info" } else { "ok" },
                format!(
                    "可回收约 {}（缓存+回收站），回收站文件 {} 个；重复内容 {} 组",
                    guard::human(g.reclaimable),
                    g.trash_files,
                    g.duplicate_groups
                ),
            )
            .impact("缓存与回收站属于可回收区；破坏性清理必须走提案由人批准，Doctor 绝不直接清理")
            .evidence(dir_ev)
            .action(
                "提议 gc（登记提案由人批准）",
                "propose_gc",
                json!({"reclaimable_bytes": g.reclaimable, "trash_files": g.trash_files}),
            )
            .fix("qb propose gc --reason \"doctor 存储守卫建议回收\""),
        );
    }

    // ── MCP 分类（只放真实口径说明，不编造账本数字） ──
    if in_scope("mcp") {
        checks.push(
            base_check(
                "mcp.announce",
                "mcp",
                "MCP 工具 Schema 账本合并入口",
                "info",
                "Quillbox 自身 MCP 工具 schema 账本由调用层合并至 mcp_self（CLI/Tauri/MCP full 档已填充真实 token 估算）",
            )
            .impact("核心库不硬编码 MCP 工具表；未填充 mcp_self 时不对 MCP schema token 开销做猜测性扣分")
            .evidence(vec!["mcp_self 字段当前为 None（序列化时省略），由 quillbox-mcp schema ledger 填充".to_string()])
            .action("由调用层填充 mcp_self", "none", json!({})),
        );
    }

    // 子集 scope 说明项（category 设为 scope 本身，保证子集体检内所有 check.category 一致）
    if scope_final != "all" {
        checks.push(
            base_check(
                "doctor.scope",
                &scope_final,
                "体检范围说明",
                "info",
                format!("本次体检仅计算指定范围：{scope_final}（其余分类未运行）"),
            )
            .impact("评分只基于本次包含的检查项；未包含分类不代表已验证健康，完整体检请用 scope=all")
            .action("查看全量体检", "none", json!({"scope": "all"})),
        );
    }

    // 保证所有 check.id 唯一
    let mut seen_ids: HashSet<String> = HashSet::new();
    for c in &mut checks {
        if seen_ids.contains(&c.id) {
            let base_id = c.id.clone();
            let mut n = 2usize;
            while seen_ids.contains(&format!("{base_id}-{n}")) {
                n += 1;
            }
            c.id = format!("{base_id}-{n}");
        }
        seen_ids.insert(c.id.clone());
    }

    // 排序：severity 等级 → category → id
    checks.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then_with(|| a.category.cmp(&b.category))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut summary = DoctorSummary::default();
    let mut breakdown = Vec::new();
    let mut deduct_sum = 0i32;
    for c in &checks {
        match c.severity.as_str() {
            "error" => {
                summary.errors += 1;
                breakdown.push(ScoreDeduction {
                    item: c.title.clone(),
                    points: -15,
                });
                deduct_sum -= 15;
            }
            "warn" => {
                summary.warns += 1;
                breakdown.push(ScoreDeduction {
                    item: c.title.clone(),
                    points: -5,
                });
                deduct_sum -= 5;
            }
            "info" => summary.infos += 1,
            _ => summary.oks += 1,
        }
    }

    let score = (100i32 + deduct_sum).max(0) as u32;
    let duration_ms = start.elapsed().as_millis() as u64;

    Ok(DoctorReport {
        ok: summary.errors == 0,
        score,
        score_breakdown: breakdown,
        generated_at: crate::index::now(),
        duration_ms,
        checks,
        summary,
        mcp_self: None,
    })
}

fn stat_dir_bytes(dir: &Path) -> u64 {
    if !dir.is_dir() {
        return 0;
    }
    WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

fn rule_row_rank(status: &str) -> u8 {
    match status {
        "broken_import" | "symlink_text" | "truncated" | "unreferenced" => 0,
        "oversized" => 1,
        _ => 2,
    }
}

fn status_cn(status: &str) -> &str {
    match status {
        "broken_import" => "导入断链",
        "symlink_text" => "符号链接文本退化",
        "truncated" => "超出硬预算被截断",
        "unreferenced" => "未被引用（静默失效）",
        "oversized" => "常驻规则过大",
        other => other,
    }
}

fn rule_action_hint(status: &str, rel_file: &str) -> (&'static str, String) {
    match status {
        "unreferenced" => (
            "在 CLAUDE.md 首行加 @AGENTS.md",
            "在 CLAUDE.md 首行加 @AGENTS.md 硬导入（勿只写普通文本提及）".to_string(),
        ),
        "broken_import" => (
            "修复或删除失效 @import 目标",
            "检查该规则文件中的 @import 目标是否存在，改成正确相对路径或删除失效行".to_string(),
        ),
        "symlink_text" => (
            "修复符号链接或写入真实内容",
            "该文件疑似符号链接被 Windows 检出为路径纯文本：开启 git core.symlinks 重新检出或写入真实规则内容".to_string(),
        ),
        "truncated" => (
            "精简规则至硬预算内",
            format!("精简 {rel_file} 到客户端硬预算内（Codex ≤ 32768 字节链长 / Windsurf·Devin ≤ 12000 字符）"),
        ),
        "oversized" => (
            "瘦身常驻规则并移到按需检索",
            "把长流程/示例移到 Quillbox 按需检索或 Skills，规则文件只留精简红线与一行指针".to_string(),
        ),
        _ => ("查看该规则文件", format!("打开 {rel_file} 核对规则加载配置")),
    }
}

fn pitfall_sev_rank(p: &PitfallResult) -> (u8, u8) {
    let status_rank = if p.status == "fail" { 0 } else { 1 };
    let sev_rank = match p.severity.as_str() {
        "critical" => 0,
        "high" => 1,
        "medium" => 2,
        _ => 3,
    };
    (status_rank, sev_rank)
}

fn snippet(s: &str, max: usize) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut it = t.chars();
    let out: String = it.by_ref().take(max).collect();
    if it.next().is_some() {
        format!("{out}…")
    } else {
        out
    }
}

fn lint_title(rule: &str) -> &str {
    match rule {
        "broken-link" => "断链引用",
        "secret-leak" => "疑似密钥/凭据泄漏",
        "pii-leak" => "疑似个人信息（PII）",
        "stale-index" => "索引与磁盘漂移",
        "duplicate" => "完全重复内容",
        "near-duplicate" => "高度近似重复内容",
        "polarity-conflict" => "极性冲突（相反结论并存）",
        "expired" => "过期未处理产物",
        "orphan" => "孤立文档（零引用）",
        "broken-supersede" => "卡片替代关系失效",
        "claim-without-evidence" => "结论缺少证据引用",
        "duplicate-topic" => "同主题多张生效知识卡",
        "missing-ttl" => "report/log 缺少存活期 TTL",
        "stale-draft" => "长期未更新草稿",
        "low-information" => "低信息密度内容",
        r if r.starts_with("plugin:") => "外部 lint 插件问题",
        _ => "文档体检问题",
    }
}

fn lint_impact(rule: &str) -> &str {
    match rule {
        "secret-leak" => {
            "疑似凭据一旦随知识包/全局库导出或被检索注入上下文将造成真实泄露；建议立即脱敏并轮换已泄露密钥（Doctor 不打印密钥原文）"
        }
        "pii-leak" => "个人邮箱/电话/IP 等信息若外发可能不合规；共享前建议脱敏",
        "broken-link" => "文档引用了不存在的目标，后续 agent 顺着引用找证据会扑空或产生幻觉",
        "stale-index" => "索引记录与磁盘文件不一致，搜索结果可能指向已改动或不存在的旧版本内容",
        "expired" => "过期 report/log 仍占据检索结果，可能把过时结论当作当前事实",
        "polarity-conflict" => "知识库同时存在相互矛盾的结论，模型检索时可能采纳错误的一条",
        "orphan" => "孤立文档几乎无法通过链接/图谱被发现，知识沉淀利用率低（提示级）",
        _ => "影响知识库检索质量或后续维护，建议按提示修复",
    }
}

fn lint_bucket_check(rule: &str, items: &[&LintIssue], category: &str) -> DoctorCheck {
    let sev = if items.iter().any(|i| i.severity == "error") {
        "error"
    } else if items.iter().any(|i| i.severity == "warn") {
        "warn"
    } else {
        "info"
    };
    let title = lint_title(rule);
    let mut files = HashSet::new();
    for i in items {
        files.insert(i.rel_path.as_str());
    }

    // 最多 8 条 rel_path:line 证据；LintIssue.message 不含密钥原文（只含凭据类型名），不引入正文
    let ev: Vec<String> = items
        .iter()
        .take(8)
        .map(|i| match i.line {
            Some(n) => format!("{}:{} — {}", i.rel_path, n, i.message),
            None => format!("{} — {}", i.rel_path, i.message),
        })
        .collect();

    let id_prefix = if category == "security" { "security" } else { "lint" };
    let id = format!("{id_prefix}.{}", rule.replace(':', "."));
    let conclusion = format!(
        "共 {} 条「{title}」问题（涉及 {} 个文件，规则 {rule}）",
        items.len(),
        files.len()
    );

    let c = base_check(&id, category, title, sev, conclusion)
        .impact(lint_impact(rule))
        .evidence(ev);

    // action_kind 与 fix_command 按规则给出真实可用建议（CLI 中 `qb reindex` 无位置参数，故写 `qb reindex`）
    match rule {
        "stale-index" => c
            .action("查看 stale-index 并运行 qb reindex", "view_lint", json!({"rule": rule}))
            .fix("qb reindex"),
        "expired" => c
            .action("按 stale 过滤查看过期文件（先 qb tick 标记，清理走提案）", "view_files", json!({"rule": rule, "status": "stale"}))
            .fix("qb tick"),
        "secret-leak" => c
            .action("定位脱敏并轮换密钥（可用 qb promote --redact 辅助）", "view_lint", json!({"rule": rule}))
            .fix("qb lint"),
        "pii-leak" => c
            .action("定位并确认是否脱敏", "view_lint", json!({"rule": rule}))
            .fix("qb lint"),
        _ => c.action(&format!("查看 {rule} 体检明细"), "view_lint", json!({"rule": rule})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta_io::Loaded;
    use std::fs;

    fn temp_project(name: &str) -> (std::path::PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-doctor-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    fn check_by_id<'a>(rep: &'a DoctorReport, id: &str) -> Option<&'a DoctorCheck> {
        rep.checks.iter().find(|c| c.id == id)
    }

    fn cleanup(root: &std::path::Path) {
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn healthy_project_scores_and_sorts_deterministically() {
        let (root, p) = temp_project("healthy");
        p.sync().unwrap();
        let idx = p.index().unwrap();

        let rep = run(&p, &idx, "all").unwrap();
        assert!(rep.mcp_self.is_none());
        assert_eq!(rep.summary.errors, 0, "健康项目不应有 error：{:?}", rep.checks.iter().filter(|c| c.severity == "error").collect::<Vec<_>>());
        assert!(rep.ok);
        assert_eq!(rep.summary.errors + rep.summary.warns + rep.summary.infos + rep.summary.oks, rep.checks.len());
        assert!(rep.summary.oks >= 3, "健康时应有若干 ok 检查项：{:?}", rep.summary);

        // manifest ok 结论精确
        let mf = check_by_id(&rep, "index.manifest").unwrap();
        assert_eq!(mf.severity, "ok");
        assert_eq!(mf.conclusion, "索引清单一致");

        // 排序检查：severity_rank -> category -> id
        for w in rep.checks.windows(2) {
            let a = &w[0];
            let b = &w[1];
            let ka = (severity_rank(&a.severity), a.category.as_str(), a.id.as_str());
            let kb = (severity_rank(&b.severity), b.category.as_str(), b.id.as_str());
            assert!(ka <= kb, "排序不符：{ka:?} > {kb:?}");
        }
        // id 唯一 & 扣分一致性
        let mut ids = HashSet::new();
        for c in &rep.checks {
            assert!(ids.insert(&c.id), "重复 check id: {}", c.id);
            assert!(!c.action_kind.is_empty());
        }
        for d in &rep.score_breakdown {
            assert!(d.points < 0);
        }
        let sum_points: i32 = rep.score_breakdown.iter().map(|d| d.points).sum();
        assert_eq!(rep.score, (100 + sum_points).max(0) as u32);

        // 空 scope 等价 all
        let rep_empty = run(&p, &idx, "").unwrap();
        assert_eq!(rep_empty.checks.len(), rep.checks.len());

        drop(idx);
        cleanup(&root);
    }

    #[test]
    fn subset_scopes_isolate_categories_and_score() {
        let (root, p) = temp_project("subset");
        // 制造一个 index/lint 问题（密钥），在 rules / mcp scope 中不应出现
        fs::write(
            p.root.join(".quillbox/docs/敏感记录.md"),
            "---\nqb_kind: doc\nqb_status: active\n---\n\n# 配置记录\n\n临时记录：令牌 sk-proj-abcdefghijklmnop1234 不要外泄到公网。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        let r_rules = run(&p, &idx, "rules").unwrap();
        assert!(r_rules.checks.iter().all(|c| c.category == "rules"));
        assert!(check_by_id(&r_rules, "doctor.scope").is_some());
        assert!(r_rules.mcp_self.is_none());

        let r_mcp = run(&p, &idx, "mcp").unwrap();
        assert!(r_mcp.checks.iter().all(|c| c.category == "mcp"));
        assert!(check_by_id(&r_mcp, "mcp.announce").is_some());
        assert_eq!(r_mcp.score, 100);

        let r_sec = run(&p, &idx, "security").unwrap();
        let sec = check_by_id(&r_sec, "security.secret-leak").unwrap();
        assert_eq!(sec.severity, "warn", "secret-leak 在 lint 为 warn 时 Doctor 也用 warn");
        assert!(sec.evidence.iter().all(|e| !e.contains("abcdefghijklmnop")), "证据绝不能泄漏密钥原文");
        assert!(check_by_id(&r_sec, "index.manifest").is_none());

        assert!(run(&p, &idx, "not-a-scope").is_err());

        drop(idx);
        cleanup(&root);
    }

    #[test]
    fn rules_hooks_and_secret_produce_actionable_errors() {
        let (root, p) = temp_project("dirty");
        fs::write(root.join("CLAUDE.md"), "@rules/not-existing.md\n\n# 规则\n").unwrap();
        fs::create_dir_all(root.join(".claude")).unwrap();
        fs::write(
            root.join(".claude/settings.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Edit|Write","hooks":[{"type":"command","command":"python .claude/hooks/definitely-missing.py"}]}]}}"#,
        )
        .unwrap();
        fs::write(
            p.root.join(".quillbox/docs/含密钥.md"),
            "---\nqb_kind: doc\nqb_status: active\n---\n\n# 部署笔记\n\n这里误粘贴了真实令牌 sk-proj-abcdefghijklmnop1234 导致扫描告警。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        let rep = run(&p, &idx, "all").unwrap();
        assert!(!rep.ok);
        assert!(rep.summary.errors >= 2, "应有 rules/hooks 错误：{:?}", rep.checks.iter().map(|c| (&c.id, &c.severity)).collect::<Vec<_>>());
        assert!(rep.score < 100);
        assert!(rep.score_breakdown.iter().any(|d| d.points == -15));

        let hooks_reg = check_by_id(&rep, "hooks.registry").unwrap();
        assert_eq!(hooks_reg.severity, "error");
        assert!(hooks_reg.impact.contains("只读静态审计"));

        let rule_broken = rep.checks.iter().find(|c| {
            c.category == "rules" && c.id.contains("CLAUDE.md") && c.severity == "error"
        });
        assert!(rule_broken.is_some(), "应输出 broken_import 规则行检查");
        let rb = rule_broken.unwrap();
        assert_eq!(rb.action_kind, "cli", "非 .quillbox 内规则文件用 cli action_kind");

        // Doctor 不修改任何文件（只读校验）
        assert!(root.join("CLAUDE.md").is_file());

        drop(idx);
        cleanup(&root);
    }

    #[test]
    fn security_quarantine_never_inject_and_stale_source() {
        let (root, p) = temp_project("secmeta");
        fs::write(
            p.root.join(".quillbox/docs/外部导入.md"),
            "---\nqb_kind: doc\nqb_status: active\n---\n\n# 外部导入\n\n从外部抓回的一篇待审文档，正文长度足够用于测试元数据标记。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        let entries = idx.all().unwrap();
        let mut target = entries
            .into_iter()
            .find(|e| e.rel_path.contains("外部导入.md"))
            .expect("找到刚同步的文档");
        let loaded: Loaded = meta_io::load(&p.abs(&target.rel_path)).unwrap();
        target.meta.quarantine = true;
        target.meta.never_inject = true;
        target.meta.source_path = "上游原始外部页面.md".to_string();
        target.meta.source_hash = "non-matching-or-missing-hash".to_string();
        idx.upsert(&target, &loaded.body).unwrap();
        // upsert 已写进引擎，但 doctor 内 lint 会检查磁盘 size 一致性；size 未变，保持一致

        let rep = run(&p, &idx, "security").unwrap();
        let q = check_by_id(&rep, "security.quarantine").unwrap();
        assert_eq!(q.severity, "info", "quarantine 计数为 info，不当 error 扣分");
        let ni = check_by_id(&rep, "security.never_inject").unwrap();
        assert!(ni.severity == "info" || ni.severity == "ok");
        let ss = check_by_id(&rep, "security.stale_source").unwrap();
        assert_eq!(ss.severity, "warn");
        assert_eq!(ss.conclusion, "1 篇条目的上游源文件已变更或丢失");
        assert_eq!(ss.action_kind, "view_review_queue");
        assert_eq!(ss.fix_command.as_deref(), Some("qb review-queue"));
        assert!(ss.impact.contains("旧结论可能已过期"));

        drop(idx);
        cleanup(&root);
    }
}
