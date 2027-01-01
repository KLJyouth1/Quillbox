//! 密钥 / 凭据扫描（轻量、确定性、无正则依赖）。
//!
//! 借鉴 Marguerite `kb/privacy.rs` 与 agentmemory `stripPrivateData` 的探测面：
//! PEM 私钥、常见 token 前缀、Bearer、凭据赋值、URL 内凭据。
//! Quillbox 这里只做**检测告警**（供 lint 使用），不改写正文。

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretHit {
    /// 1-based 行号（正文相对）
    pub line: usize,
    pub kind: String,
}

/// `(前缀, 类型, 前缀后至少多少个 token 字符)`
const TOKEN_PREFIXES: &[(&str, &str, usize)] = &[
    ("sk-ant-", "anthropic-key", 12),
    ("sk-", "openai-style-key", 12),
    ("github_pat_", "github-token", 12),
    ("ghp_", "github-token", 12),
    ("gho_", "github-token", 12),
    ("ghu_", "github-token", 12),
    ("ghs_", "github-token", 12),
    ("xoxb-", "slack-token", 12),
    ("xoxp-", "slack-token", 12),
    ("glpat-", "gitlab-token", 12),
    ("npm_", "npm-token", 12),
    ("dop_v1_", "digitalocean-token", 12),
    ("AIza", "google-api-key", 16),
    ("AKIA", "aws-access-key", 16),
];

const CRED_KEYS: &[&str] = &[
    "api_key",
    "apikey",
    "api-key",
    "secret",
    "password",
    "passwd",
    "token",
    "access_token",
    "client_secret",
    "private_key",
    "authorization",
];

/// 扫描正文，返回命中的行与类型（同一行最多报一条）。
pub fn scan_secrets(text: &str) -> Vec<SecretHit> {
    let mut hits = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let kind = if line.contains("-----BEGIN") && line.contains("PRIVATE KEY-----") {
            Some("pem-private-key")
        } else if let Some(k) = find_prefixed_token(line) {
            Some(k)
        } else if has_bearer_token(line) {
            Some("bearer-token")
        } else if find_credential_assignment(line) {
            Some("credential-assignment")
        } else if has_url_credentials(line) {
            Some("url-credentials")
        } else {
            None
        };
        if let Some(k) = kind {
            hits.push(SecretHit {
                line: i + 1,
                kind: k.to_string(),
            });
        }
    }
    hits
}

fn is_tok_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn find_prefixed_token(line: &str) -> Option<&'static str> {
    for (pfx, kind, min_rest) in TOKEN_PREFIXES {
        let mut from = 0usize;
        while let Some(pos) = line[from..].find(pfx) {
            let at = from + pos;
            let boundary_ok = at == 0
                || !line[..at]
                    .chars()
                    .last()
                    .map(|c| c.is_ascii_alphanumeric() || c == '_')
                    .unwrap_or(false);
            if boundary_ok {
                let rest = &line[at + pfx.len()..];
                let n = rest.chars().take_while(|c| is_tok_char(*c)).count();
                if n >= *min_rest {
                    return Some(kind);
                }
            }
            from = at + pfx.len();
        }
    }
    None
}

fn has_bearer_token(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(p) = lower[from..].find("bearer ") {
        let at = from + p + 7;
        let n = line[at..]
            .chars()
            .take_while(|c| is_tok_char(*c) || *c == '.' || *c == '~' || *c == '+' || *c == '/')
            .count();
        if n >= 20 {
            return true;
        }
        from = at;
    }
    false
}

fn is_placeholder(v: &str) -> bool {
    let low = v.to_ascii_lowercase();
    low.starts_with('<')
        || low.starts_with("${")
        || low.starts_with("{{")
        || low.contains("example")
        || low.contains("placeholder")
        || low.contains("your_")
        || low.contains("your-")
        || low == "redacted"
        || low == "[redacted]"
        || low.chars().all(|c| c == '*' || c == 'x' || c == 'X' || c == '.')
}

fn is_cjk_or_cjk_punct(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xFF00..=0xFFEF
    )
}

