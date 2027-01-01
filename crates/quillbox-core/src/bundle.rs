//! 知识包导出：把一组受管文件打成一个单文件归档（`.qbpkg`）。
//!
//! 容器是标准 ZIP（store 方式，不压缩），零外部依赖、无加密，任何解压工具都能打开：
//! - `README.md`              人读索引（来源、清单、引用边）
//! - `quillbox-bundle.json`   机器清单（schema version、文件表、引用边、校验）
//! - `files/<rel_path>`       文件原件（字节级原样，保留身份块与编码）
//!
//! 借鉴 Flowmd 的 `.mdz`：一个文件带走整包文档，不会丢图、断链。

use std::fs;
use std::path::Path;

use serde::Serialize;
use serde_json::json;

use crate::error::{Error, Result};
use crate::index::{now, Index};
use crate::model::{Kind, Status};
use crate::project::Project;

pub const FORMAT: &str = "quillbox-bundle";
pub const VERSION: u32 = 1;

#[derive(Debug, Clone, Default)]
pub struct ExportOptions {
    /// 只导出某一类文件
    pub kind: Option<Kind>,
    /// 只导出带某个标签的文件（忽略大小写）
    pub tag: Option<String>,
    /// 连 archived / superseded / stale 也一起导出
    pub all: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BundleReport {
    pub out: String,
    pub files: usize,
    pub cards: usize,
    pub links: usize,
    /// 归档体积（字节）
    pub bytes: usize,
}

/// 导出知识包，返回统计。
pub fn export(p: &Project, idx: &Index, opts: &ExportOptions, out: &Path) -> Result<BundleReport> {
    let all = idx.all()?;
    let selected: Vec<&crate::Entry> = all
        .iter()
        .filter(|e| {
            if let Some(k) = opts.kind {
                if e.meta.kind != k {
                    return false;
                }
            }
            if let Some(t) = &opts.tag {
                if !e.meta.tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                    return false;
                }
            }
            if !opts.all
                && matches!(
                    e.meta.status,
                    Status::Archived | Status::Superseded | Status::Stale | Status::Trashed
                )
            {
                return false;
            }
            true
        })
        .collect();

    let mut id_set = std::collections::HashSet::new();
    for e in &selected {
        id_set.insert(e.meta.id.as_str());
    }
    let links: Vec<(String, String)> = idx
        .link_edges()?
        .into_iter()
        .filter(|l| id_set.contains(l.src.as_str()) && id_set.contains(l.dst.as_str()))
        .map(|l| (l.src, l.dst))
        .collect();

    let mut zip = Zip::new();
    let mut files_json: Vec<serde_json::Value> = Vec::new();
    let mut readme_rows: Vec<String> = Vec::new();
    let mut cards = 0usize;

    for e in &selected {
        let bytes = fs::read(p.abs(&e.rel_path))?;
        let bundle_path = format!("files/{}", e.rel_path);
        zip.add(&bundle_path, &bytes);
        if e.meta.kind == Kind::Card {
            cards += 1;
        }
        let note = if e.meta.supersedes.is_empty() {
            String::new()
        } else {
            format!("替代 {}", e.meta.supersedes)
        };
        readme_rows.push(format!(
            "| `{}` | {} | {} | {} | {} |",
            e.rel_path,
            e.meta.kind.as_str(),
            e.meta.status.as_str(),
            e.title.replace('|', "\\|"),
            note
        ));
        files_json.push(json!({
            "id": e.meta.id,
            "rel_path": e.rel_path,
            "bundle_path": bundle_path,
            "kind": e.meta.kind.as_str(),
            "status": e.meta.status.as_str(),
            "title": e.title,
            "task": e.meta.task,
            "tags": e.meta.tags,
            "supersedes": e.meta.supersedes,
            "sha256": e.meta.hash,
            "size": bytes.len(),
            "updated": e.meta.updated,
        }));
    }

    let created = now();
    let project_name = p
        .root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    let manifest = json!({
        "format": FORMAT,
        "version": VERSION,
        "created_at": created,
        "source_project": project_name,
        "counts": { "files": selected.len(), "cards": cards, "links": links.len() },
        "files": files_json,
        "links": links.iter().map(|(s, d)| json!({ "src": s, "dst": d })).collect::<Vec<_>>(),
    });

