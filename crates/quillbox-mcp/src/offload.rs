//! MCP 大载荷落盘与缓存 TTL / 容量自清理。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use quillbox_core::context::estimate_tokens;
use quillbox_core::meta_io;
use serde_json::{json, Value};

pub const OFFLOAD_REL_DIR: &str = ".quillbox/cache/mcp-out";
pub const OFFLOAD_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
pub const OFFLOAD_MAX_BYTES: u64 = 32 * 1024 * 1024;

static SWEPT_ROOTS: OnceLock<Mutex<BTreeSet<PathBuf>>> = OnceLock::new();

pub fn offload_dir(root: &Path) -> PathBuf {
    root.join(".quillbox")
        .join("cache")
        .join("mcp-out")
}

/// 纯函数：按修改时间决定需要清理的文件。
/// - 早于 `now - max_age`（`age >= max_age`）的文件全部过期淘汰；
/// - 未过期文件合计字节若超过 `max_bytes`，按 mtime 从最旧开始继续淘汰直到不超过上限。
pub fn select_eviction(
    mut files: Vec<(PathBuf, SystemTime, u64)>,
    now: SystemTime,
    max_age: Duration,
    max_bytes: u64,
) -> Vec<PathBuf> {
    files.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let mut evict = Vec::new();
    let mut survivors: Vec<(PathBuf, u64)> = Vec::new();
    let mut remaining_bytes = 0u64;

    for (path, mtime, size) in &files {
        let expired = now
            .duration_since(*mtime)
            .map(|age| age >= max_age)
            .unwrap_or(false);
        if expired {
            evict.push(path.clone());
        } else {
            remaining_bytes = remaining_bytes.saturating_add(*size);
            survivors.push((path.clone(), *size));
        }
    }

    for (path, size) in survivors {
        if remaining_bytes <= max_bytes {
            break;
        }
        evict.push(path);
        remaining_bytes = remaining_bytes.saturating_sub(size);
    }
    evict
}

/// 每个进程对每个项目根目录最多执行一次的后台式清扫（失败静默忽略）。
pub fn sweep_offload_cache_once(root: &Path) {
    let key = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let set = SWEPT_ROOTS.get_or_init(|| Mutex::new(BTreeSet::new()));
    let already = {
        let mut guard = set.lock().unwrap_or_else(|e| e.into_inner());
        !guard.insert(key)
    };
    if already {
        return;
    }
    sweep_offload_cache_now(root);
}

/// 立即执行一次 mcp-out 清扫（仅供单测与内部调用）。
pub fn sweep_offload_cache_now(root: &Path) {
    let dir = offload_dir(root);
    let Ok(rd) = fs::read_dir(&dir) else {
        return;
    };
    let now = SystemTime::now();
    let mut files = Vec::new();
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let Ok(md) = entry.metadata() else {
            continue;
        };
        let mtime = md.modified().unwrap_or(now);
        files.push((entry.path(), mtime, md.len()));
    }
    for victim in select_eviction(files, now, OFFLOAD_MAX_AGE, OFFLOAD_MAX_BYTES) {
        if victim.parent() == Some(dir.as_path()) {
            let _ = fs::remove_file(victim);
        }
    }
}

