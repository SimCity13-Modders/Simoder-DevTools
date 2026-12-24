#![forbid(unsafe_code)]

//! `region_validate` tool implementation: the single validator on a host-side mod path.

use std::fs;
use std::path::Path;

use serde_json::Value;

/// Maximum accepted mod path length in bytes.
pub const MAX_PATH_BYTES: usize = 4096;

/// Readable `region_validate` path/transport error (never a validator finding).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegionValidateError {
    /// The `path` argument was empty, too long or contained a NUL byte.
    InvalidPath(String),
    /// The path does not exist or cannot be inspected.
    Unreadable(String),
    /// The path exists but is not a directory.
    NotADirectory(String),
    /// The path itself is a symlink/reparse point; the validator refuses those and so does the tool.
    Symlink(String),
    /// The validator report could not be serialized to JSON.
    Serialization(String),
}

impl std::fmt::Display for RegionValidateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPath(message)
            | Self::Unreadable(message)
            | Self::NotADirectory(message)
            | Self::Symlink(message)
            | Self::Serialization(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for RegionValidateError {}

/// Successful validation outcome: the inspect report JSON plus its pass/fail flag.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionValidateOutcome {
    /// `simoder.convert.schema4-inspect.v1` report fields (same as `simoder-convert inspect --json`)
    /// with a top-level `valid` boolean appended.
    pub json: Value,
    /// `true` when the mod has no mod-level error and every region is valid.
    pub valid: bool,
}

impl RegionValidateOutcome {
    /// Return the report JSON (same contract as the CLI report plus `valid`).
    pub fn to_json(&self) -> Value {
        self.json.clone()
    }
}

/// Validate one Schema 4 mod directory with the shared validator.
///
/// Path checks happen before reading: the path must be non-empty, at most [`MAX_PATH_BYTES`]
/// bytes, free of NUL, and an existing directory that is not itself a symlink/reparse point.
/// The mod tree is read-only; nothing is written and no process is started. Validator findings
/// (rejected regions, mod-level errors) are returned as a successful [`RegionValidateOutcome`]
/// with `valid = false`; this function only errors for unreadable/invalid paths.
pub fn validate_region_mod(path: &Path) -> Result<RegionValidateOutcome, RegionValidateError> {
    let raw = path.to_string_lossy();
    if raw.is_empty() {
        return Err(RegionValidateError::InvalidPath(
            "path must not be empty".to_string(),
        ));
    }
    if raw.len() > MAX_PATH_BYTES {
        return Err(RegionValidateError::InvalidPath(format!(
            "path is longer than {MAX_PATH_BYTES} bytes"
        )));
    }
    if path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(RegionValidateError::InvalidPath(
            "path must not contain a NUL byte".to_string(),
        ));
    }
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        RegionValidateError::Unreadable(format!("cannot inspect '{}': {error}", path.display()))
    })?;
    if metadata.file_type().is_symlink() {
        return Err(RegionValidateError::Symlink(format!(
            "'{}' is a symlink/reparse point; pass the real mod directory",
            path.display()
        )));
    }
    if !metadata.is_dir() {
        return Err(RegionValidateError::NotADirectory(format!(
            "'{}' is not a directory; pass the Schema 4 mod directory containing mod.toml",
            path.display()
        )));
    }
    // Same report mapping the CLI writes for `simoder-convert inspect --json`; the validator reads
    // the mod tree through `simoder_mods::schema4::load_region_mod` (single rule source).
    let report = simoder_convert::inspect_schema4_mods(&[path.to_path_buf()]);
    let valid = report.is_valid();
    let mut json = serde_json::to_value(&report)
        .map_err(|error| RegionValidateError::Serialization(error.to_string()))?;
    if let Some(object) = json.as_object_mut() {
        object.insert("valid".to_string(), Value::Bool(valid));
    }
    Ok(RegionValidateOutcome { json, valid })
}