    let mut readme = String::new();
    readme.push_str(&format!("# Quillbox 知识包（{project_name}）\n\n"));
    readme.push_str(&format!("- 生成时间：{created}\n"));
    readme.push_str(&format!(
        "- 文件 {} 个（知识卡 {}）· 引用 {} 条\n",
        selected.len(),
        cards,
        links.len()
    ));
    readme.push_str("- 清单：`quillbox-bundle.json`；文件原件在 `files/` 下，保留原相对路径与身份块\n\n");
    readme.push_str("## 文件清单\n\n| 路径 | 类型 | 状态 | 标题 | 备注 |\n| --- | --- | --- | --- | --- |\n");
    for row in &readme_rows {
        readme.push_str(row);
        readme.push('\n');
    }

    zip.add("README.md", readme.as_bytes());
    zip.add(
        "quillbox-bundle.json",
        serde_json::to_string_pretty(&manifest)?.as_bytes(),
    );

    let bytes = zip.finish();
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(out, &bytes)?;

    Ok(BundleReport {
        out: out.to_string_lossy().to_string(),
        files: selected.len(),
        cards,
        links: links.len(),
        bytes: bytes.len(),
    })
}

// ── 导出器钩子 ──────────────────────────────────────────────────────────

/// 运行配置里的外部导出器：`<command> <args...> <bundle_path>`，cwd=项目根，
/// 环境变量 `QB_PROJECT_ROOT` / `QB_BUNDLE`；argv 逐个传入，**不经过 shell**。
/// 仅在用户显式要求（`qb export --exporter <name>`）时调用。
pub fn run_exporter(p: &Project, name: &str, bundle: &Path) -> Result<String> {
    let def = p
        .config
        .exporters
        .iter()
        .find(|e| e.name == name)
        .ok_or_else(|| {
            Error::Invalid(format!(
                "未配置导出器：{name}（在 .quillbox/config.toml 添加 [[exporters]]）"
            ))
        })?;
    if !bundle.is_file() {
        return Err(Error::Invalid("知识包不存在".into()));
    }
    let out = std::process::Command::new(&def.command)
        .args(&def.args)
        .arg(bundle)
        .current_dir(&p.root)
        .env("QB_PROJECT_ROOT", &p.root)
        .env("QB_BUNDLE", bundle)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| Error::Invalid(format!("导出器 {} 启动失败：{e}", def.command)))?;
    if !out.status.success() {
        let err: String = String::from_utf8_lossy(&out.stderr).chars().take(400).collect();
        return Err(Error::Invalid(format!(
            "导出器 {} 退出码 {:?}：{err}",
            def.name,
            out.status.code()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).chars().take(2000).collect())
}

// ── 导入 ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub from: String,
    pub imported: Vec<String>,
    pub overwritten: Vec<String>,
    /// (相对路径, 原因)
    pub skipped: Vec<(String, String)>,
    pub dry_run: bool,
}

/// 从 `.qbpkg` 导入到项目的受管目录（默认按外部未审来源处理）。
///
/// 只接受 `files/.quillbox/{docs,scripts,cards,archive}/...`：拒绝 `..`、绝对路径与其它位置。
/// 新写入与被覆盖的文件默认打上 `quarantine=true`、`provenance="external"`（外部隔离区）；
/// 外部覆盖也会把原有本地文档重新标为外部隔离，防止外部内容静默覆盖人类可信文档而不留标记。
pub fn import(p: &Project, bundle_path: &Path, overwrite: bool, dry_run: bool) -> Result<ImportReport> {
    import_with_options(p, bundle_path, overwrite, dry_run, false)
}

