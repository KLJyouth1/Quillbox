//! 向项目根的 `AGENTS.md` 注入约定块，让每个 Agent 一进来就知道产物该写哪。
//! 块内容由 Quillbox 维护，重复执行是幂等的。

use std::fs;
use std::path::Path;

use crate::error::Result;
use crate::meta_io::write_atomic;

pub const BEGIN: &str = "<!-- quillbox:begin -->";
pub const END: &str = "<!-- quillbox:end -->";

pub fn ensure_block(root: &Path) -> Result<()> {
    let path = root.join("AGENTS.md");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let next = apply(&existing);
    if next != existing {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_atomic(&path, &next)?;
    }
    Ok(())
}

pub fn apply(existing: &str) -> String {
    let block = block_content();
    match (existing.find(BEGIN), existing.find(END)) {
        (Some(b), Some(e)) if e > b => {
            let tail = &existing[e + END.len()..];
            let mut out = String::from(&existing[..b]);
            out.push_str(&block);
            out.push_str(tail);
            out
        }
        _ => {
            let mut out = existing.to_string();
            if !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            out.push_str(&block);
            out.push('\n');
            out
        }
    }
}

fn block_content() -> String {
    format!(
        "{BEGIN}
## Quillbox 文档收容约定（自动生成，勿手改）

本项目用 Quillbox 管理 Agent 产出的文档与脚本。请遵守：

1. **不要在项目根目录创建 md 或脚本文件。** 产物写到受管目录：
   - 文档 → `.quillbox/docs/`
   - 脚本 → `.quillbox/scripts/`
   - 临时/中间产物 → `.quillbox/cache/`（可随时被清空）
2. 每个文件开头写明身份。md 用 YAML frontmatter：
   ```yaml
   ---
   qb_kind: doc        # doc | script | report | log
   qb_status: draft    # draft | active | stale | archived
   qb_source: agent
   qb_task: 一句话说明这个文件解决什么问题
   qb_tags: [模块, 主题]
   ---
   ```
   脚本用首行注释：`# qb-meta: {{\"kind\":\"script\",\"status\":\"draft\",...}}`
   其余字段（qb_id / qb_created / qb_updated / qb_hash / qb_ttl_days）由 Quillbox 自动维护，不要手写。
3. **先查再写、先复用再新建**：动手前先用 `qb recall \"<关键词>\"` 或 MCP 工具 `quillbox_recall` 查已有资料；写脚本前先用 `qb reuse \"<关键词>\"` 看项目内与全局库里有没有可复用的脚本。查不到就如实说明没有。
4. `doc` / `script` 长期保留；`report` / `log` 会在到期后被标记 stale 并提示清理，别把长期知识写成 report。
5. 清理只用 `qb` 命令，不要自己 `rm` 受管目录里的文件——删除必须经过回收站。破坏性动作（gc / trash_purge）用 `qb propose <kind> --reason ...` 登记提案并附预演，由人 `qb approve <id>` 执行。
6. 程序化访问可用 MCP 服务器 `quillbox-mcp`（stdio）：`quillbox_status / recall / list / read / write_doc / strays / adopt / guard / gc_preview`。MCP 另有 `quillbox_preflight / quillbox_propose / quillbox_proposals`；**不提供 approve 工具**，批准只能由人完成。收尾前运行 `qb preflight`（或 `quillbox_preflight`），未通过时如实汇报。

{END}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_then_replaces_idempotently() {
        let first = apply("");
        assert!(first.contains(BEGIN));
        assert!(first.contains("不要在项目根目录创建"));

        let second = apply(&first);
        assert_eq!(first, second);
    }

    #[test]
    fn keeps_user_content() {
        let user = "# 我的项目\n\n一些说明\n";
        let merged = apply(user);
        assert!(merged.starts_with("# 我的项目"));
        assert!(merged.contains(BEGIN));

        let again = apply(&merged);
        assert_eq!(merged, again);
    }
}