/// 赋值右侧是否像真实凭据值，而不是中文治理散文（如 `token: 预算上限配置说明`）。
fn looks_like_secret_value(val: &str) -> bool {
    if val.chars().count() < 8 || is_placeholder(val) {
        return false;
    }
    // 纯中文短语（不含任何 ASCII 字母数字）是说明文字的概率远高于口令；
    // 真实口令若含汉字，通常也会混有数字或字母。
    let has_cjk = val.chars().any(is_cjk_or_cjk_punct);
    let has_ascii_alnum = val.chars().any(|c| c.is_ascii_alphanumeric());
    if has_cjk && !has_ascii_alnum {
        return false;
    }
    true
}

fn find_credential_assignment(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    for key in CRED_KEYS {
        let mut from = 0usize;
        while let Some(p) = lower[from..].find(key) {
            let at = from + p;
            let rest = lower[at + key.len()..].trim_start();
            if rest.starts_with('=') || rest.starts_with(':') {
                let after = rest[1..]
                    .trim_start()
                    .trim_start_matches(['"', '\'']);
                let val: String = after
                    .chars()
                    .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'' && *c != ',' && *c != ')')
                    .collect();
                if looks_like_secret_value(&val) {
                    return true;
                }
            }
            from = at + key.len();
        }
    }
    false
}

/// 入库前凭据门禁结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SecretGate {
    /// 是否允许写入（只有 `allowed == true` 时 `body_to_write` 才可落盘）。
    pub allowed: bool,
    /// `allow` | `block` | `redacted`
    pub action: String,
    /// 原始正文命中的凭据摘要（行号 + 类型，不含凭据原文）。
    pub hits: Vec<SecretHit>,
    /// 面向人的中文结论与处置建议。
    pub message: String,
}

/// 入库前密钥硬门禁。返回 `(门禁结果, 允许写入的正文)`。
///
/// 安全不变量：
/// - 拦截时 `body_to_write` 恒为空串，绝不把未脱敏原文交给调用方写入；
/// - `redact=true` 但无凭据命中时原样返回 `body`（不连带改写正文里的 PII）；
/// - `allow_human_confirmed` 只能由人类 CLI/GUI 显式确认后置 true，MCP 默认必须传 false。
pub fn gate_secrets(
    body: &str,
    redact: bool,
    allow_human_confirmed: bool,
) -> Result<(SecretGate, String)> {
    let hits = scan_secrets(body);
    if hits.is_empty() {
        return Ok((
            SecretGate {
                allowed: true,
                action: "allow".to_string(),
                hits,
                message: "未发现疑似凭据".to_string(),
            },
            body.to_string(),
        ));
    }

    if redact {
        // `redact` 内部已迭代到不动点（含 PII），外层再复核 scan_secrets 最多 4 趟，fail-closed。
        let mut cur = body.to_string();
        let mut clean = false;
        for _ in 0..4 {
            cur = crate::privacy::redact(&cur).map_err(Error::Invalid)?;
            if scan_secrets(&cur).is_empty() {
                clean = true;
                break;
            }
        }
        if !clean {
            return Ok((
                SecretGate {
                    allowed: false,
                    action: "block".to_string(),
                    hits,
                    message: "入库前密钥拦截：多次脱敏后仍残留疑似凭据（fail-closed）。文件未写入，请手动删除或替换为占位符后重试。".to_string(),
                },
                String::new(),
            ));
        }
        let n = hits.len();
        return Ok((
            SecretGate {
                allowed: true,
                action: "redacted".to_string(),
                hits,
                message: format!("已脱敏 {n} 处疑似凭据后入库"),
            },
            cur,
        ));
    }

    if allow_human_confirmed {
        return Ok((
            SecretGate {
                allowed: true,
                action: "allow".to_string(),
                hits,
                message: "人类显式确认保留凭据原文，请确认未同步到公共仓库".to_string(),
            },
            body.to_string(),
        ));
    }

    let detail = hits
        .iter()
        .map(|h| format!("第 {} 行命中 {}", h.line, h.kind))
        .collect::<Vec<_>>()
        .join("、");
    Ok((
        SecretGate {
            allowed: false,
            action: "block".to_string(),
            hits,
            message: format!(
                "入库前密钥拦截：{detail}。文件未写入。请删除/替换为占位符（如 <API_KEY>）或设 redact=true 脱敏后重试；本地存储不等于推理隐私。"
            ),
        },
        String::new(),
    ))
}

