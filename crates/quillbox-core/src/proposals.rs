//! 提案-批准台账（Proposal / Approval Ledger）—— 「缰绳工程」的核心件。
//!
//! Agent 只能 **提议** 破坏性动作（gc / trash_purge / adopt_all / cache_clean），
//! 由人执行 `qb approve <id>` 后才真正生效；批准/拒绝都写审计事件。

use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::index::{now, Index};
use crate::model::Proposal;
use crate::project::Project;
use crate::{adopt, guard, lifecycle, scan, trash};

pub const KINDS: [&str; 4] = ["gc", "trash_purge", "adopt_all", "cache_clean"];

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
        _ => unreachable!(),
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
}