/// 从 `.qbpkg` 导入，可显式指定是否直接放行外部内容（`release_external=true`）。
///
/// - 同名且字节相同 → 跳过；同名不同内容 → 默认跳过，`overwrite=true` 才覆盖（保留目标侧原 id）；
/// - 导入文件的 id 若已被本项目其它文件占用 → 换发新 id；
/// - `dry_run=true` 只预演，不写任何文件、不触发 `sync`；
/// - `release_external=false`（默认）时新导入与覆盖的文件均写 `quarantine=true, provenance="external"`；
///   之后只能由人类核对后（如 `meta_io::human_verify_source` + `update_meta`）解除隔离。
pub fn import_with_options(
    p: &Project,
    bundle_path: &Path,
    overwrite: bool,
    dry_run: bool,
    release_external: bool,
) -> Result<ImportReport> {
    let bytes = fs::read(bundle_path)?;
    let entries = read_zip(&bytes)?;

    let manifest_raw = entries
        .iter()
        .find(|(n, _)| n == "quillbox-bundle.json")
        .map(|(_, d)| d.clone())
        .ok_or_else(|| Error::Invalid("不是有效的 .qbpkg：缺少 quillbox-bundle.json".into()))?;
    let manifest: serde_json::Value = serde_json::from_slice(&manifest_raw)?;
    if manifest.get("format").and_then(|v| v.as_str()) != Some(FORMAT) {
        return Err(Error::Invalid("不是有效的 .qbpkg：format 不匹配".into()));
    }
    let version = manifest.get("version").and_then(|v| v.as_u64()).unwrap_or(0);
    if version == 0 || version > VERSION as u64 {
        return Err(Error::Invalid(format!("不支持的包版本：{version}")));
    }

    let idx = p.index()?;
    let mut report = ImportReport {
        from: bundle_path.to_string_lossy().to_string(),
        imported: Vec::new(),
        overwritten: Vec::new(),
        skipped: Vec::new(),
        dry_run,
    };

    for (name, data) in &entries {
        let Some(rel) = name.strip_prefix("files/") else {
            continue;
        };
        if let Err(why) = safe_rel(rel) {
            report.skipped.push((rel.to_string(), why));
            continue;
        }
        let target = p.abs(rel);
        let old = idx.by_path(rel)?;
        let exists = target.is_file();

        if exists {
            let same = fs::read(&target).map(|b| b == *data).unwrap_or(false);
            if same {
                report.skipped.push((rel.to_string(), "已存在相同文件".into()));
                continue;
            }
            if !overwrite {
                report
                    .skipped
                    .push((rel.to_string(), "已存在同名文件（--overwrite 可覆盖）".into()));
                continue;
            }
        }

        if dry_run {
            if exists {
                report.overwritten.push(rel.to_string());
            } else {
                report.imported.push(rel.to_string());
            }
            continue;
        }

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, data)?;

        // 身份归一：覆盖时沿用目标侧原 id；id 与其它文件撞车时换发新 id；
        // 外部内容默认进入隔离区（quarantine + provenance=external），除非显式 release_external。
        if let Ok(loaded) = crate::meta_io::load(&target) {
            let mut meta = loaded.meta;
            let mut fix = false;
            if let Some(e) = &old {
                if meta.id != e.meta.id {
                    meta.id = e.meta.id.clone();
                    fix = true;
                }
            } else if !meta.id.is_empty() {
                if let Some(owner) = idx.get(&meta.id)? {
                    if owner.rel_path != rel {
                        meta.id = format!("qb-{}", uuid::Uuid::new_v4().simple());
                        fix = true;
                    }
                }
            }
            if !release_external && (!meta.quarantine || meta.provenance != "external") {
                meta.quarantine = true;
                meta.provenance = "external".to_string();
                fix = true;
            }
            if fix {
                meta.hash = crate::meta_io::content_hash(&loaded.body);
                crate::meta_io::save(&target, &meta, &loaded.body)?;
            }
        }

        if exists {
            report.overwritten.push(rel.to_string());
        } else {
            report.imported.push(rel.to_string());
        }
    }

    if !dry_run && (!report.imported.is_empty() || !report.overwritten.is_empty()) {
        p.sync()?;
    }
    Ok(report)
}

fn safe_rel(rel: &str) -> std::result::Result<(), String> {
    if rel.is_empty() || rel.contains('\\') || rel.contains(':') {
        return Err("非法路径".into());
    }
    if rel.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return Err("非法路径".into());
    }
    const ALLOWED: [&str; 4] = [
        ".quillbox/docs/",
        ".quillbox/scripts/",
        ".quillbox/cards/",
        ".quillbox/archive/",
    ];
    if !ALLOWED.iter().any(|p| rel.starts_with(p)) {
        return Err("只能导入 docs/scripts/cards/archive 下的文件".into());
    }
    Ok(())
}

