//! 交接包（Handoff Pack）：会话结束 / 换人 / 换 agent 时的结构化交接。
//!
//! 复用 preflight + audit + 文件现状 + 知识卡，零新数据源；本质是把「carry/handoff 判据」产品化。

use serde::Serialize;

use crate::error::Result;
use crate::index::{age_days, now, Index};
use crate::model::{Kind, Status};
use crate::preflight;
use crate::project::Project;
use crate::trash;

#[derive(Debug, Clone, Serialize)]
pub struct HandoffPack {
    pub generated_at: String,
    pub project: String,
    pub days: i64,
    pub ok: bool,
    pub open_risks: usize,
    pub pending_proposals: usize,
    pub text: String,
}

pub fn build(p: &Project, idx: &Index, days: i64) -> Result<HandoffPack> {
    let pf = preflight::run(p, idx, false, false)?;
    let events: Vec<_> = idx
        .events(None, 200)?
        .into_iter()
        .filter(|e| days <= 0 || age_days(&e.at) <= days)
        .collect();
    let entries = idx.all()?;
    let counts = idx.count_by_status()?;
    let project = p
        .root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    let mut text = String::new();
    text.push_str(&format!(
        "# Quillbox 交接包 · {project}\n\n- 生成时间：{}\n- 覆盖区间：最近 {days} 天 / 事件 {} 条\n\n",
        now(),
        events.len()
    ));

    text.push_str("## 现状\n\n");
    for (s, n) in &counts {
        text.push_str(&format!("- {s}：{n}\n"));
    }
    text.push_str(&format!(
        "- 游离产物：{}\n- 待批准提案：{}\n- 回收站：{}\n\n",
        pf.strays,
        pf.pending_proposals,
        trash::list(p)?.len()
    ));

    text.push_str("## 未决风险（preflight）\n\n");
    if pf.issues.is_empty() && pf.strays == 0 {
        text.push_str("- 无阻塞项\n\n");
    } else {
        for i in pf.issues.iter().take(10) {
            let loc = match i.line {
                Some(n) => format!("{}:{}", i.rel_path, n),
                None => i.rel_path.clone(),
            };
            text.push_str(&format!("- [{}] {} `{}` — {}\n", i.severity, i.rule, loc, i.message));
        }
        if pf.issues.len() > 10 {
            text.push_str(&format!(
                "- …另有 {} 条，运行 qb lint / qb preflight 查看\n",
                pf.issues.len() - 10
            ));
        }
        if pf.strays > 0 {
            text.push_str(&format!(
                "- 游离产物 {} 个（qb adopt --all 或 qb propose adopt_all）\n",
                pf.strays
            ));
        }
        text.push('\n');
    }

    text.push_str("## 最近变更\n\n");
    if events.is_empty() {
        text.push_str("- 区间内无审计事件\n\n");
    } else {
        let rel_by_id: std::collections::HashMap<&str, &str> = entries
            .iter()
            .map(|e| (e.meta.id.as_str(), e.rel_path.as_str()))
            .collect();
        for e in events.iter().take(8) {
            let target = rel_by_id.get(e.file_id.as_str()).copied().unwrap_or(&e.file_id);
            text.push_str(&format!("- {} {} `{}` {}\n", e.at, e.action, target, e.detail));
        }
        text.push('\n');
    }

    text.push_str("## 关键知识\n\n");
    let mut cards: Vec<_> = entries
        .iter()
        .filter(|e| e.meta.kind == Kind::Card && e.meta.status == Status::Active)
        .collect();
    cards.sort_by(|a, b| b.meta.updated.cmp(&a.meta.updated));
    if !cards.is_empty() {
        text.push_str("### 生效知识卡\n\n");
        for c in cards.iter().take(5) {
            text.push_str(&format!("- {}（`{}`）\n", c.title, c.rel_path));
        }
        text.push('\n');
    }
    let mut top: Vec<_> = entries.iter().filter(|e| e.refs > 0).collect();
    top.sort_by(|a, b| b.refs.cmp(&a.refs).then_with(|| a.rel_path.cmp(&b.rel_path)));
    if !top.is_empty() {
        text.push_str("### 被引用最多的文档\n\n");
        for t in top.iter().take(5) {
            text.push_str(&format!("- {}（`{}`，refs {}）\n", t.title, t.rel_path, t.refs));
        }
        text.push('\n');
    }

    text.push_str("## 下一步建议\n\n");
    if pf.pending_proposals > 0 {
        text.push_str(&format!(
            "- 有待批准提案 {} 条：qb approvals → qb approve <id>（批准由人执行）\n",
            pf.pending_proposals
        ));
    }
    if pf.strays > 0 {
        text.push_str("- 收编游离产物：qb adopt --all 或 qb propose adopt_all\n");
    }
    let expired_warn = pf
        .issues
        .iter()
        .filter(|i| i.rule == "expired" && i.severity == "warn")
        .count();
    if expired_warn > 0 {
        text.push_str(&format!("- {expired_warn} 个到期未处理：qb tick 后 qb propose gc\n"));
    }
    text.push_str("- 收尾前：qb preflight（未通过不要宣布完成）\n");

    Ok(HandoffPack {
        generated_at: now(),
        project,
        days,
        ok: pf.ok,
        open_risks: pf.issues.len(),
        pending_proposals: pf.pending_proposals,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn handoff_composes_status_risks_changes_and_next_steps() {
        let root = std::env::temp_dir().join(format!("qb-handoff-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        fs::write(
            root.join(".quillbox/cards/结论卡.md"),
            "---\nqb_kind: card\nqb_status: active\n---\n\n# 结论卡\n\n## 结论\n\n- 有证据（证据：方案.md）\n",
        )
        .unwrap();
        fs::write(
            root.join(".quillbox/docs/方案.md"),
            "# 方案\n\n这是方案正文，包含足够长度以通过最短检查。\n",
        )
        .unwrap();
        fs::write(root.join("游离说明.md"), "# 游离\n\n根目录游离产物，交接时提示收编。\n").unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        let pack = build(&p, &idx, 7).unwrap();
        assert!(pack.text.starts_with("# Quillbox 交接包"));
        assert!(pack.text.contains("## 现状"));
        assert!(pack.text.contains("## 未决风险（preflight）"));
        assert!(pack.text.contains("## 最近变更"));
        assert!(pack.text.contains("## 关键知识"));
        assert!(pack.text.contains("结论卡"));
        assert!(pack.text.contains("## 下一步建议"));
        assert!(pack.text.contains("游离产物"));
        assert!(!pack.ok);
        assert_eq!(pack.pending_proposals, 0);
    }
}
