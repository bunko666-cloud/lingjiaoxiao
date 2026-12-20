//! Pure-Rust error types and option validation helpers for lingjiaoxiao-core
//! (mapped to PostgreSQL SQLSTATE 22023 in lingjiaoxiao-pg).

use serde_json::{Map, Value};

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

/// Strictly validate that every key in a JSON options object is in `allowed`.
/// If an unknown key is present, returns a descriptive SQLSTATE 22023 error
/// including a "did you mean ...?" suggestion when applicable and the full list
/// of valid option keys.
pub fn validate_opts_keys(
    obj: &Map<String, Value>,
    allowed: &[&str],
    aliases: &[(&str, &str)],
) -> Result<()> {
    for key in obj.keys() {
        if !allowed.iter().any(|a| a == key) {
            let suggestion = aliases
                .iter()
                .find(|(alias, _)| alias.eq_ignore_ascii_case(key))
                .map(|(_, target)| *target)
                .or_else(|| {
                    let lower = key.to_lowercase();
                    allowed.iter().copied().find(|a| {
                        a.contains(&lower) || lower.contains(a)
                    })
                });
            let valid_list = allowed.join(", ");
            if let Some(target) = suggestion {
                return Err(ParamError::new(format!(
                    "unknown option '{key}' (did you mean '{target}'?); valid options: {valid_list}"
                )));
            } else {
                return Err(ParamError::new(format!(
                    "unknown option '{key}'; valid options: {valid_list}"
                )));
            }
        }
    }
    Ok(())
}