fn has_url_credentials(line: &str) -> bool {
    let mut from = 0usize;
    while let Some(p) = line[from..].find("://") {
        let start = from + p + 3;
        let after = &line[start..];
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | '>' | '`'))
            .unwrap_or(after.len());
        let authority = &after[..end];
        if let Some(at) = authority.rfind('@') {
            let userinfo = &authority[..at];
            if let Some(colon) = userinfo.find(':') {
                let pass = &userinfo[colon + 1..];
                if pass.len() >= 4 && !pass.starts_with('<') && !pass.starts_with("${") {
                    return true;
                }
            }
        }
        from = start;
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PiiHit {
    /// 1-based 行号（正文相对）
    pub line: usize,
    /// email | ip | phone
    pub kind: String,
}

/// 脱敏最多迭代趟数（多趟到不动点；超过即 fail-closed 返回错误）
pub const PRIVACY_PASS_LIMIT: usize = 8;

/// 扫描个人信息：邮箱、IPv4、中国大陆手机号（一行可多条，按 email→ip→phone 顺序）。
/// 回环/未指定/文档示例地址段不算 PII（127.0.0.0/8、0.0.0.0、192.0.2.0/24、198.51.100.0/24、203.0.113.0/24）。
fn is_benign_ip(ip: &str) -> bool {
    let parts: Vec<&str> = ip.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    let (a, b, c) = (parts[0], parts[1], parts[2]);
    a == "0" || a == "127" || (a == "192" && b == "0" && c == "2") || (a == "198" && b == "51" && c == "100") || (a == "203" && b == "0" && c == "113")
}

pub fn scan_pii(text: &str) -> Vec<PiiHit> {
    let mut hits = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let ip_spans: Vec<(usize, usize)> = find_ipv4_spans(line)
            .into_iter()
            .filter(|(s, e)| !is_benign_ip(&line[*s..*e]))
            .collect();
        for (kind, spans) in [
            ("email", find_email_spans(line)),
            ("ip", ip_spans),
            ("phone", find_cn_mobile_spans(line)),
        ] {
            if !spans.is_empty() {
                hits.push(PiiHit {
                    line: i + 1,
                    kind: kind.to_string(),
                });
            }
        }
    }
    hits
}

fn is_email_local(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_domain_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'.' || b == b'-'
}

/// 邮箱 span（字节区间），只认 ASCII、域名含 '.' 且 TLD ≥ 2 个字母。
pub(crate) fn find_email_spans(line: &str) -> Vec<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let mut start = i;
            while start > 0 && is_email_local(bytes[start - 1]) {
                start -= 1;
            }
            let mut end = i + 1;
            while end < bytes.len() && is_domain_char(bytes[end]) {
                end += 1;
            }
            // 去掉尾部标点/连字符
            while end > i + 1 && matches!(bytes[end - 1], b'.' | b'-') {
                end -= 1;
            }
            if start < i && end > i + 1 {
                let domain = &line[i + 1..end];
                if let Some((_, tld)) = domain.rsplit_once('.') {
                    if tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()) {
                        // 向前扩展到合法的 local 边界；不能让 local 为空
                        let local = &line[start..i];
                        if !local.trim_matches('.').is_empty() {
                            out.push((start, end));
                            i = end;
                            continue;
                        }
                    }
                }
            }
        }
        i += 1;
    }
    out
}

/// IPv4 span：由数字和 '.' 组成的连续段，恰好 4 段且每段可解析为 u8；前后不能紧邻数字或 '.'。
pub(crate) fn find_ipv4_spans(line: &str) -> Vec<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let mut end = i;
            let mut dots = 0usize;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                if bytes[end] == b'.' {
                    dots += 1;
                }
                end += 1;
            }
            let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_digit() && bytes[i - 1] != b'.');
            let next_ok =
                end == bytes.len() || (!bytes[end].is_ascii_digit() && bytes[end] != b'.');
            if prev_ok && next_ok && dots == 3 && end - i >= 7 {
                let s = &line[i..end];
                if s.split('.').count() == 4 && s.split('.').all(|p| !p.is_empty() && p.parse::<u8>().is_ok()) {
                    out.push((i, end));
                }
            }
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

