//! 极简 YAML frontmatter 读写。
//!
//! 不引入 YAML 依赖：只做「保留原样、按键增改」的最小实现，
//! 未知键原封不动保留，值统一用 JSON 字符串转义（同时也是合法 YAML 双引号标量）。

#[derive(Debug, Clone, Default)]
pub struct Frontmatter {
    pub fields: Vec<(String, String)>,
    /// 原文是否使用 CRLF，写回时保持一致。
    pub crlf: bool,
}

impl Frontmatter {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// 取值并去掉外层引号。
    pub fn get_text(&self, key: &str) -> Option<String> {
        self.get(key).map(unquote)
    }

    pub fn set(&mut self, key: &str, value: &str) {
        let encoded = encode(value);
        if let Some(slot) = self.fields.iter_mut().find(|(k, _)| k == key) {
            slot.1 = encoded;
        } else {
            self.fields.push((key.to_string(), encoded));
        }
    }

    pub fn set_list(&mut self, key: &str, values: &[String]) {
        let encoded = if values.is_empty() {
            "[]".to_string()
        } else {
            let items: Vec<String> = values.iter().map(|v| encode(v)).collect();
            format!("[{}]", items.join(", "))
        };
        if let Some(slot) = self.fields.iter_mut().find(|(k, _)| k == key) {
            slot.1 = encoded;
        } else {
            self.fields.push((key.to_string(), encoded));
        }
    }

    pub fn set_int(&mut self, key: &str, value: i64) {
        self.set_raw(key, &value.to_string());
    }

