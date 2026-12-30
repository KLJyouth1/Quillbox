//! 完成前自检门禁（PreCompletionChecklist 的本地实现）：一条命令聚合「能不能收尾」。
//!
//! 检查项：lint 全部规则（可含外部插件）+ 根目录游离产物 + 待批准提案提示。
//! `ok = errors == 0 && warns == 0 && strays == 0 && (!strict || infos == 0)`。

use serde::Serialize;

use crate::error::Result;
use crate::index::Index;
use crate::lint::{self, LintIssue, ValidationOutcome};
use crate::project::Project;
use crate::scan;

#[derive(Debug, Clone, Serialize, Default)]
pub struct PreflightReport {
    pub ok: bool,
    pub strict: bool,
    pub errors: usize,
    pub warns: usize,
    pub infos: usize,
    pub strays: usize,
    pub pending_proposals: usize,
    pub issues: Vec<LintIssue>,
    pub notes: Vec<String>,
    /// 统一校验结果（passed = 本报告的 ok）
    pub outcome: ValidationOutcome,
}

pub fn run(p: &Project, idx: &Index, strict: bool, plugins: bool) -> Result<PreflightReport> {
    let mut report = lint::lint(p, idx)?;
    if plugins {
        report.issues.extend(lint::run_external_plugins(p));
        lint::sort_issues(&mut report.issues);
    }
    let strays = scan::scan_strays(p)?.len();
    let pending_proposals = idx.count_pending_proposals()?;

    let mut out = PreflightReport {
        strict,
        strays,
        pending_proposals,
        ..Default::default()
    };
    out.errors = report.issues.iter().filter(|i| i.severity == "error").count();
    out.warns = report.issues.iter().filter(|i| i.severity == "warn").count();
    out.infos = report.issues.iter().filter(|i| i.severity == "info").count();
    out.outcome = lint::outcome(&report.issues);
    out.issues = report.issues;

    if strays > 0 {
        out.notes.push(format!(
            "{strays} 个游离产物：qb adopt --all，或让 agent 用 qb propose adopt_all"
        ));
    }
    if pending_proposals > 0 {
        out.notes.push(format!(
            "{pending_proposals} 条待批准提案：qb approvals（人执行 qb approve <id>）"
        ));
    }
    out.ok = out.errors == 0
        && out.warns == 0
        && strays == 0
        && (!strict || out.infos == 0);
    out.outcome.passed = out.ok;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adopt;
    use std::fs;

    #[test]
    fn preflight_fails_with_strays_and_passes_after_adopt() {
        let root = std::env::temp_dir().join(format!(
            "qb-preflight-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        fs::write(
            root.join("根目录游离说明.md"),
            "# 根目录游离说明\n\n这是一段足够长的正文，用来验证 preflight 门禁在存在游离产物时会失败。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();
        let rep = run(&p, &idx, false, false).unwrap();
        assert!(!rep.ok);
        assert_eq!(rep.strays, 1);
        assert!(!rep.notes.is_empty());

        let strays: Vec<String> = scan::scan_strays(&p)
            .unwrap()
            .into_iter()
            .map(|s| s.rel_path)
            .collect();
        adopt::adopt(&p, &strays, false).unwrap();
        let idx = p.index().unwrap();
        let rep = run(&p, &idx, false, false).unwrap();
        assert!(rep.ok, "收编后应通过（只剩 info）: {:?}", rep.issues);
        assert_eq!(rep.warns, 0);
        assert_eq!(rep.errors, 0);
    }
}