/// 中国大陆手机号：1[3-9] + 9 位数字，共 11 位，前后不能紧邻数字。
pub(crate) fn find_cn_mobile_spans(line: &str) -> Vec<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let mut end = i;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let len = end - i;
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_digit();
            let next_ok = end == bytes.len() || !bytes[end].is_ascii_digit();
            if len == 11 && prev_ok && next_ok && bytes[i] == b'1' && (b'3'..=b'9').contains(&bytes[i + 1]) {
                out.push((i, end));
            }
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

fn replace_spans(s: &str, spans: &[(usize, usize)], with: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last = 0usize;
    for &(a, b) in spans {
        if a < last || b > s.len() || a > b {
            continue;
        }
        out.push_str(&s[last..a]);
        out.push_str(with);
        last = b;
    }
    out.push_str(&s[last..]);
    out
}

/// prefixed token 的 span（含前缀本身）。
fn find_prefixed_token_spans(line: &str) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (pfx, _, min_rest) in TOKEN_PREFIXES {
        let mut from = 0usize;
        while let Some(pos) = line[from..].find(pfx) {
            let at = from + pos;
            if out.iter().any(|(a, b)| at >= *a && at < *b) {
                from = at + pfx.len();
                continue;
            }
            let boundary_ok = at == 0
                || !line[..at]
                    .chars()
                    .last()
                    .map(|c| c.is_ascii_alphanumeric() || c == '_')
                    .unwrap_or(false);
            if boundary_ok {
                let rest = &line[at + pfx.len()..];
                let n = rest.chars().take_while(|c| is_tok_char(*c)).count();
                if n >= *min_rest {
                    out.push((at, at + pfx.len() + n));
                }
            }
            from = at + pfx.len();
        }
    }
    out.sort();
    out
}

fn redact_bearer(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(p) = lower[from..].find("bearer ") {
        let at = from + p + 7;
        let n = line[at..]
            .chars()
            .take_while(|c| is_tok_char(*c) || *c == '.' || *c == '~' || *c == '+' || *c == '/')
            .count();
        if n >= 20 {
            return Some(replace_spans(line, &[(at, at + n)], "[REDACTED]"));
        }
        from = at;
    }
    None
}

fn redact_assignment(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    for key in CRED_KEYS {
        let mut from = 0usize;
        while let Some(p) = lower[from..].find(key) {
            let at = from + p;
            let after_key = at + key.len();
            let rest_raw = &line[after_key..];
            let ws = rest_raw.len() - rest_raw.trim_start().len();
            let rest = &rest_raw[ws..];
            if rest.starts_with('=') || rest.starts_with(':') {
                let mut val_start = after_key + ws + 1;
                let tail = &line[val_start..];
                let ws2 = tail.len() - tail.trim_start().len();
                val_start += ws2;
                let tail = &line[val_start..];
                let quote = tail.chars().next().filter(|c| *c == '"' || *c == '\'');
                let quote_len = quote.map(|c| c.len_utf8()).unwrap_or(0);
                let inner_start = val_start + quote_len;
                let inner = &line[inner_start..];
                let n = inner
                    .chars()
                    .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'' && *c != ',' && *c != ')')
                    .map(|c| c.len_utf8())
                    .sum::<usize>();
                let val = &line[inner_start..inner_start + n];
                if looks_like_secret_value(val) {
                    return Some(replace_spans(
                        line,
                        &[(inner_start, inner_start + n)],
                        "[REDACTED]",
                    ));
                }
            }
            from = after_key;
        }
    }
    None
}

fn redact_url_credentials(line: &str) -> Option<String> {
    let mut from = 0usize;
    while let Some(p) = line[from..].find("://") {
        let start = from + p + 3;
        let after = &line[start..];
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | '>' | '`'))
            .unwrap_or(after.len());
        let authority = &after[..end];
        if let Some(at_rel) = authority.rfind('@') {
            let userinfo = &authority[..at_rel];
            if let Some(colon) = userinfo.find(':') {
                let pass = &userinfo[colon + 1..];
                if pass.len() >= 4 && !pass.starts_with('<') && !pass.starts_with("${") {
                    return Some(replace_spans(line, &[(start, start + at_rel)], "[REDACTED]"));
                }
            }
        }
        from = start;
    }
    None
}

