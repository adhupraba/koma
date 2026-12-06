//! The app identity from `crates/koma-app/Cargo.toml`, the one config file for it (ADR-0023, ADR-0034).

use crate::system::System;
use anyhow::{Context, anyhow};

/// The manifest that holds the identity, relative to the workspace root.
pub const MANIFEST: &str = "crates/koma-app/Cargo.toml";

/// Who the app is, as packaging shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIdentity {
    /// Reverse-DNS app ID.
    pub identifier: String,
    /// The name people see.
    pub product_name: String,
    /// The publisher installers show.
    pub publisher: String,
}

/// Reads the identity from `[package.metadata.packager]` in [`MANIFEST`].
///
/// # Errors
/// Fails when the manifest cannot be read or parsed, or a key is missing or not a string.
pub fn read(sys: &dyn System) -> anyhow::Result<AppIdentity> {
    let text = sys
        .read_to_string(MANIFEST)
        .with_context(|| format!("cannot read {MANIFEST}"))?;
    let table: toml::Table = text
        .parse()
        .with_context(|| format!("{MANIFEST} is not valid TOML"))?;
    Ok(AppIdentity {
        identifier: packager_string(&table, "identifier")?,
        product_name: packager_string(&table, "productName")?,
        publisher: packager_string(&table, "publisher")?,
    })
}

/// The string at `package.metadata.packager.<key>`.
fn packager_string(table: &toml::Table, key: &str) -> anyhow::Result<String> {
    ["package", "metadata", "packager"]
        .iter()
        .try_fold(table, |current, part| {
            current.get(*part).and_then(toml::Value::as_table)
        })
        .and_then(|packager| packager.get(key))
        .and_then(toml::Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| {
            anyhow!("`package.metadata.packager.{key}` is missing or not a string in {MANIFEST}")
        })
}