/// 读取仅 store 的 ZIP（顺序解析 local file headers，不依赖压缩库）。
fn read_zip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let mut pos = 0usize;
    while pos + 30 <= bytes.len() {
        if bytes[pos..pos + 4] != [0x50, 0x4b, 0x03, 0x04] {
            break;
        }
        let flags = u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]);
        let method = u16::from_le_bytes([bytes[pos + 8], bytes[pos + 9]]);
        if flags & 0x0008 != 0 {
            return Err(Error::Invalid("不支持带数据描述符的 ZIP".into()));
        }
        if method != 0 {
            return Err(Error::Invalid("只支持未压缩（store）的 .qbpkg".into()));
        }
        let comp = u32::from_le_bytes(bytes[pos + 18..pos + 22].try_into().unwrap()) as usize;
        let name_len = u16::from_le_bytes([bytes[pos + 26], bytes[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]) as usize;
        let name_start = pos + 30;
        let name_end = name_start + name_len;
        if name_end > bytes.len() {
            return Err(Error::Invalid("ZIP 损坏：文件名越界".into()));
        }
        let name = String::from_utf8_lossy(&bytes[name_start..name_end]).to_string();
        let data_start = name_end + extra_len;
        let data_end = data_start + comp;
        if data_end > bytes.len() {
            return Err(Error::Invalid("ZIP 损坏：数据越界".into()));
        }
        out.push((name, bytes[data_start..data_end].to_vec()));
        pos = data_end;
    }
    if out.is_empty() {
        return Err(Error::Invalid("空文件或不是 ZIP".into()));
    }
    Ok(out)
}

// ── 极简 ZIP 写入器（store，UTF-8 文件名） ─────────────────────────────

struct Zip {
    buf: Vec<u8>,
    central: Vec<u8>,
    count: u16,
    time: u16,
    date: u16,
}

impl Zip {
    fn new() -> Self {
        let (time, date) = dos_now();
        Zip {
            buf: Vec::new(),
            central: Vec::new(),
            count: 0,
            time,
            date,
        }
    }

    fn add(&mut self, name: &str, data: &[u8]) {
        let crc = crc32(data);
        let offset = self.buf.len() as u32;
        let name_bytes = name.as_bytes();
        let size = data.len() as u32;

        // local file header
        self.buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        self.buf.extend_from_slice(&20u16.to_le_bytes());
        self.buf.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 文件名
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // stored
        self.buf.extend_from_slice(&self.time.to_le_bytes());
        self.buf.extend_from_slice(&self.date.to_le_bytes());
        self.buf.extend_from_slice(&crc.to_le_bytes());
        self.buf.extend_from_slice(&size.to_le_bytes());
        self.buf.extend_from_slice(&size.to_le_bytes());
        self.buf.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes());
        self.buf.extend_from_slice(name_bytes);
        self.buf.extend_from_slice(data);

        // central directory header
        self.central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        self.central.extend_from_slice(&20u16.to_le_bytes());
        self.central.extend_from_slice(&20u16.to_le_bytes());
        self.central.extend_from_slice(&0x0800u16.to_le_bytes());
        self.central.extend_from_slice(&0u16.to_le_bytes());
        self.central.extend_from_slice(&self.time.to_le_bytes());
        self.central.extend_from_slice(&self.date.to_le_bytes());
        self.central.extend_from_slice(&crc.to_le_bytes());
        self.central.extend_from_slice(&size.to_le_bytes());
        self.central.extend_from_slice(&size.to_le_bytes());
        self.central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        self.central.extend_from_slice(&0u16.to_le_bytes()); // extra
        self.central.extend_from_slice(&0u16.to_le_bytes()); // comment
        self.central.extend_from_slice(&0u16.to_le_bytes()); // disk
        self.central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        self.central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        self.central.extend_from_slice(&offset.to_le_bytes());
        self.central.extend_from_slice(name_bytes);