fn excerpt_chars(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// 当序列化结果超出预算时把完整结果写入 `.quillbox/cache/mcp-out/` 并返回紧凑摘要 JSON；
/// 未超预算、关闭 offload、或写盘失败时原样返回 `pretty_text`。
pub fn render_or_offload(
    root: Option<&Path>,
    tool_name: &str,
    args: &Value,
    val: &Value,
    default_budget: usize,
) -> String {
    let pretty_text = serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string());
    if tool_name == "quillbox_status" {
        return pretty_text;
    }
    if !args
        .get("offload")
        .and_then(Value::as_bool)
        .unwrap_or(true)
    {
        return pretty_text;
    }
    let budget = args
        .get("max_return_tokens")
        .and_then(Value::as_u64)
        .map(|x| x as usize)
        .filter(|&b| b >= 512)
        .unwrap_or(default_budget.max(512));
    let orig_tokens = estimate_tokens(&pretty_text);
    if orig_tokens <= budget {
        return pretty_text;
    }
    let Some(root) = root else {
        return pretty_text;
    };

    let (file_body, ext, format_name, preview_src, full_tokens_est) =
        if let Some(t) = val.get("text").and_then(Value::as_str) {
            let tok = estimate_tokens(t);
            (t.to_string(), "md", "markdown", t, tok)
        } else {
            let tok = orig_tokens;
            (pretty_text.clone(), "json", "json", pretty_text.as_str(), tok)
        };

    let hash = meta_io::content_hash(&pretty_text);
    let short_hash = &hash[..16.min(hash.len())];
    let file_name = format!("{short_hash}.{ext}");
    let dir = offload_dir(root);
    if fs::create_dir_all(&dir).is_err() {
        return pretty_text;
    }
    let file_path = dir.join(&file_name);
    if fs::write(&file_path, file_body.as_bytes()).is_err() {
        return pretty_text;
    }
    if !file_path.is_file() {
        return pretty_text;
    }

    let full_ref = format!("{OFFLOAD_REL_DIR}/{file_name}");
    let summary = if let Some(hits) = val.get("hits").and_then(Value::as_array) {
        let tier = val
            .get("tier")
            .and_then(Value::as_str)
            .or_else(|| {
                val.get("confidence")
                    .and_then(|c| c.get("tier"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("");
        let top3: Vec<String> = hits
            .iter()
            .take(3)
            .map(|h| {
                format!(
                    "{}（{}）",
                    h.get("title").and_then(Value::as_str).unwrap_or(""),
                    h.get("rel_path").and_then(Value::as_str).unwrap_or("")
                )
            })
            .collect();
        let top_note = if top3.is_empty() {
            String::new()
        } else {
            format!("；靠前命中：{}", top3.join("；"))
        };
        format!(
            "检索到 {} 条命中（tier={tier}），完整结果已落盘到 {full_ref}{top_note}",
            hits.len()
        )
    } else if let Some(t) = val.get("text").and_then(Value::as_str) {
        let sections: Vec<&str> = t
            .lines()
            .filter(|l| {
                let trimmed = l.trim_start_matches('#');
                l.starts_with('#') && trimmed.starts_with(' ')
            })
            .take(8)
            .collect();
        let sec_note = if sections.is_empty() {
            String::new()
        } else {
            format!("；章节目录：{}", sections.join(" | "))
        };
        format!(
            "共生成约 {orig_tokens} tokens 内容，超出返回预算 {budget}，已落盘到 {full_ref}{sec_note}"
        )
    } else {
        let keys: Vec<&str> = val
            .as_object()
            .map(|m| m.keys().take(16).map(String::as_str).collect())
            .unwrap_or_default();
        format!(
            "结果约 {orig_tokens} tokens 超出预算 {budget}，完整 JSON 已落盘到 {full_ref}，顶层字段：{}",
            keys.join(", ")
        )
    };

    let preview_chars = budget.clamp(120, 1200);
    let preview = excerpt_chars(preview_src, preview_chars);
    let mut compact = json!({
        "offloaded": true,
        "summary": summary,
        "full_ref": full_ref,
        "full_format": format_name,
        "preview": preview,
        "original_tokens_estimate": orig_tokens,
        "budget_tokens": budget,
        "full_tokens_estimate": full_tokens_est,
        "expires_after_days": 7,
        "next_step": "完整内容未塞入上下文以节省 token。用 quillbox_read(ref=full_ref, line_start=1, line_end=80) 按需分段读取；或调大 max_return_tokens / 缩小 limit 重新查询。"
    });
    let compact_str = serde_json::to_string(&compact).unwrap_or_default();
    compact["returned_tokens_estimate"] = json!(estimate_tokens(&compact_str));
    serde_json::to_string_pretty(&compact).unwrap_or_else(|_| compact.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eviction_pure_fn_age_and_cap_order() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000);
        let old1 = now - Duration::from_secs(9 * 24 * 3600);
        let old2 = now - Duration::from_secs(8 * 24 * 3600);
        let fresh_old = now - Duration::from_secs(3 * 24 * 3600);
        let fresh_mid = now - Duration::from_secs(2 * 24 * 3600);
        let fresh_new = now - Duration::from_secs(24 * 3600);

        // 1) 仅按 TTL：未超龄且不超容量 → 空
        let none = select_eviction(
            vec![(PathBuf::from("a"), fresh_old, 100)],
            now,
            OFFLOAD_MAX_AGE,
            OFFLOAD_MAX_BYTES,
        );
        assert!(none.is_empty());

        // 2) TTL 过期全部淘汰（即使容量未满）
        let ttl_evict = select_eviction(
            vec![
                (PathBuf::from("old2"), old2, 10),
                (PathBuf::from("fresh"), fresh_new, 10),
                (PathBuf::from("old1"), old1, 10),
            ],
            now,
            OFFLOAD_MAX_AGE,
            OFFLOAD_MAX_BYTES,
        );
        assert_eq!(
            ttl_evict,
            vec![PathBuf::from("old1"), PathBuf::from("old2")]
        );

        // 3) 容量超限时从最旧未过期开始淘汰，直到剩余 ≤ max_bytes
        let cap_evict = select_eviction(
            vec![
                (PathBuf::from("new"), fresh_new, 40),
                (PathBuf::from("old"), fresh_old, 40),
                (PathBuf::from("mid"), fresh_mid, 40),
                (PathBuf::from("expired"), old1, 10),
            ],
            now,
            OFFLOAD_MAX_AGE,
            50,
        );
        // expired 先因 TTL 淘汰；剩 old+mid+new=120 > 50 → 淘汰 old(剩80) → 淘汰 mid(剩40≤50) 停
        assert_eq!(
            cap_evict,
            vec![
                PathBuf::from("expired"),
                PathBuf::from("old"),
                PathBuf::from("mid")
            ]
        );
        assert!(!cap_evict.contains(&PathBuf::from("new")));
    }
}
