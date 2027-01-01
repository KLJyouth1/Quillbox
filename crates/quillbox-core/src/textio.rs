//! 文本编码的识别与无损往返：UTF-8 / UTF-8 BOM / GB18030。
//!
//! 老项目里的 md 常见 GBK 编码或又带 BOM 又带 CRLF。打开再保存不该改变原编码，
//! 否则 git diff 会把整篇文档标成改写。思路借鉴 Flowmd 的 decode_text 策略：
//! UTF-8 优先，失败回退 GB18030，写回时恢复原编码与 BOM。

use std::fs;
use std::io::Write;
use std::path::Path;

use crate::error::{Error, Result};

const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Gb18030,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "utf-8",
            Encoding::Utf8Bom => "utf-8-bom",
            Encoding::Gb18030 => "gb18030",
        }
    }
}

/// 按 UTF-8（含 BOM）优先、GB18030 回退的顺序解码字节。
///
/// 对「整体是 UTF-8、仅夹杂极少量坏字节」（如截断日志、孤立代理编码残片）的文件，
/// 若直接丢给 GB18030 会把全部正常中文解码成乱码；因此仅当 U+FFFD 替换字符占比
/// 达到 0.5% 及以上时才回退 GB18030，否则返回清理后的 UTF-8 有损文本（`Encoding::Utf8`）。
pub fn decode(bytes: &[u8]) -> (String, Encoding) {
    let (body, had_bom) = match bytes.strip_prefix(&BOM) {
        Some(rest) => (rest, true),
        None => (bytes, false),
    };
    if let Ok(s) = std::str::from_utf8(body) {
        return (
            s.to_string(),
            if had_bom { Encoding::Utf8Bom } else { Encoding::Utf8 },
        );
    }
    let lossy = String::from_utf8_lossy(body);
    let total = lossy.chars().count();
    let bad = lossy.chars().filter(|c| *c == '\u{FFFD}').count();
    let ratio = if total == 0 {
        0.0
    } else {
        bad as f64 / total as f64
    };
    if ratio < 0.005 {
        return (lossy.into_owned(), Encoding::Utf8);
    }
    let (cow, _, _) = encoding_rs::GB18030.decode(body);
    (cow.into_owned(), Encoding::Gb18030)
}

fn hex_val(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some(u32::from(b - b'0')),
        b'a'..=b'f' => Some(u32::from(b - b'a' + 10)),
        b'A'..=b'F' => Some(u32::from(b - b'A' + 10)),
        _ => None,
    }
}

fn hex4(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != 4 {
        return None;
    }
    let mut v = 0u32;
    for &b in bytes {
        v = (v << 4) | hex_val(b)?;
    }
    Some(v)
}

/// 清理字面转义形式 `\uXXXX` 中的孤立代理（UTF-16 surrogate）字符：
/// - 合法高低代理对（`\ud83d\ude00`）合并还原为真实 Unicode 字符（`😀`）；
/// - 孤立高代理（`D800..=DBFF`）或孤立低代理（`DC00..=DFFF`）替换为 `U+FFFD`；
/// - 非代理的 `\uXXXX`（如代码示例里的 `\u0041`）原样保留，不误伤代码展示。
pub fn sanitize_surrogates(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 6 <= bytes.len() && bytes[i + 1] == b'u' {
            if let Some(code) = hex4(&bytes[i + 2..i + 6]) {
                if (0xD800..=0xDBFF).contains(&code) {
                    if i + 12 <= bytes.len()
                        && bytes[i + 6] == b'\\'
                        && bytes[i + 7] == b'u'
                    {
                        if let Some(lo) = hex4(&bytes[i + 8..i + 12]) {
                            if (0xDC00..=0xDFFF).contains(&lo) {
                                let cp = 0x10000 + ((code - 0xD800) << 10) + (lo - 0xDC00);
                                match char::from_u32(cp) {
                                    Some(ch) => out.push(ch),
                                    None => out.push('\u{FFFD}'),
                                }
                                i += 12;
                                continue;
                            }
                        }
                    }
                    out.push('\u{FFFD}');
                    i += 6;
                    continue;
                } else if (0xDC00..=0xDFFF).contains(&code) {
                    out.push('\u{FFFD}');
                    i += 6;
                    continue;
                }
            }
        }
        match text[i..].chars().next() {
            Some(ch) => {
                out.push(ch);
                i += ch.len_utf8();
            }
            None => break,
        }
    }
    out
}

/// 读文本文件。含 NUL 字节的按二进制处理并拒绝，避免把二进制内容写进索引。
pub fn read_text(path: &Path) -> Result<(String, Encoding)> {
    let bytes = fs::read(path)?;
    if bytes.contains(&0) {
        return Err(Error::Invalid(format!(
            "{} 是二进制文件，不按文本处理",
            path.display()
        )));
    }
    Ok(decode(&bytes))
}

/// 探测现有文件的编码，用于写回时保持原样；不存在的文件按 UTF-8。
pub fn encoding_of(path: &Path) -> Encoding {
    match fs::read(path) {
        Ok(bytes) => {
            if bytes.starts_with(&BOM) && std::str::from_utf8(&bytes[3..]).is_ok() {
                Encoding::Utf8Bom
            } else if std::str::from_utf8(&bytes).is_ok() {
                Encoding::Utf8
            } else {
                Encoding::Gb18030
            }
        }
        Err(_) => Encoding::Utf8,
    }
}

pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => {
            let mut out = Vec::with_capacity(text.len() + 3);
            out.extend_from_slice(&BOM);
            out.extend_from_slice(text.as_bytes());
            out
        }
        Encoding::Gb18030 => encoding_rs::GB18030.encode(text).0.into_owned(),
    }
}

/// 原子写入（同目录临时文件 + rename），按指定编码落盘。
pub fn write_text(path: &Path, text: &str, encoding: Encoding) -> Result<()> {
    let tmp = path.with_extension(format!(
        "{}.qbtmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("tmp")
    ));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&encode(text, encoding))?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf8_without_bom() {
        let (s, enc) = decode("你好，Quillbox\n".as_bytes());
        assert_eq!(s, "你好，Quillbox\n");
        assert_eq!(enc, Encoding::Utf8);
    }

    #[test]
    fn strips_and_restores_bom() {
        let mut bytes = BOM.to_vec();
        bytes.extend_from_slice("# 标题\n".as_bytes());
        let (s, enc) = decode(&bytes);
        assert_eq!(s, "# 标题\n");
        assert_eq!(enc, Encoding::Utf8Bom);
        let back = encode(&s, enc);
        assert!(back.starts_with(&BOM));
        assert_eq!(&back[3..], "# 标题\n".as_bytes());
    }

    #[test]
    fn falls_back_to_gb18030_and_roundtrips() {
        // GBK 编码的「中文」= D6 D0 CE C4
        let gbk = [0xD6u8, 0xD0, 0xCE, 0xC4];
        let (s, enc) = decode(&gbk);
        assert_eq!(s, "中文");
        assert_eq!(enc, Encoding::Gb18030);
        assert_eq!(encode(&s, enc), gbk);

        // 真实中文 GB18030 文档仍走 GB18030
        let long_cn = "这是一段使用国标编码保存的中文技术文档，用于验证编码识别不会被误判为损坏的 UTF-8。".repeat(5);
        let gb_bytes = encode(&long_cn, Encoding::Gb18030);
        let (decoded, dec_enc) = decode(&gb_bytes);
        assert_eq!(dec_enc, Encoding::Gb18030);
        assert_eq!(decoded, long_cn);
    }

    #[test]
    fn mostly_utf8_with_stray_bad_bytes_does_not_turn_into_gb18030_mojibake() {
        let cn = "数据库迁移回滚方案与缓存雪崩治理说明，必须保证写入一致性并核对日志。".repeat(30);
        let mut raw = cn.as_bytes().to_vec();
        raw.insert(raw.len() / 2, 0xFF);
        raw.insert(raw.len() / 3, 0x80);
        let (s, enc) = decode(&raw);
        assert_eq!(enc, Encoding::Utf8, "少量坏字节不应触发 GB18030 回退");
        assert!(s.contains("数据库迁移回滚方案"), "{s}");
        assert!(s.contains("缓存雪崩治理说明"), "{s}");
        assert!(s.contains('\u{FFFD}'), "坏字节应以替换符显式可见: {s}");
        assert!(!s.contains('锟') && !s.contains('涓'), "不得出现 GBK 乱码: {s}");
    }

    #[test]
    fn sanitize_surrogates_handles_pairs_lone_and_normal_escapes() {
        assert_eq!(sanitize_surrogates("\\ud800"), "\u{FFFD}");
        assert_eq!(sanitize_surrogates("\\uD800"), "\u{FFFD}");
        assert_eq!(sanitize_surrogates("\\udfff"), "\u{FFFD}");
        assert_eq!(sanitize_surrogates("\\uDFFF"), "\u{FFFD}");
        assert_eq!(sanitize_surrogates("\\ud83d\\ude00"), "😀");
        assert_eq!(sanitize_surrogates("\\uD83D\\uDE00"), "😀");
        assert_eq!(
            sanitize_surrogates("中文前缀\\ud83d\\ude00中段\\ud800尾巴\\udc00"),
            format!("中文前缀😀中段{}尾巴{}", '\u{FFFD}', '\u{FFFD}')
        );
        // 高代理后紧跟非低代理：高代理替换，后一个普通转义原样保留
        assert_eq!(
            sanitize_surrogates("\\ud800\\u0041"),
            format!("{}\\u0041", '\u{FFFD}')
        );
        // 非代理转义原样保留（代码示例不受影响）
        assert_eq!(sanitize_surrogates("let s = \"\\u0041\";"), "let s = \"\\u0041\";");
        assert_eq!(sanitize_surrogates("正常中文与 emoji 😀"), "正常中文与 emoji 😀");
    }

    #[test]
    fn rejects_binary() {
        let dir = std::env::temp_dir().join("qb-textio-test");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("bin.dat");
        fs::write(&p, [0x50, 0x4B, 0x00, 0x01]).unwrap();
        assert!(read_text(&p).is_err());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn write_text_preserves_encoding_on_disk() {
        let dir = std::env::temp_dir().join("qb-textio-write");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("gbk.md");
        write_text(&p, "标题\n", Encoding::Gb18030).unwrap();
        assert_eq!(encoding_of(&p), Encoding::Gb18030);
        let (s, enc) = read_text(&p).unwrap();
        assert_eq!(s, "标题\n");
        assert_eq!(enc, Encoding::Gb18030);
        let _ = fs::remove_file(&p);
    }
}
