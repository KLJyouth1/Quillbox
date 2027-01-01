//! MCP 工具 schema token 账本：按 `tools/list` 实际下发的单个工具完整 JSON 估算 token。

use quillbox_core::context::estimate_tokens;
use serde_json::{json, Value};

fn tool_group(short_name: &str) -> &'static str {
    match short_name {
        "status" | "recall" | "list" | "read" | "context" => "检索",
        "strays" | "adopt" | "write_doc" | "import" | "reuse" => "收容",
        "guard" | "preflight" | "propose" | "proposals" | "lint" | "gc_preview" | "handoff"
        | "audit" => "治理",
        _ => "扩展体检",
    }
}

fn has_all_annotations(spec: &Value) -> bool {
    let Some(ann) = spec.get("annotations") else {
        return false;
    };
    ["readOnlyHint", "destructiveHint", "idempotentHint", "openWorldHint"]
        .iter()
        .all(|k| ann.get(k).is_some_and(Value::is_boolean))
}

/// 返回指定 profile（`core` / `readonly` / `full`）的 MCP schema token 估算账本 JSON。
/// 未知 profile 与 `tool_specs_for_profile` 一致回退为 `core`。
pub fn schema_stats(profile: &str) -> Value {
    let p = match profile {
        "readonly" => "readonly",
        "full" => "full",
        _ => "core",
    };
    let specs = crate::tool_specs_for_profile(p);
    let mut tools = Vec::with_capacity(specs.len());
    let mut total_tokens = 0usize;
    let mut total_bytes = 0usize;
    let mut annotations_complete = true;

    for spec in &specs {
        let serialized = serde_json::to_string(spec).unwrap_or_default();
        let bytes = serialized.len();
        let tokens = estimate_tokens(&serialized);
        let description = spec
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        let name = spec
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let short = name.strip_prefix("quillbox_").unwrap_or(&name);
        total_tokens += tokens;
        total_bytes += bytes;
        if !has_all_annotations(spec) {
            annotations_complete = false;
        }
        tools.push(json!({
            "name": name,
            "group": tool_group(short),
            "tokens": tokens,
            "description_tokens": estimate_tokens(description),
            "bytes": bytes,
        }));
    }

    let context_200k_pct = ((total_tokens as f64 / 200_000.0 * 100.0) * 100.0).round() / 100.0;
    json!({
        "profile": p,
        "tool_count": specs.len(),
        "total_tokens": total_tokens,
        "total_bytes": total_bytes,
        "context_200k_pct": context_200k_pct,
        "annotations_complete": annotations_complete,
        "tools": tools,
        "note": "按 tools/list 单个工具 JSON 序列化后以 Quillbox token 估算口径（中文 1 字≈1 token，ASCII 4 字符≈1 token）估算；未计入 MCP 客户端额外包装开销，实际账单以客户端为准"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_stats_invariants() {
        let ro = schema_stats("readonly");
        let core = schema_stats("core");
        let full = schema_stats("full");
        let unknown = schema_stats("does-not-exist");

        assert_eq!(ro["tool_count"], 8);
        assert_eq!(core["tool_count"], 18);
        assert_eq!(full["tool_count"], 22);
        assert_eq!(unknown["profile"], "core");
        assert_eq!(unknown["total_tokens"], core["total_tokens"]);

        assert!(ro["total_tokens"].as_u64().unwrap() > 0);
        assert!(ro["total_tokens"].as_u64().unwrap() < core["total_tokens"].as_u64().unwrap());
        assert!(core["total_tokens"].as_u64().unwrap() < full["total_tokens"].as_u64().unwrap());
        assert!(ro["annotations_complete"] == json!(true));
        assert!(core["annotations_complete"] == json!(true));
        assert!(full["annotations_complete"] == json!(true));

        for st in [&ro, &core, &full] {
            let sum_t: u64 = st["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["tokens"].as_u64().unwrap())
                .sum();
            let sum_b: u64 = st["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["bytes"].as_u64().unwrap())
                .sum();
            assert_eq!(sum_t, st["total_tokens"].as_u64().unwrap());
            assert_eq!(sum_b, st["total_bytes"].as_u64().unwrap());
            for t in st["tools"].as_array().unwrap() {
                assert!(t["description_tokens"].as_u64().unwrap() > 0);
            }
        }

        let groups: Vec<&str> = full["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["group"].as_str().unwrap())
            .collect();
        for g in ["检索", "收容", "治理", "扩展体检"] {
            assert!(groups.contains(&g), "缺少分组 {g}");
        }
    }
}
