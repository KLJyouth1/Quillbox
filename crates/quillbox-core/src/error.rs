use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("读写失败：{0}")]
    Io(#[from] std::io::Error),

    #[error("检索引擎错误：{0}")]
    Engine(String),

    #[error("JSON 解析失败：{0}")]
    Json(#[from] serde_json::Error),

    #[error("配置解析失败：{0}")]
    Toml(#[from] toml::de::Error),

    #[error("配置写入失败：{0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("{0} 不是 Quillbox 项目（缺少 .quillbox 目录），先运行 `qb init`")]
    NotInitialized(PathBuf),

    #[error("已存在 Quillbox 项目：{0}")]
    AlreadyInitialized(PathBuf),

    #[error("找不到文件：{0}")]
    NotFound(String),

    #[error("{0}")]
    Invalid(String),

    /// preflight 门禁未通过（CLI 以退出码 1 结束，不再打印错误前缀）
    #[error("preflight 未通过")]
    Gate(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<tantivy::TantivyError> for Error {
    fn from(e: tantivy::TantivyError) -> Self {
        Error::Engine(e.to_string())
    }
}
