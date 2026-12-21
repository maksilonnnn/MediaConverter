//! Localized application error carrying an exit code and a technical detail
//! string that is written to the log but not shown verbatim to the user.

use std::fmt;

#[derive(Debug, Clone)]
pub struct AppError {
    pub exit_code: i32,
    /// Localized user-facing message.
    pub message: String,
    /// Technical detail for the log.
    pub detail: String,
}

impl AppError {
    pub fn new(exit_code: i32, message: impl Into<String>) -> Self {
        Self {
            exit_code,
            message: message.into(),
            detail: String::new(),
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.detail.is_empty() {
            write!(f, "{} (exit {})", self.message, self.exit_code)
        } else {
            write!(f, "{} [{}] (exit {})", self.message, self.detail, self.exit_code)
        }
    }
}

impl std::error::Error for AppError {}
