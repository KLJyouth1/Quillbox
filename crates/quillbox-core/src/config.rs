use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::model::Kind;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub policy: Policy,
    pub guard: Guard,
    pub scan: Scan,
    pub lint: LintConfig,
    /// 外部导出器：`qb export --exporter <name>` 显式调用时才运行（argv 逐个传入，不经过 shell）
    pub exporters: Vec<ExporterConfig>,
    /// 自定义类型注册表（`[[kinds]]`）：把自定义 id（如 adr）映射到内置 base 类型与 TTL 覆盖
    pub kinds: Vec<KindDef>,
}

/// 自定义类型定义（`.quillbox/config.toml` 的 `[[kinds]]`）。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct KindDef {
    /// 类型 id（写入 `qb_kind`，如 adr）
    pub id: String,
    /// 展示用标签（可空，缺省 = id）
    pub label: String,
    /// 基础类型：doc | script | report | log | card（决定目录与默认行为）
    pub base: String,
    /// 可选 TTL 覆盖：缺省 = 用 base 默认；0 或负数 = 长期保留；>0 = 天数
    pub ttl_days: Option<i64>,
}

/// 外部导出器定义（`.quillbox/config.toml` 的 `[[exporters]]`）。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ExporterConfig {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// 外部 lint 插件定义（`[lint.plugins]` / `[[lint.plugins]]`）；仅 `qb lint --plugins` 显式开启时运行。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LintPlugin {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// 体检策略：关闭规则或覆盖严重度（策略扩展点，见 docs/PLUGINS.md）。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LintConfig {
    /// 关闭的规则名（如 broken-link / orphan / stale-draft …）
    pub disabled: Vec<String>,
    /// 覆盖某条规则的严重度：error | warn | info
    pub severity: std::collections::BTreeMap<String, String>,
    /// 跳过体检的路径片段（如导入的只读语料 `docs/corpus`）：rel_path 含任一子串即不体检
    #[serde(default)]
    pub exclude_paths: Vec<String>,
    /// 按规则的失败动作（Guardrails OnFailAction 的本地化）：
    /// `off`/`filter` 丢弃；`info`/`warn`/`error`/`exception` 覆盖严重度；
    /// `fix`/`fix_reask` 保留问题并附修复建议（`LintIssue.fix`）。优先级高于 `severity`。
    #[serde(default)]
    pub on_fail: std::collections::BTreeMap<String, String>,
    /// 外部 lint 插件（显式 opt-in）
    #[serde(default)]
    pub plugins: Vec<LintPlugin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// `report` 类文件的存活天数；未配置（None）时用类型默认值 14 天。
    pub report_ttl_days: Option<i64>,
    /// `log` 类文件的存活天数。
    pub log_ttl_days: Option<i64>,
    /// 标记为 stale 之后，再过多少天才允许移入回收站。
    pub stale_gc_days: i64,
    /// 回收站内保留多少天后才允许永久删除。
    pub trash_purge_days: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Guard {
    /// 磁盘剩余空间低于该百分比时告警。
    pub warn_free_pct: f64,
    /// 低于该百分比时严重告警。
    pub critical_free_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Scan {
    /// 扫描时跳过的目录名。
    pub ignore_dirs: Vec<String>,
    /// 根目录中永不收编的文件名（项目自有文档）。
    pub protected: Vec<String>,
    /// 会被识别为「游离产物」的扩展名。
    pub adopt_exts: Vec<String>,
    /// 除项目根目录外，额外巡检的目录（相对项目根）。
    pub watch_dirs: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            policy: Policy::default(),
            guard: Guard::default(),
            scan: Scan::default(),
            lint: LintConfig::default(),
            exporters: Vec::new(),
            kinds: Vec::new(),
        }
    }
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            report_ttl_days: None,
            log_ttl_days: None,
            stale_gc_days: 7,
            trash_purge_days: 7,
        }
    }
}

impl Default for Guard {
    fn default() -> Self {
        Guard {
            warn_free_pct: 15.0,
            critical_free_pct: 10.0,
        }
    }
}

impl Default for Scan {
    fn default() -> Self {
        Scan {
            ignore_dirs: [
                ".git",
                ".quillbox",
                "node_modules",
                "target",
                "dist",
                "build",
                "out",
                ".next",
                ".turbo",
                ".venv",
                "venv",
                "__pycache__",
                ".idea",
                ".vscode",
                "vendor",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            protected: [
                "README.md",
                "readme.md",
                "CHANGELOG.md",
                "LICENSE",
                "LICENSE.md",
                "AGENTS.md",
                "CLAUDE.md",
                "GEMINI.md",
                "CONTRIBUTING.md",
                "SECURITY.md",
                "CODE_OF_CONDUCT.md",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            adopt_exts: [
                "md", "markdown", "mdx", "txt", "ps1", "sh", "bash", "py", "js", "mjs", "cjs",
                "ts", "tsx", "jsx", "bat", "cmd", "sql", "rb", "go", "rs",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            watch_dirs: Vec::new(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Config> {
        if !path.exists() {
            return Ok(Config::default());
        }
        let text = fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self)?;
        fs::write(path, text)?;
        Ok(())
    }

    /// 某类型文件的存活天数：配置优先，未配置时用类型默认值。
    pub fn ttl_for(&self, kind: Kind) -> Option<i64> {
        match kind {
            Kind::Report => self.policy.report_ttl_days.or(kind.default_ttl_days()),
            Kind::Log => self.policy.log_ttl_days.or(kind.default_ttl_days()),
            other => other.default_ttl_days(),
        }
    }

    /// 把任意 kind 字符串解析为 (基础类型, 生效 TTL)：注册表里的自定义 id 用其 base 与 ttl_days 覆盖；
    /// 未注册的字符串按内置规则 `Kind::parse` 回退。
    pub fn resolve_kind(&self, raw: &str) -> (Kind, Option<i64>) {
        let key = raw.trim();
        if let Some(def) = self.kinds.iter().find(|k| k.id.eq_ignore_ascii_case(key)) {
            let base = Kind::parse(&def.base);
            let ttl = match def.ttl_days {
                Some(d) if d > 0 => Some(d),
                Some(_) => None,
                None => self.ttl_for(base),
            };
            return (base, ttl);
        }
        let base = Kind::parse(key);
        (base, self.ttl_for(base))
    }
}
