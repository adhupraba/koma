//! The app identity, read from the `[package.metadata.packager]` section of this crate's manifest (ADR-0034).

use anyhow::{Context, anyhow};

/// Who the app is: the values every package format and the app itself show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// Reverse-DNS app ID (Flatpak ID, macOS bundle ID, Windows `AppUserModelID`).
    pub app_id: String,
    /// The name people see.
    pub product_name: String,
    /// The publisher shown by installers and the OS.
    pub publisher: String,
    /// The version of this build.
    pub version: String,
}

/// Reads the identity from a manifest's `[package.metadata.packager]` section, with `version` for this build.
///
/// # Errors
/// Fails when the manifest is not TOML or a key is missing or not a string; the message names the key.
pub fn parse(manifest: &str, version: &str) -> anyhow::Result<Identity> {
    let table: toml::Table = manifest.parse().context("the manifest is not valid TOML")?;
    Ok(Identity {
        app_id: string_at(&table, "identifier")?,
        product_name: string_at(&table, "productName")?,
        publisher: string_at(&table, "publisher")?,
        version: version.to_string(),
    })
}

/// The string at `package.metadata.packager.<key>`.
fn string_at(table: &toml::Table, key: &str) -> anyhow::Result<String> {
    ["package", "metadata", "packager"]
        .iter()
        .try_fold(table, |current, part| {
            current.get(*part).and_then(toml::Value::as_table)
        })
        .and_then(|packager| packager.get(key))
        .and_then(toml::Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| anyhow!("`package.metadata.packager.{key}` is missing or not a string"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
[package.metadata.packager]
identifier = "io.example.app"
productName = "Example"
publisher = "Example people"
"#;

    #[test]
    fn parse_reads_packager_metadata() {
        assert_eq!(
            parse(GOOD, "1.2.3").unwrap(),
            Identity {
                app_id: "io.example.app".into(),
                product_name: "Example".into(),
                publisher: "Example people".into(),
                version: "1.2.3".into(),
            }
        );
    }

    #[test]
    fn parse_names_missing_identifier() {
        let manifest = GOOD.replace("identifier = \"io.example.app\"\n", "");
        let error = format!("{:#}", parse(&manifest, "1.2.3").unwrap_err());
        assert!(
            error.contains("package.metadata.packager.identifier"),
            "{error}"
        );
    }

    #[test]
    fn parse_names_missing_product_name() {
        let manifest = GOOD.replace("productName = \"Example\"\n", "");
        let error = format!("{:#}", parse(&manifest, "1.2.3").unwrap_err());
        assert!(
            error.contains("package.metadata.packager.productName"),
            "{error}"
        );
    }

    #[test]
    fn parse_names_missing_section() {
        let error = format!(
            "{:#}",
            parse("[package]\nname = \"x\"\n", "1.2.3").unwrap_err()
        );
        assert!(
            error.contains("package.metadata.packager.identifier"),
            "{error}"
        );
    }

    #[test]
    fn parse_rejects_non_string_value() {
        let manifest = GOOD.replace("\"Example people\"", "3");
        let error = format!("{:#}", parse(&manifest, "1.2.3").unwrap_err());
        assert!(
            error.contains("package.metadata.packager.publisher"),
            "{error}"
        );
    }

    #[test]
    fn parse_rejects_invalid_toml() {
        assert!(parse("[package", "1.2.3").is_err());
    }

    #[test]
    fn embedded_manifest_has_the_fixed_identity() {
        let identity = parse(include_str!("../Cargo.toml"), "0.1.0").unwrap();
        assert_eq!(identity.app_id, "io.github.adhupraba.koma");
        assert_eq!(identity.product_name, "Koma");
        assert_eq!(identity.publisher, "Koma contributors");
    }
}
