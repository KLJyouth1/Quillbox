//! 文档分块：按 ATX 标题切节，块头带「标题路径」，记录 1-based 行区间（含端点）。
//!
//! 口径参考 Marguerite 的 chunker：
//! - 代码围栏（``` / ~~~）里的 `#` 不算标题；
//! - 标题按层级维护栈，路径用 ` > ` 连接（如 `部署 > 回滚步骤`）；
//! - 单块上限 600 字符（按 char 计），超长节按整行贪心切分，仍超长的单行按字符硬切；
//! - 行区间用于检索命中后回读原文出处（`line_start..=line_end`）。

use serde::{Deserialize, Serialize};

pub const MAX_CHARS: usize = 600;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chunk {
    /// 文档内序号（0 开始）
    pub idx: usize,
    /// 标题路径；前言（第一个标题之前）为空串
    pub heading_path: String,
    /// 1-based 起始行（含）
    pub line_start: usize,
    /// 1-based 结束行（含）
    pub line_end: usize,
    pub text: String,
}

/// 按扩展名选切分策略：Markdown 按标题切节，其余（脚本/日志/文本）按行切块。
pub fn split(rel_path: &str, body: &str) -> Vec<Chunk> {
    let ext = rel_path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut chunks = match ext.as_str() {
        "md" | "markdown" | "mdx" => split_markdown(body),
        _ => split_plain(body),
    };
    chunks.retain(|c| !c.text.trim().is_empty());
    for (i, c) in chunks.iter_mut().enumerate() {
        c.idx = i;
    }
    chunks
}

/// 非 Markdown 文本：整篇按行贪心切块，无标题路径。
pub fn split_plain(body: &str) -> Vec<Chunk> {
    let lines: Vec<(usize, &str)> = body
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l))
        .collect();
    split_lines_into_chunks(&lines, "")
}

/// Markdown：按 ATX 标题切节。
pub fn split_markdown(body: &str) -> Vec<Chunk> {
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut path = String::new();
    let mut current: Vec<(usize, &str)> = Vec::new();
    let mut fence: Option<&'static str> = None;

    for (i, line) in body.lines().enumerate() {
        let lineno = i + 1;
        let trimmed = line.trim_start();

        if let Some(f) = fence {
            current.push((lineno, line));
            if trimmed.starts_with(f) {
                fence = None;
            }
            continue;
        }
        if let Some(marker) = fence_marker(trimmed) {
            fence = Some(marker);
            current.push((lineno, line));
            continue;
        }
        if let Some((level, text)) = heading(line) {
            if !current.is_empty() {
                chunks.append(&mut split_lines_into_chunks(&current, &path));
                current.clear();
            }
            while stack.last().is_some_and(|(l, _)| *l >= level) {
                stack.pop();
            }
            stack.push((level, text));
            path = stack
                .iter()
                .map(|(_, t)| t.as_str())
                .collect::<Vec<_>>()
                .join(" > ");
            current.push((lineno, line));
            continue;
        }
        current.push((lineno, line));
    }
    if !current.is_empty() {
        chunks.append(&mut split_lines_into_chunks(&current, &path));
    }
    chunks
}

/// 解析 ATX 标题：返回 (级别, 标题文本)。`#######`（7 个）或 `#标签` 不算标题。
fn heading(line: &str) -> Option<(usize, String)> {
    let t = line.trim_start();
    let hashes = t.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &t[hashes..];
    if !(rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t')) {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim().to_string();
    Some((hashes, text))
}

fn fence_marker(trimmed: &str) -> Option<&'static str> {
    if trimmed.starts_with("```") {
        Some("```")
    } else if trimmed.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

/// 把一节的行按 600 字符贪心切块；行区间保持连续，并去掉块首尾的空行。
fn split_lines_into_chunks(lines: &[(usize, &str)], path: &str) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    let mut buf: Vec<(usize, &str)> = Vec::new();
    let mut chars = 0usize;

    for &(lineno, text) in lines {
        let n = text.chars().count();
        if !buf.is_empty() && chars + n + 1 > MAX_CHARS {
            push_chunk(&mut out, path, &buf);
            buf.clear();
            chars = 0;
        }
        if n > MAX_CHARS {
            // 单行超长：按字符硬切，每片都归属同一行号
            let mut piece = String::new();
            let mut count = 0usize;
            for ch in text.chars() {
                if count >= MAX_CHARS {
                    if !piece.trim().is_empty() {
                        out.push(Chunk {
                            idx: 0,
                            heading_path: path.to_string(),
                            line_start: lineno,
                            line_end: lineno,
                            text: std::mem::take(&mut piece),
                        });
                    } else {
                        piece.clear();
                    }
                    count = 0;
                }
                piece.push(ch);
                count += 1;
            }
            if !piece.trim().is_empty() {
                out.push(Chunk {
                    idx: 0,
                    heading_path: path.to_string(),
                    line_start: lineno,
                    line_end: lineno,
                    text: piece,
                });
            }
            continue;
        }
        buf.push((lineno, text));
        chars += n + 1;
    }
    push_chunk(&mut out, path, &buf);
    out
}

