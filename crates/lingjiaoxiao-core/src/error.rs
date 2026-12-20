//! Pure-Rust error types for lingjiaoxiao-core (mapped to PostgreSQL SQLSTATE 22023 in lingjiaoxiao-pg).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LingjiaoxiaoError(pub String);

/// Backwards-compatible alias used internally across core modules.
pub type ParamError = LingjiaoxiaoError;

pub type Result<T> = std::result::Result<T, LingjiaoxiaoError>;

impl LingjiaoxiaoError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl std::fmt::Display for LingjiaoxiaoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LingjiaoxiaoError {}
