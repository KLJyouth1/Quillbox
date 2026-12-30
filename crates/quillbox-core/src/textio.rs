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
pub fn decode(bytes: &[u8]) -> (String, Encoding) {
    if let Some(rest) = bytes.strip_prefix(&BOM) {
        if let Ok(s) = std::str::from_utf8(rest) {
            return (s.to_string(), Encoding::Utf8Bom);
        }
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), Encoding::Utf8);
    }
    let (cow, _, _) = encoding_rs::GB18030.decode(bytes);
    (cow.into_owned(), Encoding::Gb18030)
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