        self.count += 1;
    }

    fn finish(mut self) -> Vec<u8> {
        let cd_offset = self.buf.len() as u32;
        let cd_size = self.central.len() as u32;
        self.buf.extend_from_slice(&self.central);

        // end of central directory
        self.buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes());
        self.buf.extend_from_slice(&self.count.to_le_bytes());
        self.buf.extend_from_slice(&self.count.to_le_bytes());
        self.buf.extend_from_slice(&cd_size.to_le_bytes());
        self.buf.extend_from_slice(&cd_offset.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes());
        self.buf
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn dos_now() -> (u16, u16) {
    use chrono::{Datelike, Timelike};
    let n = chrono::Local::now();
    let time = ((n.hour() as u16) << 11) | ((n.minute() as u16) << 5) | ((n.second() as u16) / 2);
    let year = (n.year().max(1980) as u16) - 1980;
    let date = (year << 9) | ((n.month() as u16) << 5) | (n.day() as u16);
    (time, date)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project(name: &str) -> (std::path::PathBuf, Project) {
        let root = std::env::temp_dir().join(format!(
            "qb-bundle-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let p = Project::init(&root).unwrap();
        (root, p)
    }

    #[test]
    fn crc32_matches_reference_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn export_writes_zip_with_manifest_readme_and_files() {
        let (root, p) = temp_project("ok");
        fs::write(root.join(".quillbox/docs/方案.md"), "# 方案\n\n见 结论卡.md 与 方案.md。\n").unwrap();
        fs::write(
            root.join(".quillbox/cards/结论卡.md"),
            "---\nqb_kind: card\nqb_status: active\n---\n\n# 结论卡\n\n## 结论\n\n- 有证据（证据：方案.md）\n",
        )
        .unwrap();
        // 归档文件默认不导出
        fs::write(root.join(".quillbox/archive/旧文档.md"), "# 旧文档\n").unwrap();
        p.sync().unwrap();

        let idx = p.index().unwrap();
        let out = root.join("out/知识包.qbpkg");
        let rep = export(&p, &idx, &ExportOptions::default(), &out).unwrap();
        assert_eq!(rep.files, 2, "默认排除 archived");
        assert_eq!(rep.cards, 1);
        assert!(rep.links >= 1);
        assert!(out.exists());

        let bytes = fs::read(&out).unwrap();
        assert_eq!(&bytes[0..4], b"PK\x03\x04", "应是 ZIP 本地文件头");
        let text = String::from_utf8_lossy(&bytes);
        // store 方式：文件名与全文都能直接在归档里看到
        assert!(text.contains("README.md"));
        assert!(text.contains("quillbox-bundle.json"));
        assert!(text.contains("files/.quillbox/docs/方案.md"));
        assert!(text.contains("files/.quillbox/cards/结论卡.md"));
        assert!(text.contains("\"format\": \"quillbox-bundle\""));
        assert!(text.contains("\"version\": 1"));
        assert!(text.contains("\"cards\": 1"));
        assert!(!text.contains("旧文档.md"), "归档文件不应进默认导出");

        // 只导知识卡
        let out2 = root.join("out/cards.qbpkg");
        let rep2 = export(
            &p,
            &idx,
            &ExportOptions {
                kind: Some(Kind::Card),
                ..Default::default()
            },
            &out2,
        )
        .unwrap();
        assert_eq!(rep2.files, 1);

        // --all 包含归档
        let out3 = root.join("out/all.qbpkg");
        let rep3 = export(
            &p,
            &idx,
            &ExportOptions {
                all: true,
                ..Default::default()
            },
            &out3,
        )
        .unwrap();
        assert_eq!(rep3.files, 3);
    }

    #[test]
    fn only_links_between_exported_files_are_included() {
        let (root, p) = temp_project("links");
        fs::write(root.join(".quillbox/docs/a.md"), "# A\n\n见 b.md。\n").unwrap();
        fs::write(root.join(".quillbox/docs/b.md"), "# B\n\n见 c.md。\n").unwrap();
        fs::write(
            root.join(".quillbox/cards/c.md"),
            "---\nqb_kind: card\nqb_status: active\n---\n\n# C\n\n卡片。\n",
        )
        .unwrap();
        p.sync().unwrap();
        let idx = p.index().unwrap();

        // 只导 doc：a、b 在包内（1 条边 a→b），b→c 因 c 不在包内被剔除
        let out = root.join("out/docs-only.qbpkg");
        let rep = export(
            &p,
            &idx,
            &ExportOptions {
                kind: Some(Kind::Doc),
                tag: None,
                all: true,
            },
            &out,
        )
        .unwrap();
        assert_eq!(rep.files, 2);
        assert_eq!(rep.links, 1, "只应包含包内文件的边");

        // 全量：a→b 与 b→c 都在
        let out2 = root.join("out/all.qbpkg");
        let rep2 = export(&p, &idx, &ExportOptions::default(), &out2).unwrap();
        assert_eq!(rep2.files, 3);
        assert_eq!(rep2.links, 2);
    }

    #[test]
    fn import_roundtrips_export_and_respects_conflicts() {
        let (sroot, sp) = temp_project("imp-src");
        fs::write(sroot.join(".quillbox/docs/方案.md"), "# 方案\n\n内容。\n").unwrap();
        fs::write(
            sroot.join(".quillbox/cards/结论.md"),
            "---\nqb_kind: card\nqb_status: active\n---\n\n# 结论\n\n## 结论\n\n- 有证据（证据：方案.md）\n",
        )
        .unwrap();
        sp.sync().unwrap();
        let sidx = sp.index().unwrap();
        let out = sroot.join("out/k.qbpkg");
        export(&sp, &sidx, &ExportOptions::default(), &out).unwrap();

        // 空目标项目
        let (droot, dp) = temp_project("imp-dst");
        let rep = import(&dp, &out, false, true).unwrap();
        assert!(rep.dry_run);
        assert_eq!(rep.imported.len(), 2);
        assert!(!droot.join(".quillbox/docs/方案.md").exists(), "预演不写文件");

        let rep = import(&dp, &out, false, false).unwrap();
        assert_eq!(rep.imported.len(), 2, "{:?}", rep);
        assert!(rep.overwritten.is_empty() && rep.skipped.is_empty());
        let didx = dp.index().unwrap();
        assert_eq!(
            didx.by_path(".quillbox/cards/结论.md").unwrap().unwrap().meta.id,
            sidx.by_path(".quillbox/cards/结论.md").unwrap().unwrap().meta.id,
            "无冲突时保留原 id"
        );
        assert!(!didx.link_edges().unwrap().is_empty(), "引用边应随 sync 重建");
        assert!(!didx.search_chunks("有证据", 5).unwrap().is_empty(), "分块可检索");
        let dst_doc_id = didx.by_path(".quillbox/docs/方案.md").unwrap().unwrap().meta.id;

        // 再导一次：全部跳过
        let rep = import(&dp, &out, false, false).unwrap();
        assert_eq!(rep.imported.len(), 0);
        assert_eq!(rep.skipped.len(), 2);

        // 源里改了内容重新导出：默认跳过，--overwrite 覆盖且保留目标侧 id
        fs::write(sroot.join(".quillbox/docs/方案.md"), "# 方案\n\n改过的内容。\n").unwrap();
        sp.sync().unwrap();
        let sidx = sp.index().unwrap();
        let out2 = sroot.join("out/k2.qbpkg");
        export(&sp, &sidx, &ExportOptions::default(), &out2).unwrap();

        let rep = import(&dp, &out2, false, false).unwrap();
        // 方案.md 内容变了被跳过（需 --overwrite）；结论.md 相同也跳过
        assert_eq!(rep.skipped.len(), 2, "{:?}", rep.skipped);
        assert!(rep.skipped.iter().any(|(r, w)| r == ".quillbox/docs/方案.md" && w.contains("overwrite")));
        let rep = import(&dp, &out2, true, false).unwrap();
        // 首次导入已写入本地隔离标记（qb_quarantine / qb_provenance），字节与包内原件不同，
        // 因此 overwrite=true 下 方案.md 必被覆盖，结论.md 要么因字节一致跳过、要么随 overwrite 一并重写。
        assert!(
            rep.overwritten.contains(&".quillbox/docs/方案.md".to_string()),
            "overwrite=true 应覆盖改过的方案.md: {rep:?}"
        );
        assert_eq!(rep.overwritten.len() + rep.skipped.len(), 2, "{rep:?}");
        let didx = dp.index().unwrap();
        assert_eq!(
            didx.by_path(".quillbox/docs/方案.md").unwrap().unwrap().meta.id,
            dst_doc_id,
            "覆盖时应保留目标侧原 id"
        );
        assert!(fs::read_to_string(droot.join(".quillbox/docs/方案.md")).unwrap().contains("改过的内容"));
        // 覆盖写入的外部内容同样进入隔离区且 provenance=external
        for rel in [".quillbox/docs/方案.md", ".quillbox/cards/结论.md"] {
            let lm = crate::meta_io::load(&droot.join(rel)).unwrap().meta;
            assert!(lm.quarantine && lm.untrusted(), "{rel} 应在隔离区: {lm:?}");
            assert_eq!(lm.provenance, "external");
        }
    }

    #[test]
    fn import_quarantine_roundtrip_and_human_release() {
        let (sroot, sp) = temp_project("q-src");
        fs::write(
            sroot.join(".quillbox/docs/外部文章.md"),
            "# 外部文章\n\n外部导入正文。\n",
        )
        .unwrap();
        fs::write(sroot.join(".quillbox/scripts/fetch.py"), "print('fetch')\n").unwrap();
        sp.sync().unwrap();
        // 给脚本设置 never_inject=true，验证导入打隔离标记不会清掉 never_inject
        let script_abs = sroot.join(".quillbox/scripts/fetch.py");
        let mut sm = crate::meta_io::load(&script_abs).unwrap().meta;
        sm.never_inject = true;
        crate::meta_io::update_meta(&script_abs, &sm).unwrap();
        sp.sync().unwrap();
        let sidx = sp.index().unwrap();
        let out = sroot.join("out/q.qbpkg");
        export(&sp, &sidx, &ExportOptions::default(), &out).unwrap();

        // dry_run 不写任何文件
        let (droot, dp) = temp_project("q-dst");
        let dry = import(&dp, &out, false, true).unwrap();
        assert!(dry.dry_run && dry.imported.len() == 2);
        assert!(!droot.join(".quillbox/docs/外部文章.md").exists());
        assert!(!droot.join(".quillbox/scripts/fetch.py").exists());

        // 默认 import：frontmatter 与注释 JSON 两种风格都落盘 quarantine=true / provenance=external
        let rep = import(&dp, &out, false, false).unwrap();
        assert_eq!(rep.imported.len(), 2);
        let doc_path = droot.join(".quillbox/docs/外部文章.md");
        let py_path = droot.join(".quillbox/scripts/fetch.py");
        let dm = crate::meta_io::load(&doc_path).unwrap().meta;
        assert!(dm.quarantine && dm.untrusted());
        assert_eq!(dm.provenance, "external");
        let pm = crate::meta_io::load(&py_path).unwrap().meta;
        assert!(pm.quarantine && pm.untrusted());
        assert_eq!(pm.provenance, "external");
        assert!(pm.never_inject, "never_inject 必须保留");
        // sync 后索引中的 meta 同样带隔离标记
        let didx = dp.index().unwrap();
        assert!(didx.by_path(".quillbox/docs/外部文章.md").unwrap().unwrap().meta.quarantine);

        // 人类核对后解除隔离（human_verify_source + update_meta），provenance 可更新为 human
        let mut rel_meta = dm.clone();
        rel_meta.updated = "2026-01-01T00:00:00Z".to_string();
        crate::meta_io::human_verify_source(&dp.root, &mut rel_meta, true, true);
        assert!(!rel_meta.verified_at.is_empty());
        assert_ne!(rel_meta.updated, "2026-01-01T00:00:00Z", "extend_ttl_from_now 刷新 updated");
        rel_meta.provenance = "human".to_string();
        crate::meta_io::update_meta(&doc_path, &rel_meta).unwrap();
        let loaded_after = crate::meta_io::load(&doc_path).unwrap();
        let after = &loaded_after.meta;
        assert!(!after.quarantine && !after.untrusted());
        assert_eq!(after.provenance, "human");
        assert_eq!(after.hash, crate::meta_io::content_hash(&loaded_after.body));

        // release_external=true 时不打隔离标记
        let (_droot2, dp2) = temp_project("q-dst-release");
        let rep2 = import_with_options(&dp2, &out, false, false, true).unwrap();
        assert_eq!(rep2.imported.len(), 2);
        let m2 = crate::meta_io::load(&dp2.root.join(".quillbox/docs/外部文章.md"))
            .unwrap()
            .meta;
        assert!(!m2.quarantine, "release_external=true 不应隔离");
    }

    #[test]
    fn import_reassigns_colliding_id_and_rejects_unsafe_paths() {
        let (sroot, sp) = temp_project("col-src");
        fs::write(sroot.join(".quillbox/docs/a.md"), "# A\n\n内容。\n").unwrap();
        sp.sync().unwrap();
        let sidx = sp.index().unwrap();
        let src_id = sidx.by_path(".quillbox/docs/a.md").unwrap().unwrap().meta.id;
        let out = sroot.join("out/k.qbpkg");
        export(&sp, &sidx, &ExportOptions::default(), &out).unwrap();

        // 目标侧先放一个文件抢占同一个 id
        let (droot, dp) = temp_project("col-dst");
        fs::write(
            droot.join(".quillbox/docs/other.md"),
            format!("---\nqb_kind: doc\nqb_status: draft\nqb_id: {src_id}\n---\n\n# 其他\n"),
        )
        .unwrap();
        dp.sync().unwrap();
        let rep = import(&dp, &out, false, false).unwrap();
        assert_eq!(rep.imported, vec![".quillbox/docs/a.md".to_string()]);
        let didx = dp.index().unwrap();
        assert_ne!(
            didx.by_path(".quillbox/docs/a.md").unwrap().unwrap().meta.id,
            src_id,
            "id 被占用应换发新 id"
        );
        assert_eq!(didx.get(&src_id).unwrap().unwrap().rel_path, ".quillbox/docs/other.md");

        // 恶意包：越界路径与受管目录之外的文件一律拒绝
        let mut z = Zip::new();
        z.add("quillbox-bundle.json", br#"{"format":"quillbox-bundle","version":1}"#);
        z.add("files/../evil.md", b"x");
        z.add("files/.quillbox/config.toml", b"[policy]\n");
        z.add("files/.quillbox/docs/../../escape.md", b"x");
        let evil = droot.join("evil.qbpkg");
        fs::write(&evil, z.finish()).unwrap();
        let rep = import(&dp, &evil, true, false).unwrap();
        assert!(rep.imported.is_empty() && rep.overwritten.is_empty());
        assert_eq!(rep.skipped.len(), 3, "{:?}", rep.skipped);
        assert!(!droot.join("evil.md").exists());
        assert!(!droot.join("escape.md").exists());
        assert!(fs::read_to_string(droot.join(".quillbox/config.toml")).unwrap().contains("stale_gc_days"));
    }

    #[test]
    fn run_exporter_executes_configured_command_without_shell() {
        let (root, p) = temp_project("exp");
        let (cmd, args) = if cfg!(windows) {
            ("cmd", vec!["/C".to_string(), "echo".to_string(), "exporter-ok".to_string()])
        } else {
            ("sh", vec!["-c".to_string(), "echo exporter-ok".to_string()])
        };
        let mut cfg = p.config.clone();
        cfg.exporters.push(crate::config::ExporterConfig {
            name: "demo".into(),
            command: cmd.into(),
            args,
        });
        cfg.save(&p.layout.config()).unwrap();
        let p2 = Project::open(&root).unwrap();

        fs::write(root.join(".quillbox/docs/a.md"), "# A\n\n正文。\n").unwrap();
        p2.sync().unwrap();
        let idx = p2.index().unwrap();
        let out = root.join("out.kbpkg");
        export(&p2, &idx, &ExportOptions::default(), &out).unwrap();

        let stdout = run_exporter(&p2, "demo", &out).unwrap();
        assert!(stdout.contains("exporter-ok"), "stdout: {stdout}");
        assert!(stdout.contains("out.kbpkg"), "应把包路径作为最后一个参数传入: {stdout}");

        // 未配置的名字 → 明确报错
        assert!(run_exporter(&p2, "nope", &out).is_err());
    }
}
