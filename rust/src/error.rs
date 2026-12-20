//! Error types mapped to PostgreSQL SQLSTATE 22023 (invalid_parameter_value).

#[derive(Debug, Clone)]
pub struct ParamError(pub String);

pub type Result<T> = std::result::Result<T, ParamError>;

impl ParamError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl std::fmt::Display for ParamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParamError {}
