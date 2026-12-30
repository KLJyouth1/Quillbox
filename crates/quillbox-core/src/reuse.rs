//! 脚本复用：先查后建。
//!
//! 在项目内（以及可选的跨项目全局库）找可以复用的脚本：
//! 1. 块级全文检索（只保留 `kind == script`）；
//! 2. 兜底的文件名 / 标题 / 标签 / 任务包含匹配（脚本文件名不进全文索引）。
//! 查不到就如实返回 `found: false`，提示新建时写到受管目录并补 task / tags。

use std::collections::HashSet;

use serde::Serialize;

use crate::error::Result;
use crate::index::{Filter, Index};
use crate::project::Project;

#[derive(Debug, Clone, Serialize)]
pub struct ReuseCandidate {
    /// `project` | `global`
    pub scope: String,
    pub id: String,
    pub rel_path: String,
    pub title: String,
    pub size: u64,
    pub tags: Vec<String>,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReuseReport {
    pub query: String,
    pub found: bool,
    pub candidates: Vec<ReuseCandidate>,
}

/// `global` 传入全局库的 (Project, Index) 时一并检索，结果带 `scope` 区分。
pub fn find(
    p: &Project,
    idx: &Index,
    query: &str,
    limit: usize,
    global: Option<(&Project, &Index)>,
) -> Result<ReuseReport> {
    let take = limit.max(1);
    let mut candidates = search_scripts(p, idx, query, take, "project")?;
    if let Some((gp, gidx)) = global {
        candidates.extend(search_scripts(gp, gidx, query, take, "global")?);
    }
    let mut seen: HashSet<String> = HashSet::new();
    candidates.retain(|c| seen.insert(format!("{}:{}", c.scope, c.rel_path)));
    candidates.truncate(take);
    Ok(ReuseReport {
        query: query.to_string(),
        found: !candidates.is_empty(),
        candidates,
    })
}

fn search_scripts(
    _p: &Project,
    idx: &Index,
    query: &str,
    limit: usize,
    scope: &str,
) -> Result<Vec<ReuseCandidate>> {
    let mut out: Vec<ReuseCandidate> = Vec::new();
    let mut hit_ids: HashSet<String> = HashSet::new();

    // 1) 全文检索（脚本正文含注释说明，例如 `# 缓存预热脚本…`）
    for h in idx.search_chunks(query, (limit * 8).max(32))? {
        if h.kind != "script" || hit_ids.contains(&h.file_id) {
            continue;
        }
        if let Some(e) = idx.get(&h.file_id)? {
            hit_ids.insert(e.meta.id.clone());
            out.push(ReuseCandidate {
                scope: scope.to_string(),
                id: e.meta.id,
                rel_path: e.rel_path,
                title: e.title,
                size: e.size,
                tags: e.meta.tags,
                snippet: h.snippet,
            });
            if out.len() >= limit * 2 {
                break;
            }
        }
    }

    // 2) 文件名 / 标题 / 标签 / 任务 的包含匹配
    let q = query.trim().to_lowercase();
    if !q.is_empty() && out.len() < limit * 2 {
        for e in idx.list(&Filter {
            kind: Some("script".into()),
            ..Default::default()
        })? {
            if hit_ids.contains(&e.meta.id) {
                continue;
            }
            let hay = format!("{} {} {} {}", e.rel_path, e.title, e.meta.task, e.meta.tags.join(" "))
                .to_lowercase();
            if hay.contains(&q) {
                hit_ids.insert(e.meta.id.clone());
                out.push(ReuseCandidate {
                    scope: scope.to_string(),
                    id: e.meta.id,
                    rel_path: e.rel_path,
                    title: e.title.clone(),
                    size: e.size,
                    tags: e.meta.tags,
                    snippet: if e.summary.is_empty() {
                        e.title.clone()
                    } else {
                        e.summary.clone()
                    },
                });
                if out.len() >= limit * 2 {
                    break;
                }
            }
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_project(name: &str) -> (PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-reuse-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    #[test]
    fn finds_scripts_by_content_and_filename_and_reports_absent() {
        let (root, p) = temp_project("a");
        fs::write(
            root.join(".quillbox/scripts/warmup.sh"),
            "#!/usr/bin/env bash\n# 缓存预热脚本：启动后分批预热热点 key\necho warming up\n",
        )
        .unwrap();
        fs::write(
            root.join(".quillbox/scripts/cleanup_logs.py"),
            "#!/usr/bin/env python\n# 清理过期日志文件\nimport os\n",
        )
        .unwrap();
        // 普通文档不该出现在脚本复用候选里
        fs::write(root.join(".quillbox/docs/说明.md"), "# 预热说明\n\n预热流程文档。\n").unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        // 正文命中
        let r = find(&p, &idx, "预热", 5, None).unwrap();
        assert!(r.found);
        assert!(r.candidates.iter().any(|c| c.rel_path == ".quillbox/scripts/warmup.sh"
            && c.scope == "project"
            && c.snippet.contains("预热")));
        assert!(r.candidates.iter().all(|c| c.rel_path.ends_with(".sh") || c.rel_path.ends_with(".py")),
            "不能混入文档: {:?}", r.candidates);

        // 文件名兜底（warmup 不在全文索引里）
        let r = find(&p, &idx, "warmup", 5, None).unwrap();
        assert!(r.candidates.iter().any(|c| c.rel_path.ends_with("warmup.sh")));

        // 查不到就是 absent
        let r = find(&p, &idx, "zzq-不存在的脚本xyz", 5, None).unwrap();
        assert!(!r.found && r.candidates.is_empty());
    }

    #[test]
    fn searches_global_store_when_provided() {
        let (root, p) = temp_project("p");
        fs::write(root.join(".quillbox/scripts/local.sh"), "# 本地部署脚本\necho local\n").unwrap();
        p.sync().unwrap();

        let (groot, gp) = temp_project("g");
        fs::write(groot.join(".quillbox/scripts/deploy_prod.sh"), "# 生产部署脚本\nkubectl apply\n").unwrap();
        gp.sync().unwrap();

        let idx = p.index().unwrap();
        let gidx = gp.index().unwrap();
        let r = find(&p, &idx, "部署", 5, Some((&gp, &gidx))).unwrap();
        assert!(r.candidates.iter().any(|c| c.scope == "project" && c.rel_path.ends_with("local.sh")));
        assert!(r.candidates.iter().any(|c| c.scope == "global" && c.rel_path.ends_with("deploy_prod.sh")));

        // 仅项目内 → 看不到全局
        let r = find(&p, &idx, "部署", 5, None).unwrap();
        assert!(r.candidates.iter().all(|c| c.scope == "project"));
    }
}
