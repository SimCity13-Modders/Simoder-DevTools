//! Writing reports without touching a SimCity installation.
//!
//! The report path is resolved before writing: its parent directory is canonicalized, so
//! symlinks, junctions and `..` segments are followed to the real location, and an existing target
//! is resolved too. Any location inside an install (a directory holding `SimCity.exe` or
//! `SimCity/SimCity.exe`) is refused. The bytes go to a new temporary file in the same directory,
//! created exclusively under a random name so it can never be a pre-existing link, which is then
//! renamed over the target. A rename replaces the directory entry itself, so a symlink or hardlink
//! at the target path is replaced, never written through.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Why a report could not be written.
#[derive(Debug, thiserror::Error)]
pub enum OutputError {
    /// The resolved target lies inside a SimCity installation.
    #[error("refusing to write into a SimCity installation: {0}")]
    InsideGameInstall(PathBuf),
    /// The path has no file name.
    #[error("not a file path: {0}")]
    NotAFile(PathBuf),
    /// The parent directory cannot be resolved, or writing failed.
    #[error("cannot write {path}: {source}")]
    Io {
        /// The path being written.
        path: PathBuf,
        /// Underlying error.
        source: io::Error,
    },
}

/// Whether `path` resolves to a location inside a SimCity installation.
///
/// Both the canonical parent directory and, when it exists, the canonical target are checked
/// for an ancestor holding `SimCity.exe` or `SimCity/SimCity.exe`.
///
/// # Errors
///
/// Returns [`OutputError::NotAFile`] when `path` has no file name, and [`OutputError::Io`] when
/// its parent directory cannot be resolved.
pub fn is_inside_game_install(path: &Path) -> Result<bool, OutputError> {
    let (parent, _) = resolve(path)?;
    if has_install_ancestor(&parent) {
        return Ok(true);
    }
    // An existing target may itself be a link into an install.
    Ok(fs::canonicalize(path)
        .ok()
        .and_then(|target| target.parent().map(has_install_ancestor))
        .unwrap_or(false))
}

/// Write `bytes` to `path` unless it resolves into a SimCity installation.
///
/// # Errors
///
/// Returns [`OutputError::InsideGameInstall`] for a target inside an install, and the errors of
/// [`is_inside_game_install`] or [`OutputError::Io`] when writing fails. On failure the
/// temporary file is removed and the target is unchanged.
pub fn write_report_file(path: &Path, bytes: &[u8]) -> Result<(), OutputError> {
    if is_inside_game_install(path)? {
        return Err(OutputError::InsideGameInstall(path.to_path_buf()));
    }
    let (parent, name) = resolve(path)?;
    let io_err = |source| OutputError::Io {
        path: path.to_path_buf(),
        source,
    };
    // Created with create-new semantics under a random name: never an existing file or link.
    let mut temp = tempfile::Builder::new()
        .prefix(".simoder-report-")
        .suffix(".tmp")
        .tempfile_in(&parent)
        .map_err(io_err)?;
    temp.write_all(bytes).map_err(io_err)?;
    temp.as_file().sync_all().map_err(io_err)?;
    temp.persist(parent.join(name))
        .map_err(|e| io_err(e.error))?;
    Ok(())
}

/// Canonical parent directory and file name of `path`.
///
/// Returns the resolved parent and the file name.
fn resolve(path: &Path) -> Result<(PathBuf, std::ffi::OsString), OutputError> {
    let name = path
        .file_name()
        .ok_or_else(|| OutputError::NotAFile(path.to_path_buf()))?
        .to_owned();
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let parent = fs::canonicalize(parent).map_err(|source| OutputError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok((parent, name))
}

/// Whether `dir` or one of its ancestors holds a SimCity executable.
///
/// Returns true inside an installation.
fn has_install_ancestor(dir: &Path) -> bool {
    dir.ancestors()
        .any(|d| d.join("SimCity.exe").is_file() || d.join("SimCity").join("SimCity.exe").is_file())
}