    pub fn set_raw(&mut self, key: &str, raw: &str) {
        if let Some(slot) = self.fields.iter_mut().find(|(k, _)| k == key) {
            slot.1 = raw.to_string();
        } else {
            self.fields.push((key.to_string(), raw.to_string()));
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.fields.retain(|(k, _)| k != key);
    }

    pub fn get_list(&self, key: &str) -> Vec<String> {
        let Some(raw) = self.get(key) else {
            return Vec::new();
        };
        let trimmed = raw.trim();
        let inner = trimmed
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(trimmed);
        inner
            .split(',')
            .map(|s| unquote(s.trim()))
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// 解析文本，返回 (frontmatter, 正文)。没有 frontmatter 时 fields 为空、正文为全文。
    ///
    /// 正文按字节偏移切片，保证首尾换行原样保留——否则正文哈希会在首次写盘后变化，
    /// 让下一次 sync 误判为“被外部修改”并刷新更新时间。
    pub fn parse(text: &str) -> (Frontmatter, String) {
        let crlf = text.contains("\r\n");
        let body_owned;
        let text = if let Some(stripped) = text.strip_prefix('\u{feff}') {
            body_owned = stripped.to_string();
            body_owned.as_str()
        } else {
            text
        };
        let empty = |text: &str| {
            (
                Frontmatter {
                    fields: Vec::new(),
                    crlf,
                },
                text.to_string(),
            )
        };

        let mut lines = text.split_inclusive('\n');
        let first = lines.next().unwrap_or_default();
        if first.trim_end() != "---" {
            return empty(text);
        }

        let mut fields = Vec::new();
        let mut closed = false;
        let mut offset = first.len();
        let mut body_start = text.len();
        for line in lines {
            offset += line.len();
            let trimmed = line.trim_end();
            if trimmed == "---" || trimmed == "..." {
                closed = true;
                body_start = offset;
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim();
                if !key.is_empty() && !key.starts_with('#') {
                    fields.push((key.to_string(), v.trim().to_string()));
                }
            }
        }

        if !closed {
            // 没有闭合标记：整篇都是正文，避免误吞用户内容。
            return empty(text);
        }

        (
            Frontmatter { fields, crlf },
            text[body_start..].to_string(),
        )
    }

    pub fn render(&self, body: &str) -> String {
        let nl = if self.crlf { "\r\n" } else { "\n" };
        let mut out = String::from("---");
        out.push_str(nl);
        for (k, v) in &self.fields {
            out.push_str(k);
            out.push_str(": ");
            out.push_str(v);
            out.push_str(nl);
        }
        out.push_str("---");
        out.push_str(nl);
        out.push_str(body);
        out
    }
}

fn encode(value: &str) -> String {
    let needs_quote = value.is_empty()
        || value.starts_with(' ')
        || value.ends_with(' ')
        || value.contains([':', '#', '[', ']', '{', '}', ',', '"', '\'', '\n', '\r', '&', '*']);
    if needs_quote {
        serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
    } else {
        value.to_string()
    }
}

fn unquote(value: &str) -> String {
    let v = value.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        serde_json::from_str::<String>(v).unwrap_or_else(|_| v[1..v.len() - 1].to_string())
    } else if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_preserves_unknown_keys() {
        let src = "---\ntitle: 我的文档\nqb_id: abc\n---\n# 标题\n正文";
        let (mut fm, body) = Frontmatter::parse(src);
        assert_eq!(fm.get_text("title").as_deref(), Some("我的文档"));
        assert_eq!(body, "# 标题\n正文");

        fm.set("qb_status", "active");
        fm.set_list("qb_tags", &["a".into(), "b".into()]);
        let out = fm.render(&body);
        assert!(out.contains("title: 我的文档"));
        assert!(out.contains("qb_status: active"));
        assert!(out.contains("qb_tags: [a, b]"));
        assert!(out.ends_with("# 标题\n正文"));
    }

    #[test]
    fn treats_unclosed_block_as_body() {
        let src = "---\ntitle: x\n没有闭合";
        let (fm, body) = Frontmatter::parse(src);
        assert!(fm.fields.is_empty());
        assert_eq!(body, src);
    }

    #[test]
    fn quotes_values_with_special_chars() {
        let mut fm = Frontmatter::default();
        fm.set("qb_task", "修复: 登录 #123");
        let rendered = fm.render("");
        let (parsed, _) = Frontmatter::parse(&rendered);
        assert_eq!(parsed.get_text("qb_task").as_deref(), Some("修复: 登录 #123"));
    }

    #[test]
    fn keeps_crlf() {
        let src = "---\r\nqb_id: x\r\n---\r\nbody";
        let (fm, body) = Frontmatter::parse(src);
        assert!(fm.crlf);
        assert_eq!(body, "body");
        assert!(fm.render(&body).contains("\r\n"));
    }

    #[test]
    fn property_roundtrips_arbitrary_scalar_values() {
        // 确定性伪随机（LCG），不引第三方依赖：含中文、引号、冒号、括号、制表符等
        let alphabet: Vec<char> = "abZ09 _-:.#[](){},'\"\\/中文测试\t".chars().collect();
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        let mut checked = 0;
        for _ in 0..300 {
            let len = 1 + next() % 24;
            let mut value = String::new();
            for _ in 0..len {
                value.push(alphabet[next() % alphabet.len()]);
            }
            let value = value.trim().to_string();
            if value.is_empty() {
                continue;
            }
            let mut fm = Frontmatter::default();
            fm.set("qb_task", &value);
            fm.set("qb_kind", "doc");
            let rendered = fm.render("# 正文\n");
            let (parsed, body) = Frontmatter::parse(&rendered);
            assert_eq!(
                parsed.get_text("qb_task").as_deref(),
                Some(value.as_str()),
                "渲染后应原样还原：{rendered}"
            );
            assert_eq!(parsed.get_text("qb_kind").as_deref(), Some("doc"));
            assert_eq!(body, "# 正文\n");
            checked += 1;
        }
        assert!(checked > 150, "有效样例过少: {checked}");
    }

    #[test]
    fn parse_preserves_body_newlines_exactly() {
        let text = "---\nqb_id: abc\n---\n# 标题\n\n正文。\n";
        let (fm, body) = Frontmatter::parse(text);
        assert_eq!(body, "# 标题\n\n正文。\n");
        assert_eq!(fm.render(&body), text);

        let crlf = "---\r\nqb_id: abc\r\n---\r\n第一行\r\n第二行\r\n";
        let (fm, body) = Frontmatter::parse(crlf);
        assert_eq!(body, "第一行\r\n第二行\r\n");
        assert_eq!(fm.render(&body), crlf);
    }
}
