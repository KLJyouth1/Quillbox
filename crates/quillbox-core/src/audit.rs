//! 审计 / 交接报告：把审计事件、文件现状与体检提示汇总成可交接的 Markdown 或 JSON。
//!
//! 只读。事件来自 `events` 表（adopted / status / stale / archived / superseded / trashed），
//! 按 `--days` 过滤（0 = 全部），按时间倒序输出。

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::error::Result;
use crate::index::{age_days, now, Index};
use crate::lint::{self, LintIssue};
use crate::model::Event;
use crate::project::Project;

#[derive(Debug, Clone, Serialize, Default)]
pub struct AuditTotals {
    pub events: usize,
    pub files: usize,
    pub issues: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditFile {
    pub id: String,
    pub rel_path: String,
    pub kind: String,
    pub status: String,
    pub title: String,
    pub task: String,
    pub days_left: Option<i64>,
    pub updated: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditReport {
    pub generated_at: String,
    pub project: String,
    pub days: i64,
    pub totals: AuditTotals,
    pub by_action: Vec<(String, usize)>,
    pub events: Vec<Event>,
    pub files: Vec<AuditFile>,
    pub issues: Vec<LintIssue>,
}

pub fn audit(p: &Project, idx: &Index, days: i64) -> Result<AuditReport> {
    let events: Vec<Event> = idx
        .events(None, 100_000)?
        .into_iter()
        .filter(|e| days <= 0 || age_days(&e.at) <= days)
        .collect();

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for e in &events {
        *counts.entry(e.action.clone()).or_default() += 1;
    }

    let entries = idx.all()?;
    let files: Vec<AuditFile> = entries
        .iter()
        .map(|e| AuditFile {
            id: e.meta.id.clone(),
            rel_path: e.rel_path.clone(),
            kind: e.meta.kind.as_str().to_string(),
            status: e.meta.status.as_str().to_string(),
            title: e.title.clone(),
            task: e.meta.task.clone(),
            days_left: e.days_left,
            updated: e.meta.updated.clone(),
        })
        .collect();

    let issues = lint::lint(p, idx)?.issues;
    let project = p
        .root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    Ok(AuditReport {
        generated_at: now(),
        project,
        days,
        totals: AuditTotals {
            events: events.len(),
            files: files.len(),
            issues: issues.len(),
        },
        by_action: counts.into_iter().collect(),
        events,
        files,
        issues,
    })
}

fn action_label(a: &str) -> &str {
    match a {
        "adopted" => "收编",
        "status" => "状态变更",
        "stale" => "标记过期",
        "archived" => "归档",
        "superseded" => "被替代",
        "trashed" => "移入回收站",
        "restored" => "恢复",
        _ => a,
    }
}

fn esc(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// 渲染成 Markdown（用于交接文档 / 归档）。
pub fn render_markdown(r: &AuditReport) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Quillbox 审计报告 · {}\n\n", r.project));
    out.push_str(&format!("- 生成时间：{}\n", r.generated_at));
    out.push_str(&format!(
        "- 统计区间：{}\n",
        if r.days <= 0 {
            "全部".to_string()
        } else {
            format!("最近 {} 天", r.days)
        }
    ));
    out.push_str(&format!(
        "- 事件 {} 条 · 受管文件 {} 个 · 体检提示 {} 条\n\n",
        r.totals.events, r.totals.files, r.totals.issues
    ));

    out.push_str("## 事件统计\n\n");
    if r.by_action.is_empty() {
        out.push_str("（区间内没有审计事件）\n\n");
    } else {
        out.push_str("| 动作 | 次数 |\n| --- | --- |\n");
        for (a, n) in &r.by_action {
            out.push_str(&format!("| {}（{}） | {} |\n", action_label(a), a, n));
        }
        out.push('\n');
    }

    out.push_str("## 时间线\n\n");
    if r.events.is_empty() {
        out.push_str("（无）\n\n");
    } else {
        let rel_by_id: HashMap<&str, &str> = r
            .files
            .iter()
            .map(|f| (f.id.as_str(), f.rel_path.as_str()))
            .collect();
        out.push_str("| 时间 | 动作 | 文件 | 说明 |\n| --- | --- | --- | --- |\n");
        const MAX_ROWS: usize = 200;
        for e in r.events.iter().take(MAX_ROWS) {
            let target = rel_by_id.get(e.file_id.as_str()).copied().unwrap_or(&e.file_id);
            out.push_str(&format!(
                "| {} | {} | `{}` | {} |\n",
                e.at,
                action_label(&e.action),
                target,
                esc(&e.detail)
            ));
        }
        if r.events.len() > MAX_ROWS {
            out.push_str(&format!("\n（仅列最近 {MAX_ROWS} 条，共 {} 条）\n", r.events.len()));
        }
        out.push('\n');
    }

    out.push_str("## 文件现状\n\n");
    if r.files.is_empty() {
        out.push_str("（无受管文件）\n\n");
    } else {
        out.push_str("| 状态 | 类型 | 路径 | 标题 | 剩余 | 任务 |\n| --- | --- | --- | --- | --- | --- |\n");
        for f in &r.files {
            let left = match f.days_left {
                None => "长期".to_string(),
                Some(d) if d < 0 => format!("超期 {} 天", -d),
                Some(d) => format!("剩 {d} 天"),
            };
            out.push_str(&format!(
                "| {} | {} | `{}` | {} | {} | {} |\n",
                f.status,
                f.kind,
                f.rel_path,
                esc(&f.title),
                left,
                esc(&f.task)
            ));
        }
        out.push('\n');
    }

    out.push_str("## 体检提示\n\n");
    if r.issues.is_empty() {
        out.push_str("没有发现问题。\n");
    } else {
        for i in &r.issues {
            let loc = match i.line {
                Some(n) => format!("{}:{}", i.rel_path, n),
                None => i.rel_path.clone(),
            };
            out.push_str(&format!(
                "- [{}] {} `{}` — {}（建议：{}）\n",
                i.severity, i.rule, loc, i.message, i.hint
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{adopt, lifecycle, scan};
    use std::fs;
    use std::path::PathBuf;

    fn temp_project(name: &str) -> (PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-audit-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    #[test]
    fn audit_collects_events_files_and_issues() {
        let (root, _) = temp_project("flow");
        // 放宽 stale 清理等待期，便于直接 gc
        fs::write(root.join(".quillbox/config.toml"), "[policy]\nstale_gc_days = 0\n").unwrap();
        let p = Project::open(&root).unwrap();

        // 一篇过期报告：收编 → 拨旧时间 → tick → gc
        fs::write(root.join("压测报告.md"), "# 压测报告\n\n结论。\n").unwrap();
        let strays: Vec<String> = scan::scan_strays(&p).unwrap().into_iter().map(|s| s.rel_path).collect();
        adopt::adopt(&p, &strays, false).unwrap();

        let idx = p.index().unwrap();
        let e = idx.by_path(".quillbox/docs/压测报告.md").unwrap().unwrap();
        let mut m = e.meta.clone();
        m.updated = "2026-01-01T00:00:00Z".into();
        crate::meta_io::update_meta(&p.abs(&e.rel_path), &m).unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        lifecycle::tick(&p, &idx).unwrap();
        let idx = p.index().unwrap();
        lifecycle::gc(&p, &idx, false, false).unwrap();

        // 再来一篇正常文档（制造 lint 提示：孤立）
        fs::write(root.join(".quillbox/docs/没人链接.md"), "# 没人链接\n\n孤立文档。\n").unwrap();
        p.sync().unwrap();

        let idx = p.index().unwrap();
        let rep = audit(&p, &idx, 30).unwrap();
        assert_eq!(rep.project, root.file_name().unwrap().to_string_lossy());
        assert!(rep.totals.events >= 3, "events = {}", rep.totals.events);
        let actions: Vec<&str> = rep.by_action.iter().map(|(a, _)| a.as_str()).collect();
        for want in ["adopted", "stale", "trashed"] {
            assert!(actions.contains(&want), "缺少事件 {want}: {actions:?}");
        }
        assert_eq!(rep.totals.files, 1);
        assert!(rep.issues.iter().any(|i| i.rule == "orphan"));

        // 全部区间（days=0）与最近 30 天一致（事件都是刚发生的）
        let all = audit(&p, &idx, 0).unwrap();
        assert_eq!(all.totals.events, rep.totals.events);

        // Markdown 渲染
        let md = render_markdown(&rep);
        assert!(md.contains("# Quillbox 审计报告"));
        assert!(md.contains("收编（adopted）"));
        assert!(md.contains("移入回收站（trashed）"));
        assert!(md.contains(".quillbox/docs/没人链接.md"));
        assert!(md.contains("## 体检提示"));
        assert!(md.contains("orphan"));
        // 时间线里已删除的文件回退显示 id（文件不在 files 列表中）
        assert!(md.contains("qb-"));
    }
}