fn push_chunk(out: &mut Vec<Chunk>, path: &str, buf: &[(usize, &str)]) {
    let mut b = buf;
    while b.first().is_some_and(|(_, t)| t.trim().is_empty()) {
        b = &b[1..];
    }
    while b.last().is_some_and(|(_, t)| t.trim().is_empty()) {
        b = &b[..b.len() - 1];
    }
    if b.is_empty() {
        return;
    }
    let text = b
        .iter()
        .map(|(_, t)| *t)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_string();
    out.push(Chunk {
        idx: 0,
        heading_path: path.to_string(),
        line_start: b[0].0,
        line_end: b[b.len() - 1].0,
        text,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_path_tracks_hierarchy() {
        let md = "# 部署\n\n概览。\n\n## 回滚步骤\n\n第一步。\n\n### 验证\n\n检查健康。\n\n## 灰度\n\n10% 流量。\n";
        let chunks = split_markdown(md);
        let paths: Vec<&str> = chunks.iter().map(|c| c.heading_path.as_str()).collect();
        assert_eq!(paths, vec!["部署", "部署 > 回滚步骤", "部署 > 回滚步骤 > 验证", "部署 > 灰度"]);
    }

    #[test]
    fn line_ranges_are_one_based_and_inclusive() {
        // 1:# A  2:  3:正文一  4:  5:## B  6:  7:正文二
        let md = "# A\n\n正文一\n\n## B\n\n正文二\n";
        let chunks = split_markdown(md);
        assert_eq!(chunks.len(), 2);
        assert_eq!((chunks[0].line_start, chunks[0].line_end), (1, 3));
        assert_eq!((chunks[1].line_start, chunks[1].line_end), (5, 7));
        assert!(chunks[0].text.contains("正文一"));
        assert!(chunks[1].text.contains("正文二"));
    }

    #[test]
    fn headings_inside_code_fence_are_ignored() {
        let md = "# 真标题\n\n```sh\n# 这是注释\n## 也是注释\n```\n\n正文。\n";
        let chunks = split_markdown(md);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].heading_path, "真标题");
        assert!(chunks[0].text.contains("# 这是注释"));
    }

    #[test]
    fn preamble_before_first_heading_has_empty_path() {
        let md = "前言段落。\n\n# 标题\n\n正文。\n";
        let chunks = split_markdown(md);
        assert_eq!(chunks[0].heading_path, "");
        assert_eq!((chunks[0].line_start, chunks[0].line_end), (1, 1));
        assert_eq!(chunks[1].heading_path, "标题");
    }

    #[test]
    fn long_section_splits_under_char_limit_with_contiguous_lines() {
        let body: String = (1..=120).map(|i| format!("第{i}行：这是一段用于撑长度的中文内容。\n")).collect();
        let md = format!("# 长节\n\n{body}");
        let chunks = split_markdown(&md);
        assert!(chunks.len() > 1, "超长节应被切成多块");
        for c in &chunks {
            assert!(c.text.chars().count() <= MAX_CHARS, "块超长: {}", c.text.chars().count());
            assert_eq!(c.heading_path, "长节");
        }
        // 行区间首尾相接、覆盖整篇
        assert_eq!(chunks[0].line_start, 1);
        let last = chunks.last().unwrap();
        assert_eq!(last.line_end, md.lines().count());
        for pair in chunks.windows(2) {
            assert_eq!(pair[1].line_start, pair[0].line_end + 1);
        }
    }

    #[test]
    fn overlong_single_line_is_hard_split() {
        let line = "字".repeat(MAX_CHARS + 50);
        let md = format!("# T\n\n{line}\n");
        let chunks = split_markdown(&md);
        assert_eq!(chunks.len(), 3, "标题块 + 两片超长行");
        assert_eq!(chunks[1].line_start, 3);
        assert_eq!(chunks[2].line_start, 3);
        assert!(chunks[1].text.chars().count() <= MAX_CHARS);
        assert!(chunks[2].text.chars().count() <= MAX_CHARS);
    }

    #[test]
    fn split_dispatches_by_extension_and_scripts_have_flat_path() {
        let script = "#!/usr/bin/env bash\n# 注释\necho hi\n";
        let chunks = split("scripts/warmup.sh", script);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].heading_path, "");
        assert_eq!((chunks[0].line_start, chunks[0].line_end), (1, 3));

        let md = split("docs/a.md", "# 标题\n\n正文\n");
        assert_eq!(md[0].heading_path, "标题");
    }

    #[test]
    fn blank_document_yields_no_chunks() {
        assert!(split("docs/empty.md", "").is_empty());
        assert!(split("docs/ws.md", "   \n\n\t\n").is_empty());
    }
}
