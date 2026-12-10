// SPDX-License-Identifier: GPL-3.0-or-later
//! Stands in for the crates.io `i18n-config` through `[patch.crates-io]`. It has only the API that
//! `i18n-embed-impl` and `i18n-embed-fl` call at compile time: locate the crate's `i18n.toml` and read it.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use unic_langid::LanguageIdentifier;

#[derive(Debug)]
pub enum I18nConfigError {
    CannotReadCargoManifestDir,
    CannotReadFile(PathBuf, std::io::Error),
    CannotDeserializeToml(PathBuf, toml::de::Error),
}

impl fmt::Display for I18nConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CannotReadCargoManifestDir => {
                write!(f, "Cannot read `CARGO_MANIFEST_DIR` environment variable.")
            }
            Self::CannotReadFile(path, err) => {
                write!(f, "Cannot read file {path:?} because {err}.")
            }
            Self::CannotDeserializeToml(path, err) => {
                write!(f, "Cannot deserialize toml file {path:?} because {err}.")
            }
        }
    }
}

impl std::error::Error for I18nConfigError {}

/// An `i18n.toml` file.
#[derive(Deserialize, Debug, Clone)]
pub struct I18nConfig {
    pub fallback_language: LanguageIdentifier,
    /// The macros only check whether the section is present.
    pub gettext: Option<toml::Table>,
    pub fluent: Option<FluentConfig>,
}

/// The `[fluent]` section of an `i18n.toml` file.
#[derive(Deserialize, Debug, Clone)]
pub struct FluentConfig {
    /// Holds `{language}/{domain}.ftl`.
    pub assets_dir: PathBuf,
    /// Overrides the package name as the domain.
    pub domain: Option<String>,
}

impl I18nConfig {
    pub fn from_file<P: AsRef<Path>>(toml_path: P) -> Result<I18nConfig, I18nConfigError> {
        let path = toml_path.as_ref();
        let text = std::fs::read_to_string(path)
            .map_err(|err| I18nConfigError::CannotReadFile(path.to_path_buf(), err))?;
        toml::from_str(&text)
            .map_err(|err| I18nConfigError::CannotDeserializeToml(path.to_path_buf(), err))
    }
}

pub struct CratePaths {
    /// Where the `Cargo.toml` of the crate being compiled is.
    pub crate_dir: PathBuf,
    pub i18n_config_file: PathBuf,
}

/// The crate being compiled and its `i18n.toml`. Called from a proc macro.
pub fn locate_crate_paths() -> Result<CratePaths, I18nConfigError> {
    let crate_dir = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR")
            .ok_or(I18nConfigError::CannotReadCargoManifestDir)?,
    );
    let i18n_config_file = crate_dir.join("i18n.toml");
    Ok(CratePaths {
        crate_dir,
        i18n_config_file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<I18nConfig, toml::de::Error> {
        toml::from_str(text)
    }

    #[test]
    fn reads_age_config() {
        let config = parse("fallback_language = \"en-US\"\n\n[fluent]\nassets_dir = \"i18n\"\n")
            .expect("age's i18n.toml parses");
        assert_eq!(config.fallback_language.to_string(), "en-US");
        assert!(config.gettext.is_none());
        let fluent = config.fluent.expect("fluent section");
        assert_eq!(fluent.assets_dir, PathBuf::from("i18n"));
        assert_eq!(fluent.domain, None);
    }

    #[test]
    fn keeps_domain_and_ignores_other_keys() {
        let config = parse(
            "fallback_language = \"ko\"\nsubcrates = [\"a\"]\n[gettext]\ntarget_languages = [\"en\"]\n\
             [fluent]\nassets_dir = \"i18n\"\ndomain = \"d\"\n",
        )
        .expect("parses");
        assert!(config.gettext.is_some());
        assert_eq!(config.fluent.and_then(|f| f.domain).as_deref(), Some("d"));
    }

    #[test]
    fn rejects_missing_or_bad_fallback_language() {
        assert!(parse("[fluent]\nassets_dir = \"i18n\"\n").is_err());
        assert!(parse("fallback_language = \"not a tag!\"\n").is_err());
    }

    #[test]
    fn missing_file_is_a_read_error() {
        let err = I18nConfig::from_file("does-not-exist/i18n.toml").expect_err("no file");
        assert!(matches!(err, I18nConfigError::CannotReadFile(..)));
    }
}
