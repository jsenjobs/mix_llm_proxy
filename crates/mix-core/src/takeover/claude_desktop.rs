//! Claude Desktop uses a platform-specific profile/config-library schema that
//! cannot be switched safely from a simple managed provider entry. The HTTP
//! route is available, but takeover is intentionally disabled.

use super::{TakeoverError, TakeoverPaths, TakeoverStatus};
use crate::config::Config;

pub fn apply(_paths: &TakeoverPaths, _config: &Config) -> Result<(), TakeoverError> {
    Err(TakeoverError::Conflict(
        "Claude Desktop takeover is not supported; use HTTP-only mode".into(),
    ))
}

pub fn revert(_paths: &TakeoverPaths) -> Result<(), TakeoverError> {
    Ok(())
}

pub fn status(_paths: &TakeoverPaths, _config: &Config) -> TakeoverStatus {
    TakeoverStatus::NotSupported
}
