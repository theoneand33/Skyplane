//! The ChatGPT account that Codex is signed in to. Codex keeps the sign-in and renews it; this only reads it.

use super::told;
use cg_core::ports::ProviderError;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// No `Debug`, so that the token gets into no message.
pub struct Account {
    pub token: String,
    pub id: Option<String>,
}

/// Where Codex keeps the sign-in. `codex_home` is what the variable `CODEX_HOME` says.
pub fn sign_in_file(codex_home: Option<String>) -> PathBuf {
    let home = codex_home.filter(|home| !home.trim().is_empty()).map(PathBuf::from);
    home.unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".codex")).join("auth.json")
}

impl Account {
    pub fn read(file: &Path) -> Result<Self, ProviderError> {
        let signed_out = || told("Sign in to ChatGPT with Codex first. Skydive takes no API key.");
        let text = std::fs::read(file).map_err(|_| signed_out())?;
        let sign_in: Value = serde_json::from_slice(&text).map_err(|_| signed_out())?;
        let tokens = &sign_in["tokens"];
        let field = |name: &str| tokens[name].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
        Ok(Self { token: field("access_token").ok_or_else(signed_out)?, id: field("account_id") })
    }
}
