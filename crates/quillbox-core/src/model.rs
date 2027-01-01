use serde::{Deserialize, Serialize};

/// 文件类型决定了默认生命周期：`doc` / `script` / `card` 是资产，长期保留；
/// `report` / `log` 是过程产物，到期后会被标记为 stale 并提示清理。
/// `card` 是知识卡（L1 编译页）：把多篇证据文档的结论综合成一页。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Doc,
    Script,
    Report,
    Log,
    /// 知识卡：L1 编译页，跨文档的结论页
    Card,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Doc => "doc",
            Kind::Script => "script",
            Kind::Report => "report",
            Kind::Log => "log",
            Kind::Card => "card",
        }
    }

    pub fn parse(s: &str) -> Kind {
        match s.trim().to_ascii_lowercase().as_str() {
            "script" => Kind::Script,
            "report" => Kind::Report,
            "log" => Kind::Log,
            "card" => Kind::Card,
            _ => Kind::Doc,
        }
    }

    /// 受管目录名。
    pub fn dir(self) -> &'static str {
        match self {
            Kind::Script => "scripts",
            Kind::Card => "cards",
            _ => "docs",
        }
    }

    /// 默认存活天数；`None` 表示长期保留。
    pub fn default_ttl_days(self) -> Option<i64> {
        match self {
            Kind::Doc | Kind::Script | Kind::Card => None,
            Kind::Report => Some(14),
            Kind::Log => Some(7),
        }
    }

    pub fn is_asset(self) -> bool {
        matches!(self, Kind::Doc | Kind::Script | Kind::Card)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Draft,
    Active,
    Stale,
    Archived,
    Trashed,
    /// 被更新的知识卡显式替代（内容保留不改写，只是状态变化）
    Superseded,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Draft => "draft",
            Status::Active => "active",
            Status::Stale => "stale",
            Status::Archived => "archived",
            Status::Trashed => "trashed",
            Status::Superseded => "superseded",
        }
    }

    pub fn parse(s: &str) -> Status {
        match s.trim().to_ascii_lowercase().as_str() {
            "active" => Status::Active,
            "stale" => Status::Stale,
            "archived" => Status::Archived,
            "trashed" => Status::Trashed,
            "superseded" => Status::Superseded,
            _ => Status::Draft,
        }
    }

    pub fn all() -> [Status; 6] {
        [
            Status::Draft,
            Status::Active,
            Status::Stale,
            Status::Archived,
            Status::Trashed,
            Status::Superseded,
        ]
    }
}

/// 文件身份。写进文件自身，因此文件被复制到别处也不会丢身份。
/// `serde(default)`：旧版本写的 JSON 注释块缺少新字段时仍能解析。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Meta {
    pub id: String,
    pub kind: Kind,
    /// 原始 kind 字符串（注册表里的自定义 id，如 `adr`）；空 = 用 `kind` 的内置枚举名。
    pub kind_name: String,
    pub status: Status,
    /// `agent` / `human` / `adopted`
    pub source: String,
    pub session: String,
    pub task: String,
    pub created: String,
    pub updated: String,
    pub ttl_days: Option<i64>,
    /// 正文内容的 sha256，用于去重。
    pub hash: String,
    pub tags: Vec<String>,
    /// 被收编前的原始路径（相对项目根）。
    pub origin: String,
    /// 仅知识卡使用：被本卡显式替代的旧卡（id、相对路径或文件名）。
    pub supersedes: String,
    /// 永不注入模型上下文；即使被检索命中，检索/上下文层也必须过滤。
    #[serde(default)]
    pub never_inject: bool,
    /// 外部导入隔离标记：尚未经人工核对的资料，仍可检索但必须标 untrusted。
    #[serde(default)]
    pub quarantine: bool,
    /// 内容来源类型：`human` | `agent` | `external`；空时按 `source` 推断。
    #[serde(default)]
    pub provenance: String,
    /// 上游源文件路径（相对项目根或绝对路径）。
    #[serde(default)]
    pub source_path: String,
    /// 上游源文件内容哈希（`meta_io::content_hash`），用于新鲜度核对。
    #[serde(default)]
    pub source_hash: String,
    /// 最近一次人工核对上游源的时间（RFC3339）。
    #[serde(default)]
    pub verified_at: String,
}

impl Meta {
    /// 对外展示 / 存储 / 过滤用的 kind 名：自定义 id 优先，否则内置枚举名。
    pub fn kind_key(&self) -> &str {
        if self.kind_name.trim().is_empty() {
            self.kind.as_str()
        } else {
            self.kind_name.as_str()
        }
    }

    /// 是否属于不可全信的外部未审来源：等价于 `quarantine` 标记。
    pub fn untrusted(&self) -> bool {
        self.quarantine
    }

    /// 有效来源类型：显式 `provenance`（去首尾空白）优先；否则 `source == "human"` 为 `human`，其余为 `agent`。
    pub fn effective_provenance(&self) -> &str {
        if !self.provenance.trim().is_empty() {
            self.provenance.trim()
        } else if self.source == "human" {
            "human"
        } else {
            "agent"
        }
    }
}

/// 索引中的一条记录：身份 + 派生信息。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Entry {
    pub meta: Meta,
    pub rel_path: String,
    pub size: u64,
    pub title: String,
    pub summary: String,
    /// 被其他受管文档或 AGENTS.md 引用的次数；>0 时清理前会告警。
    pub refs: u32,
    /// 距离过期还有多少天；负数表示已超期。
    pub days_left: Option<i64>,
}

impl Entry {
    pub fn is_expired(&self) -> bool {
        self.days_left.map(|d| d < 0).unwrap_or(false)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub at: String,
    pub file_id: String,
    pub action: String,
    pub detail: String,
}

/// 提案-批准台账：agent 只能「提议」破坏性动作，由人批准后执行。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Proposal {
    /// `pr-<8 位十六进制>`
    pub id: String,
    /// gc | trash_purge | adopt_all | cache_clean | clean_dirs
    pub kind: String,
    /// JSON 对象字符串（如 `{"force":true}` 或 `{"days":0}`）
    pub args: String,
    pub reason: String,
    /// pending | approved | rejected
    pub status: String,
    pub created_at: String,
    pub decided_at: String,
    pub decided_by: String,
    /// 批准执行后的结果摘要（或被拒理由）
    pub result: String,
    /// 创建时规范化 args 的 SHA-256；批准时复核，防止提案落盘后参数被篡改/“批准 A 执行 B”。
    /// 旧记录缺省为空字符串（跳过复核，向后兼容）。
    #[serde(default)]
    pub args_sha256: String,
}