fn redact_once(text: &str) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut l = line.to_string();
        if l.contains("-----BEGIN") && l.contains("PRIVATE KEY-----") {
            out_lines.push("[REDACTED:PRIVATE_KEY]".to_string());
            continue;
        }
        let spans = find_prefixed_token_spans(&l);
        if !spans.is_empty() {
            l = replace_spans(&l, &spans, "[REDACTED]");
        }
        if let Some(s) = redact_bearer(&l) {
            l = s;
        }
        if let Some(s) = redact_assignment(&l) {
            l = s;
        }
        if let Some(s) = redact_url_credentials(&l) {
            l = s;
        }
        let spans = find_email_spans(&l);
        if !spans.is_empty() {
            l = replace_spans(&l, &spans, "<EMAIL_ADDRESS>");
        }
        let spans = find_ipv4_spans(&l);
        if !spans.is_empty() {
            l = replace_spans(&l, &spans, "<IP_ADDRESS>");
        }
        let spans = find_cn_mobile_spans(&l);
        if !spans.is_empty() {
            l = replace_spans(&l, &spans, "<PHONE_NUMBER>");
        }
        out_lines.push(l);
    }
    let mut joined = out_lines.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// 脱敏：凭据 → `[REDACTED]`，邮箱/IP/手机 → `<EMAIL_ADDRESS>`/`<IP_ADDRESS>`/`<PHONE_NUMBER>`。
