//! 提案-批准台账（Proposal / Approval Ledger）—— 「缰绳工程」的核心件。
//!
//! Agent 只能 **提议** 破坏性动作（gc / trash_purge / adopt_all / cache_clean / clean_dirs），
//! 由人执行 `qb approve <id>` 后才真正生效；批准/拒绝都写审计事件。
//! `clean_dirs` 把项目内环境目录隔离移动到 `.quillbox/trash/env-*` 批次（可恢复，非永久删除）。

use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::index::{now, Index};
use crate::model::Proposal;
use crate::project::Project;
use crate::{adopt, diskledger, guard, lifecycle, scan, trash};

pub const KINDS: [&str; 5] = ["gc", "trash_purge", "adopt_all", "cache_clean", "clean_dirs"];

fn validate_kind(kind: &str) -> Result<()> {
    if KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "未知提案类型：{kind}（可用：{}）",
            KINDS.join(" / ")
        )))
    }
}

fn parse_args(args: &str) -> Value {
    if args.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(args).unwrap_or(json!({}))
    }
}

fn clean_dirs_args(v: &Value) -> Result<(Vec<String>, f64)> {
    let paths: Vec<String> = v
        .get("paths")
        .and_then(|p| p.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if paths.is_empty() {
        return Err(Error::Invalid(
            "clean_dirs 提案必须指定 paths（来自磁盘账本的项目内目录相对路径）".into(),
        ));
    }
    let min_idle_days = v
        .get("min_idle_days")
        .and_then(|x| x.as_f64())
        .unwrap_or(0.0);
    Ok((paths, min_idle_days))
}

fn clean_dirs_summary(plan: &diskledger::CleanPlan) -> String {
    let mut s = format!(
        "将隔离 {} 个目录到 .quillbox/trash（可恢复，共 {} 字节）；跳过 {} 个",
        plan.items.len(),
        plan.bytes,
        plan.skipped.len()
    );
    if !plan.skipped.is_empty() {
        let reasons: Vec<String> = plan
            .skipped
            .iter()
            .take(3)
            .map(|sk| format!("{}（{}）", sk.path, sk.reason))
            .collect();
        s.push_str(&format!("：{}", reasons.join("；")));
    }
    s
}

/// 预演摘要（只读，不产生副作用）。
pub fn preview(p: &Project, idx: &Index, kind: &str, args: &str) -> Result<String> {
    validate_kind(kind)?;
    let v = parse_args(args);
    match kind {
        "gc" => {
            let force = v.get("force").and_then(|x| x.as_bool()).unwrap_or(false);
            let dry = lifecycle::gc(p, idx, true, force)?;
            Ok(format!(
                "将清理 {} 个过期文件（移入回收站，可恢复）；跳过 {} 个",
                dry.trashed.len(),
                dry.skipped.len()
            ))
        }
        "trash_purge" => {
            let days = v.get("days").and_then(|x| x.as_i64()).unwrap_or(0);
            let dry = trash::purge(p, days, true)?;
            Ok(format!(
                "将永久删除回收站 {} 个文件，释放 {} 字节",
                dry.purged.len(),
                dry.freed
            ))
        }
        "adopt_all" => {
            let strays = scan::scan_strays(p)?;
            Ok(format!(
                "将把根目录 {} 个游离产物收编进受管目录（保留已声明字段）",
                strays.len()
            ))
        }
        "cache_clean" => {
            let freed = guard::clean_cache(p, true)?;
            Ok(format!("将清理 .quillbox/cache，释放 {freed} 字节"))
        }
        "clean_dirs" => {
            let (paths, min_idle_days) = clean_dirs_args(&v)?;
            let plan = diskledger::plan_clean(p, &paths, min_idle_days)?;
            Ok(clean_dirs_summary(&plan))
        }
        other => Err(Error::Invalid(format!("未知提案类型：{other}"))),
    }
}

/// 结构化审批预演（供 MCP / UI 审批台渲染）：`{ kind, summary, preview, risk_level }`。
///
/// 全程只读（`dry_run=true` 预演），不做任何移动、清空或永久删除。
pub fn preview_value(p: &Project, idx: &Index, kind: &str, args: &str) -> Result<Value> {
    validate_kind(kind)?;
    let v = parse_args(args);
    match kind {
        "gc" => {
            let force = v.get("force").and_then(|x| x.as_bool()).unwrap_or(false);
            let dry = lifecycle::gc(p, idx, true, force)?;
            let summary = format!(
                "将清理 {} 个过期文件（移入回收站，可恢复）；跳过 {} 个",
                dry.trashed.len(),
                dry.skipped.len()
            );
            Ok(json!({
                "kind": kind,
                "summary": summary,
                "preview": serde_json::to_value(&dry)?,
                "risk_level": "low",
            }))
        }
        "trash_purge" => {
            let days = v.get("days").and_then(|x| x.as_i64()).unwrap_or(0);
            let dry = trash::purge(p, days, true)?;
            let summary = format!(
                "将永久删除回收站 {} 个文件，释放 {} 字节（不可恢复）",
                dry.purged.len(),
                dry.freed
            );
            Ok(json!({
                "kind": kind,
                "summary": summary,
                "preview": {
                    "purged": dry.purged,
                    "kept": dry.kept,
                    "freed": dry.freed,
                    "dry_run": dry.dry_run,
                },
                "risk_level": "high",
            }))
        }
        "adopt_all" => {
            let rels: Vec<String> = scan::scan_strays(p)?
                .into_iter()
                .map(|s| s.rel_path)
                .collect();
            let dry = adopt::adopt(p, &rels, true)?;
            let summary = format!(
                "将把根目录 {} 个游离产物收编进受管目录（保留已声明字段）；跳过 {} 个",
                dry.moved.len(),
                dry.skipped.len()
            );
            Ok(json!({
                "kind": kind,
                "summary": summary,
                "preview": serde_json::to_value(&dry)?,
                "risk_level": "medium",
            }))
        }
        "cache_clean" => {
            let freed = guard::clean_cache(p, true)?;
            Ok(json!({
                "kind": kind,
                "summary": format!("将清理 .quillbox/cache，释放 {freed} 字节"),
                "preview": { "dir": ".quillbox/cache", "freed_bytes": freed, "dry_run": true },
                "risk_level": "low",
            }))
        }
        "clean_dirs" => {
            let (paths, min_idle_days) = clean_dirs_args(&v)?;
            let plan = diskledger::plan_clean(p, &paths, min_idle_days)?;
            let summary = clean_dirs_summary(&plan);
            let risk_level = "medium";
            Ok(json!({
                "kind": kind,
                "summary": summary,
                "preview": {
                    "paths": paths,
                    "min_idle_days": plan.min_idle_days,
                    "active_window_secs": plan.active_window_secs,
                    "bytes": plan.bytes,
                    "items": plan.items,
                    "skipped": plan.skipped,
                },
                "risk_level": risk_level,
            }))
        }
        other => Err(Error::Invalid(format!("未知提案类型：{other}"))),
    }
}

/// 创建提案（只记录 + 返回预演摘要；不执行）。
pub fn create(
    p: &Project,
    idx: &Index,
    kind: &str,
    args: &str,
    reason: &str,
) -> Result<(Proposal, String)> {
    validate_kind(kind)?;
    let args_json = serde_json::to_string(&parse_args(args))?;
    let args_sha256 = crate::meta_io::content_hash(&args_json);
    let prev = preview(p, idx, kind, &args_json)?;
    let pr = Proposal {
        id: format!("pr-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
        kind: kind.to_string(),
        args: args_json,
        reason: reason.to_string(),
        status: "pending".into(),
        created_at: now(),
        decided_at: String::new(),
        decided_by: String::new(),
        result: String::new(),
        args_sha256,
    };
    idx.save_proposal(&pr)?;
    idx.log("*", "proposed", &format!("{} {}（{}）", pr.kind, pr.reason, pr.id))?;
    Ok((pr, prev))
}

/// 批准并执行；返回更新后的提案（result 为执行结果摘要）。
pub fn approve(p: &Project, idx: &Index, id: &str, by: &str) -> Result<Proposal> {
    let mut pr = idx
        .proposal(id)?
        .ok_or_else(|| Error::NotFound(format!("提案不存在：{id}")))?;
    if pr.status != "pending" {
        return Err(Error::Invalid(format!(
            "提案 {id} 状态为 {}，不可重复裁决",
            pr.status
        )));
    }
    // 批准前复核创建时绑定的参数哈希：落盘后 args 被改动（错批/篡改）则拒绝执行。
    // args_sha256 为空的旧版提案跳过本检查（向后兼容）。
    if !pr.args_sha256.is_empty() {
        let current = crate::meta_io::content_hash(&pr.args);
        if current != pr.args_sha256 {
            return Err(Error::Invalid(format!(
                "提案 {id} 的参数哈希与创建时不一致：提案内容可能在批准前被改动，已拒绝执行；请核对后重新发起提案"
            )));
        }
    }
    let result = execute(p, idx, &pr.kind, &pr.args)?;
    pr.status = "approved".into();
    pr.decided_at = now();
    pr.decided_by = by.to_string();
    pr.result = result.clone();
    idx.save_proposal(&pr)?;
    idx.log("*", "approved", &format!("{} {} → {}", pr.kind, pr.id, result))?;
    Ok(pr)
}

/// 拒绝提案。
pub fn reject(idx: &Index, id: &str, by: &str, reason: &str) -> Result<Proposal> {
    let mut pr = idx
        .proposal(id)?
        .ok_or_else(|| Error::NotFound(format!("提案不存在：{id}")))?;
    if pr.status != "pending" {
        return Err(Error::Invalid(format!(
            "提案 {id} 状态为 {}，不可重复裁决",
            pr.status
        )));
    }
    pr.status = "rejected".into();
    pr.decided_at = now();
    pr.decided_by = by.to_string();
    pr.result = reason.to_string();
    idx.save_proposal(&pr)?;
    idx.log("*", "rejected", &format!("{} {}（{}）", pr.kind, pr.id, reason))?;
    Ok(pr)
}

fn execute(p: &Project, idx: &Index, kind: &str, args: &str) -> Result<String> {
    let v = parse_args(args);
    match kind {
        "gc" => {
            let force = v.get("force").and_then(|x| x.as_bool()).unwrap_or(false);
            let r = lifecycle::gc(p, idx, false, force)?;
            Ok(format!(
                "已清理 {} 个过期文件（移入回收站）；跳过 {} 个",
                r.trashed.len(),
                r.skipped.len()
            ))
        }
        "trash_purge" => {
            let days = v.get("days").and_then(|x| x.as_i64()).unwrap_or(0);
            let r = trash::purge(p, days, false)?;
            Ok(format!(
                "永久删除回收站 {} 个文件，释放 {} 字节",
                r.purged.len(),
                r.freed
            ))
        }
        "adopt_all" => {
            let strays: Vec<String> = scan::scan_strays(p)?
                .into_iter()
                .map(|s| s.rel_path)
                .collect();
            let r = adopt::adopt(p, &strays, false)?;
            Ok(format!(
                "已收编 {} 个游离产物（跳过 {}）",
                r.moved.len(),
                r.skipped.len()
            ))
        }
        "cache_clean" => {
            let freed = guard::clean_cache(p, false)?;
            Ok(format!("已清理缓存，释放 {freed} 字节"))
        }
        "clean_dirs" => {
            let (paths, min_idle_days) = clean_dirs_args(&v)?;
            // 批准时刻重新实时计算计划（不信任预览时快照；执行层 execute_clean 还会再复核一次）
            let fresh = diskledger::plan_clean(p, &paths, min_idle_days)?;
            if fresh.items.is_empty() {
                let why: Vec<String> = fresh
                    .skipped
                    .iter()
                    .take(5)
                    .map(|s| format!("{}（{}）", s.path, s.reason))
                    .collect();
                return Err(Error::Invalid(format!(
                    "没有满足安全条件的待清理目录，提案未执行：{}",
                    if why.is_empty() {
                        "没有可移动的项目内目录".to_string()
                    } else {
                        why.join("；")
                    }
                )));
            }
            let receipt = diskledger::execute_clean(p, &fresh)?;
            let moved_count = receipt.get("moved_count").and_then(|x| x.as_u64()).unwrap_or(0);
            if moved_count == 0 {
                return Err(Error::Invalid(format!(
                    "没有满足安全条件的待清理目录，提案未执行（移动阶段全部跳过或失败）：{receipt}"
                )));
            }
            let batch_id = receipt.get("batch_id").and_then(|x| x.as_str()).unwrap_or("");
            let restore_hint = receipt
                .get("restore_hint")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            Ok(format!(
                "已隔离 {moved_count} 个目录到 .quillbox/trash（批次 {batch_id}，可恢复）；恢复命令：{restore_hint}"
            ))
        }
        other => Err(Error::Invalid(format!("未知提案类型：{other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_project(name: &str) -> (std::path::PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-prop-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    #[test]
    fn proposal_must_be_approved_by_human_before_execute() {
        let (root, p) = temp_project("flow");
        fs::write(root.join("游离.md"), "# 游离\n\n这是根目录的游离产物内容。\n").unwrap();
        let idx = p.index().unwrap();

        // 提议本身不执行任何副作用
        let (pr, prev) = create(&p, &idx, "adopt_all", "", "清理根目录").unwrap();
        assert_eq!(pr.status, "pending");
        assert!(prev.contains("1 个游离产物"), "{prev}");
        assert!(root.join("游离.md").exists(), "提议阶段不能移动文件");
        assert_eq!(idx.count_pending_proposals().unwrap(), 1);

        // 批准后才真正执行
        let done = approve(&p, &idx, &pr.id, "human").unwrap();
        assert_eq!(done.status, "approved");
        assert!(!root.join("游离.md").exists(), "批准后应已收编");
        assert!(root.join(".quillbox/docs/游离.md").exists());
        assert!(done.result.contains("已收编 1"), "{}", done.result);
        // 不可重复裁决
        assert!(approve(&p, &idx, &pr.id, "human").is_err());
        assert_eq!(idx.count_pending_proposals().unwrap(), 0);
    }

    #[test]
    fn approve_rejects_tampered_args_after_creation() {
        let (root, p) = temp_project("tamper-args");
        let idx = p.index().unwrap();
        let (pr, _) = create(&p, &idx, "cache_clean", r#"{"force":true}"#, "清理缓存").unwrap();
        assert!(!pr.args_sha256.is_empty(), "创建提案时应绑定 args 哈希");

        // 模拟提案落盘后 args 被改动（批准 A 单、执行 B 单）
        let mut tampered = idx.proposal(&pr.id).unwrap().unwrap();
        tampered.args = r#"{"force":false,"evil":true}"#.to_string();
        idx.save_proposal(&tampered).unwrap();

        let err = approve(&p, &idx, &pr.id, "human").unwrap_err();
        assert!(format!("{err}").contains("哈希"), "错误应说明哈希不一致：{err}");

        // 拒绝执行后提案仍为 pending，且未写入 approved 结果
        let again = idx.proposal(&pr.id).unwrap().unwrap();
        assert_eq!(again.status, "pending");
        assert!(again.result.is_empty());
        let _ = root;
    }

    #[test]
    fn reject_records_reason_and_unknown_kind_fails() {
        let (root, p) = temp_project("reject");
        let idx = p.index().unwrap();
        let (pr, _) = create(&p, &idx, "cache_clean", "", "清理缓存").unwrap();
        let rej = reject(&idx, &pr.id, "human", "先别动").unwrap();
        assert_eq!(rej.status, "rejected");
        assert_eq!(rej.result, "先别动");
        assert!(approve(&p, &idx, &pr.id, "human").is_err(), "已拒绝的不能再批准");
        assert!(create(&p, &idx, "rm_rf", "", "").is_err());
        let _ = root;
    }

    fn backdate_tree(dir: &std::path::Path, secs_ago: u64) {
        use std::time::{Duration, SystemTime};
        let t = SystemTime::now() - Duration::from_secs(secs_ago);
        fn apply(p: &std::path::Path, t: SystemTime) {
            let times = std::fs::FileTimes::new().set_accessed(t).set_modified(t);
            if std::fs::symlink_metadata(p).map(|m| m.is_dir()).unwrap_or(false) {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    std::fs::OpenOptions::new()
                        .access_mode(0x0100)
                        .custom_flags(0x0200_0000)
                        .open(p)
                        .unwrap()
                        .set_times(times)
                        .unwrap();
                }
                #[cfg(not(windows))]
                {
                    std::fs::File::open(p).unwrap().set_times(times).unwrap();
                }
            } else {
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(p)
                    .unwrap()
                    .set_times(times)
                    .unwrap();
            }
        }
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if fs::symlink_metadata(&p).map(|m| m.is_dir()).unwrap_or(false) {
                backdate_tree(&p, secs_ago);
            } else {
                apply(&p, t);
            }
        }
        apply(dir, t);
    }

    #[test]
    fn clean_dirs_proposal_flow_quarantine_and_restore() {
        let (root, p) = temp_project("clean-dirs-flow");
        let idx = p.index().unwrap();

        fs::create_dir_all(root.join("web/node_modules/demo")).unwrap();
        fs::write(
            root.join("web/node_modules/demo/pkg.js"),
            "module.exports = '原始依赖内容';\n",
        )
        .unwrap();
        backdate_tree(&root.join("web/node_modules"), 3 * 86_400);

        // 无关项目代码与源文件
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();

        assert_eq!(KINDS.len(), 5);
        assert!(KINDS.contains(&"clean_dirs"));

        // 缺 paths 直接报错
        assert!(create(&p, &idx, "clean_dirs", r#"{}"#, "缺参数").is_err());

        let args = json!({
            "paths": ["web/node_modules", "_npx", "../outside", ".quillbox/index"],
            "min_idle_days": 0.0
        })
        .to_string();

        let (pr, prev_summary) = create(&p, &idx, "clean_dirs", &args, "回收闲置依赖目录").unwrap();
        assert_eq!(pr.status, "pending");
        assert!(prev_summary.contains("将隔离 1 个目录"), "{prev_summary}");
        assert!(prev_summary.contains("跳过 3 个"), "{prev_summary}");
        assert!(root.join("web/node_modules/demo/pkg.js").is_file(), "提议阶段不移动");

        // preview_value 结构化审批视图
        let pv = preview_value(&p, &idx, "clean_dirs", &pr.args).unwrap();
        assert_eq!(pv["kind"], "clean_dirs");
        assert_eq!(pv["risk_level"], "medium");
        assert_eq!(pv["preview"]["items"].as_array().unwrap().len(), 1);
        assert_eq!(pv["preview"]["skipped"].as_array().unwrap().len(), 3);

        // 批准执行：目录移入隔离批次而非永久删除
        let done = approve(&p, &idx, &pr.id, "human").unwrap();
        assert_eq!(done.status, "approved");
        assert!(done.result.contains("批次 env-") && done.result.contains("恢复命令"), "{}", done.result);
        assert!(!root.join("web/node_modules").exists(), "批准后原目录已移入隔离区");
        assert!(root.join("src/main.rs").is_file(), "无关代码文件未被触碰");

        // 从 result 提取批次号并恢复
        let batch_id = done
            .result
            .split("批次 ")
            .nth(1)
            .and_then(|s| s.split('，').next())
            .unwrap()
            .to_string();
        let restored = diskledger::restore_batch(&p, &batch_id, false).unwrap();
        assert_eq!(restored["restored_count"], 1, "{restored}");
        assert_eq!(
            fs::read_to_string(root.join("web/node_modules/demo/pkg.js")).unwrap(),
            "module.exports = '原始依赖内容';\n",
            "恢复后内容与原始字节一致"
        );
        assert_eq!(
            fs::read_to_string(root.join("src/main.rs")).unwrap(),
            "fn main() {}\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clean_dirs_empty_safe_plan_fails_honestly_and_preview_risk_levels() {
        let (root, p) = temp_project("clean-dirs-honest");
        let idx = p.index().unwrap();

        // 只传受保护/越界路径 → approve 报错且提案保持 pending
        fs::create_dir_all(root.join("_npx")).unwrap();
        fs::write(root.join("_npx/tool.js"), "x").unwrap();
        let (pr, _) = create(
            &p,
            &idx,
            "clean_dirs",
            r#"{"paths":["_npx","../outside"]}"#,
            "试图清理保护目录",
        )
        .unwrap();
        let err = approve(&p, &idx, &pr.id, "human").unwrap_err();
        assert!(format!("{err}").contains("没有满足安全条件"), "{err}");
        assert_eq!(
            idx.proposal(&pr.id).unwrap().unwrap().status,
            "pending",
            "未执行成功的提案不得标记为 approved"
        );

        // preview_value 各类型 risk_level 与结构化字段
        let purge = preview_value(&p, &idx, "trash_purge", r#"{"days":0}"#).unwrap();
        assert_eq!(purge["risk_level"], "high");
        assert!(purge["preview"].get("purged").is_some());
        assert_eq!(preview_value(&p, &idx, "gc", "").unwrap()["risk_level"], "low");
        assert_eq!(
            preview_value(&p, &idx, "cache_clean", "").unwrap()["risk_level"],
            "low"
        );
        assert_eq!(
            preview_value(&p, &idx, "adopt_all", "").unwrap()["risk_level"],
            "medium"
        );
        assert!(preview_value(&p, &idx, "unknown", "").is_err());
        assert!(preview_value(&p, &idx, "clean_dirs", "").is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
