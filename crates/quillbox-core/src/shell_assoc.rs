//! Windows 文件关联：把 Quillbox 注册为 `.md` / `.markdown` 的打开方式（当前用户 HKCU，无需管理员）。
//!
//! 动作：
//! 1. 写 ProgID `Quillbox.Markdown`（DefaultIcon + shell\open\command）；
//! 2. 把 ProgID 写入 `.md` / `.markdown` 的 `OpenWithProgids`（Classes 与 Explorer\FileExts 两处）；
//! 3. 写 `Applications\<exe 名>`（SupportedTypes、FriendlyAppName、open command）——让「打开方式」列表出现 Quillbox；
//! 4. 写 `Software\Quillbox\Capabilities` + `RegisteredApplications`——让「默认应用」设置里出现 Quillbox；
//! 5. 可选：写 `.md`/`.markdown` 的类默认值、必要时拉起 Windows「打开方式」选择框由用户点「始终」
//!    （Windows 10/11 的 UserChoice 受系统哈希保护，默认应用需用户在系统弹窗里确认一次）。

use std::path::Path;

use serde::Serialize;

pub const PROG_ID: &str = "Quillbox.Markdown";

#[derive(Debug, Clone, Serialize, Default)]
pub struct MarkdownAssocReport {
    pub exe: String,
    pub prog_id: String,
    pub keys_written: usize,
    /// 是否尝试写入类默认值
    pub default_set: bool,
    /// 关于系统默认应用的说明（Windows 会要求用户在弹窗里点「始终」）
    pub default_note: String,
    /// 是否拉起了「打开方式」选择框
    pub picker_launched: bool,
    pub message: String,
}

#[cfg(windows)]
pub fn register_markdown(
    exe: &Path,
    set_default: bool,
    picker_sample: Option<&Path>,
) -> crate::error::Result<MarkdownAssocReport> {
    use std::process::Command;
    use winreg::enums::*;
    use winreg::RegKey;

    let exe = crate::project::canonical(exe);
    if !exe.is_file() {
        return Err(crate::error::Error::Invalid(format!(
            "找不到可执行文件：{}",
            exe.display()
        )));
    }
    let exe_s = exe.to_string_lossy().to_string();
    let exe_name = exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Quillbox.exe")
        .to_string();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let mut n = 0usize;
    let cmd = format!("\"{exe_s}\" \"%1\"");
    let icon = format!("\"{exe_s}\",0");

    fn sz(hkcu: &RegKey, path: &str, name: &str, val: &str, n: &mut usize) -> crate::error::Result<()> {
        let (k, _) = hkcu.create_subkey(path)?;
        k.set_value(name, &val)?;
        *n += 1;
        Ok(())
    }
    fn none(hkcu: &RegKey, path: &str, name: &str, n: &mut usize) -> crate::error::Result<()> {
        let (k, _) = hkcu.create_subkey(path)?;
        k.set_raw_value(
            name,
            &winreg::RegValue {
                bytes: std::borrow::Cow::Borrowed(&[]),
                vtype: REG_NONE,
            },
        )?;
        *n += 1;
        Ok(())
    }

    // 1) ProgID
    let pid = format!("Software\\Classes\\{PROG_ID}");
    sz(&hkcu, &pid, "", "Markdown 文档 (Quillbox)", &mut n)?;
    sz(&hkcu, &format!("{pid}\\DefaultIcon"), "", &icon, &mut n)?;
    sz(&hkcu, &format!("{pid}\\shell\\open\\command"), "", &cmd, &mut n)?;

    // 2) 扩展名：OpenWithProgids（Classes + Explorer\FileExts）
    for ext in [".md", ".markdown"] {
        sz(&hkcu, &format!("Software\\Classes\\{ext}"), "", PROG_ID, &mut n)?;
        none(&hkcu, &format!("Software\\Classes\\{ext}\\OpenWithProgids"), PROG_ID, &mut n)?;
        none(
            &hkcu,
            &format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\{ext}\\OpenWithProgids"),
            PROG_ID,
            &mut n,
        )?;
    }

    // 3) Applications\<exe 名>
    let app = format!("Software\\Classes\\Applications\\{exe_name}");
    sz(&hkcu, &app, "", "Quillbox", &mut n)?;
    sz(&hkcu, &app, "FriendlyAppName", "Quillbox", &mut n)?;
    sz(&hkcu, &app, "ApplicationName", "Quillbox", &mut n)?;
    sz(&hkcu, &app, "ApplicationDescription", "本地 Markdown、知识收容与智能体协作工作台", &mut n)?;
    sz(&hkcu, &format!("{app}\\DefaultIcon"), "", &icon, &mut n)?;
    sz(&hkcu, &format!("{app}\\shell\\open\\command"), "", &cmd, &mut n)?;
    for ext in [".md", ".markdown"] {
        none(&hkcu, &format!("{app}\\SupportedTypes"), ext, &mut n)?;
    }

    // 4) Capabilities + RegisteredApplications
    let cap = "Software\\Quillbox\\Capabilities";
    sz(&hkcu, cap, "ApplicationName", "Quillbox", &mut n)?;
    sz(&hkcu, cap, "ApplicationDescription", "本地 Markdown、知识收容与智能体协作工作台", &mut n)?;
    for ext in [".md", ".markdown"] {
        sz(&hkcu, &format!("{cap}\\FileAssociations"), ext, PROG_ID, &mut n)?;
    }
    sz(
        &hkcu,
        "Software\\RegisteredApplications",
        "Quillbox",
        "Software\\Quillbox\\Capabilities",
        &mut n,
    )?;

    // 5) 拉取用户确认（可选）：打开 Windows「打开方式」选择框
    let mut picker_launched = false;
    if let Some(sample) = picker_sample {
        if sample.exists() {
            let _ = Command::new("rundll32.exe")
                .arg("shell32.dll,OpenAs_RunDLL")
                .arg(sample)
                .spawn();
            picker_launched = true;
        }
    }

    let note = if set_default {
        "已写入类默认值（HKCU\\Software\\Classes\\.md）。Windows 10/11 的 UserChoice 由系统校验：若仍弹出「选择应用」，请选择 Quillbox 并点「始终」，系统会把 Quillbox 记录为默认 .md 打开应用。".to_string()
    } else {
        "已注册为可选的 .md 打开方式；如要设为默认，请重新运行并加 --set-default，再在系统弹出的「打开方式」中选择 Quillbox 并点「始终」。".to_string()
    };

    Ok(MarkdownAssocReport {
        exe: exe_s,
        prog_id: PROG_ID.to_string(),
        keys_written: n,
        default_set: set_default,
        default_note: note,
        picker_launched,
        message: format!(
            "已为当前用户注册 .md / .markdown 关联（{n} 个注册表值，ProgID {PROG_ID}）"
        ),
    })
}

#[cfg(not(windows))]
pub fn register_markdown(
    _exe: &Path,
    _set_default: bool,
    _picker_sample: Option<&Path>,
) -> crate::error::Result<MarkdownAssocReport> {
    Err(crate::error::Error::Invalid(
        "文件关联注册目前仅支持 Windows".into(),
    ))
}