/// 多趟迭代到不动点；超过 `PRIVACY_PASS_LIMIT` 仍未收敛则返回错误（fail-closed，不写半脱敏内容）。
pub fn redact(text: &str) -> std::result::Result<String, String> {
    let mut cur = text.to_string();
    for _ in 0..PRIVACY_PASS_LIMIT {
        let next = redact_once(&cur);
        if next == cur {
            return Ok(cur);
        }
        cur = next;
    }
    Err("脱敏未收敛（超过最大趟数）".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_credential_shapes() {
        let text = "\
普通说明第一行
-----BEGIN RSA PRIVATE KEY-----
Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123456789
OPENAI_API_KEY=sk-proj-abcdefghijklmnop1234
aws: AKIAZ7Q2LMN3OPQRSTUV
db: postgres://admin:s3cr3tpass@db.internal:5432/app
";
        let hits = scan_secrets(text);
        let kinds: Vec<(usize, &str)> = hits.iter().map(|h| (h.line, h.kind.as_str())).collect();
        assert_eq!(
            kinds,
            vec![
                (2, "pem-private-key"),
                (3, "bearer-token"),
                (4, "openai-style-key"),
                (5, "aws-access-key"),
                (6, "url-credentials"),
            ]
        );
    }

    #[test]
    fn ignores_placeholders_and_normal_prose() {
        let text = "\
api_key = <YOUR_API_KEY>
password: xxxxxxxx
token=${TOKEN}
secret = example-value
这是说明：token 预算为 1200 tokens，token 估算规则见文档。
见 https://example.com/docs/api 的链接。
MASKED_KEY=****************
";
        let hits = scan_secrets(text);
        assert!(hits.is_empty(), "不应误报: {hits:?}");
    }

    #[test]
    fn flags_credential_assignment_and_github_token() {
        let text = "配置：password=hunter2pass 与 ghp_abcdefghijklmnopqrstuvwxyz0123";
        let hits = scan_secrets(text);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].kind, "github-token");
        let hits2 = scan_secrets("DB_PASSWORD=hunter2pass");
        assert_eq!(hits2.len(), 1);
        assert_eq!(hits2[0].kind, "credential-assignment");
    }

    #[test]
    fn detects_pii_and_redacts_to_fixed_point() {
        let text = "联系 alice@example.com 或 13812345678，服务器 10.0.0.12:8080。\n令牌 sk-proj-abcdefghijklmnop1234 不要外泄。\n";
        let hits = scan_pii(text);
        let kinds: Vec<(usize, &str)> = hits.iter().map(|h| (h.line, h.kind.as_str())).collect();
        assert_eq!(kinds, vec![(1, "email"), (1, "ip"), (1, "phone")]);

        let red = redact(text).unwrap();
        assert!(red.contains("<EMAIL_ADDRESS>"));
        assert!(red.contains("<IP_ADDRESS>"));
        assert!(red.contains("<PHONE_NUMBER>"));
        assert!(red.contains("[REDACTED]"));
        for forbidden in ["alice@", "13812345678", "10.0.0.12", "sk-proj-"] {
            assert!(!red.contains(forbidden), "残留 {forbidden}: {red}");
        }
        assert!(red.ends_with('\n'), "尾部换行应保留");
        // 脱敏后不再命中；再脱敏是不动点
        assert!(scan_pii(&red).is_empty());
        assert!(scan_secrets(&red).is_empty());
        assert_eq!(redact(&red).unwrap(), red);
    }

    #[test]
    fn pii_and_redaction_ignore_placeholders_and_urls() {
        let text = "占位符 <EMAIL_ADDRESS> 与版本号 1.2 不算；地址见 https://example.com/a。\n";
        assert!(scan_pii(text).is_empty());
        assert_eq!(redact(text).unwrap(), text);
        // 1.2.3.4.5 不是 IPv4
        assert!(scan_pii("版本 1.2.3.4.5 与日期 2026-12-29").is_empty());
    }

    #[test]
    fn gate_blocks_real_secrets_and_never_returns_them() {
        let text = "# 配置记录\n\n第一行干净\napi = sk-abcdefghijklmnop1234567890\nDB_PASSWORD=realpass123\ngh = ghp_abcdefghijklmnopqrstuvwxyz0123456789\n";
        let (gate, out) = gate_secrets(text, false, false).unwrap();
        assert!(!gate.allowed);
        assert_eq!(gate.action, "block");
        assert!(out.is_empty(), "拦截时绝不返回可写入的原文");
        assert_eq!(gate.hits.len(), 3, "{:?}", gate.hits);
        assert!(gate.message.contains("第 4 行命中 openai-style-key"), "{}", gate.message);
        assert!(gate.message.contains("credential-assignment"), "{}", gate.message);
        assert!(gate.message.contains("redact=true"), "{}", gate.message);

        // 人类显式确认才可保留原文
        let (ok_gate, ok_body) = gate_secrets(text, false, true).unwrap();
        assert!(ok_gate.allowed);
        assert_eq!(ok_gate.action, "allow");
        assert_eq!(ok_body, text);
        assert!(ok_gate.message.contains("人类显式确认"));
    }

    #[test]
    fn gate_redacts_to_clean_text_and_skips_pii_when_no_secret() {
        let text = "# 部署手册\n\n- 步骤一：配置密钥\n- 步骤二：重启服务\n\nOPENAI_API_KEY=sk-proj-abcdefghijklmnopqrstuvwx1234\n";
        let (gate, out) = gate_secrets(text, true, false).unwrap();
        assert!(gate.allowed);
        assert_eq!(gate.action, "redacted");
        assert_eq!(gate.hits.len(), 1);
        assert_eq!(gate.message, "已脱敏 1 处疑似凭据后入库");
        assert!(scan_secrets(&out).is_empty(), "脱敏后必须零命中: {out}");
        assert!(out.contains("# 部署手册") && out.contains("- 步骤二：重启服务"), "Markdown 结构须保留: {out}");
        assert!(out.contains("[REDACTED]"));
        assert!(!out.contains("sk-proj-"));

        // 无凭据命中时不连带脱敏 PII，保持原文逐字不变
        let pii_only = "联系人邮箱 alice@example.com，电话 13812345678。";
        let (g2, b2) = gate_secrets(pii_only, true, false).unwrap();
        assert!(g2.allowed && g2.action == "allow" && g2.hits.is_empty());
        assert_eq!(b2, pii_only);
        assert_eq!(g2.message, "未发现疑似凭据");
    }

    #[test]
    fn governance_chinese_prose_does_not_false_positive() {
        let text = "\
token 预算：单条记忆不超过 1200 tokens
规则中写明 token: 预算上限
规则中写明 token: 预算上限配置说明与审批流程
access_token 过期策略说明：令牌到期后由刷新流程处理
password: 密码长度要求与复杂度规则说明
token: 1200
";
        assert!(scan_secrets(text).is_empty(), "中文治理说明不应误报: {:?}", scan_secrets(text));
        assert_eq!(scan_secrets("token = abcdef123456").len(), 1);
        assert_eq!(scan_secrets("DB_PASSWORD=hunter2pass").len(), 1);
        // 脱敏与扫描对同一规则一致
        let red = redact("规则中写明 token: 预算上限配置说明与审批流程\n").unwrap();
        assert!(red.contains("预算上限配置说明与审批流程"));
    }
}
