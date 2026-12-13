//! Package discovery and the vanilla TGI index.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use dbpf::{IndexEntry, MemoryReadError, Package, ResourceId};
use serde::Serialize;
use walkdir::WalkDir;

/// Errors that stop an inspection run entirely.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    /// An input path does not exist.
    #[error("input path does not exist: {0}")]
    MissingInput(PathBuf),
    /// A directory walk failed.
    #[error("cannot list {path}: {source}")]
    Walk {
        /// Directory being walked.
        path: PathBuf,
        /// Underlying error.
        source: walkdir::Error,
    },
    /// A vanilla reference package could not be opened or parsed.
    #[error("cannot open vanilla package {path}: {source}")]
    Vanilla {
        /// Package path.
        path: PathBuf,
        /// Underlying error.
        source: dbpf::Error,
    },
    /// No vanilla packages were found.
    #[error("no vanilla .package files found in the given --vanilla inputs")]
    EmptyVanilla,
}

/// Why a resource or a whole mod package cannot be converted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum RefusalReason {
    /// The package could not be opened or its index parsed.
    UnreadablePackage {
        /// Error text.
        detail: String,
    },
    /// A resource payload could not be read or decompressed.
    UnreadableResource {
        /// Error text.
        detail: String,
    },
    /// The mod carries the package-info header TGI, which Simoder refuses to register.
    PackageInfoHeader,
    /// A resource declares a decoded size over [`crate::ReadLimits::max_resource_bytes`].
    ResourceTooLarge {
        /// Decoded size declared by the package index.
        declared: u32,
        /// The limit in force.
        limit: usize,
    },
}

/// One `.package` file selected as an inspection input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackageSource {
    /// Path as found on disk.
    pub path: PathBuf,
    /// File name used for ordering and display.
    pub name: String,
}

/// Collect `.package` files from files and directories (recursively), in legacy load order.
///
/// Legacy mods load in alphabetical file-name order, so the result is sorted by lowercase file
/// name, then by full path to keep the order total.
pub fn collect_packages(inputs: &[PathBuf]) -> Result<Vec<PackageSource>, SourceError> {
    let mut out = Vec::new();
    for input in inputs {
        if !input.exists() {
            return Err(SourceError::MissingInput(input.clone()));
        }
        if input.is_file() {
            push_if_package(&mut out, input);
            continue;
        }
        for entry in WalkDir::new(input).follow_links(false) {
            let entry = entry.map_err(|source| SourceError::Walk {
                path: input.clone(),
                source,
            })?;
            if entry.file_type().is_file() {
                push_if_package(&mut out, entry.path());
            }
        }
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    out.dedup_by(|a, b| a.path == b.path);
    Ok(out)
}

fn push_if_package(out: &mut Vec<PackageSource>, path: &Path) {
    let is_package = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("package"));
    if !is_package {
        return;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    out.push(PackageSource {
        path: path.to_path_buf(),
        name,
    });
}

/// Split vanilla packages into the newest version of each versioned family and the rest.
///
/// A retail install keeps older content versions of its script packages side by side, named
/// `<Family>_<version>.package` (for example `SimCity-Scripts_287520926.package`). Only the
/// highest version of each family, per directory, is the current game data, so older ones would
/// make a wrong reference. Packages without a numeric `_<version>` suffix are always kept.
///
/// Returns `(kept, superseded)`, each in the input order.
pub fn keep_newest_versions(
    sources: Vec<PackageSource>,
) -> (Vec<PackageSource>, Vec<PackageSource>) {
    let mut newest: HashMap<(PathBuf, String), u64> = HashMap::new();
    for source in &sources {
        if let Some((family, version)) = versioned_family(source) {
            let best = newest.entry(family).or_insert(version);
            *best = (*best).max(version);
        }
    }
    sources
        .into_iter()
        .partition(|source| match versioned_family(source) {
            Some((family, version)) => newest[&family] == version,
            None => true,
        })
}

/// `((directory, lowercase family), version)` for `<Family>_<digits>.package` names.
fn versioned_family(source: &PackageSource) -> Option<((PathBuf, String), u64)> {
    let stem = Path::new(&source.name).file_stem()?.to_str()?;
    let (family, version) = stem.rsplit_once('_')?;
    if family.is_empty() || version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let dir = source
        .path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    Some(((dir, family.to_lowercase()), version.parse().ok()?))
}

/// Every TGI of the vanilla reference, with the packages that hold it.
///
/// Packages stay memory-mapped read-only; payloads are only read for TGIs a mod also carries.
#[derive(Debug)]
pub struct VanillaIndex {
    packages: Vec<(PackageSource, Package)>,
    by_id: HashMap<ResourceId, Vec<(usize, IndexEntry)>>,
}

impl VanillaIndex {
    /// Open every vanilla package and index its TGIs.
    pub fn open(sources: Vec<PackageSource>) -> Result<Self, SourceError> {
        if sources.is_empty() {
            return Err(SourceError::EmptyVanilla);
        }
        let mut packages = Vec::with_capacity(sources.len());
        let mut by_id: HashMap<ResourceId, Vec<(usize, IndexEntry)>> = HashMap::new();
        for source in sources {
            let package = Package::open(&source.path).map_err(|e| SourceError::Vanilla {
                path: source.path.clone(),
                source: e,
            })?;
            let pkg_index = packages.len();
            for entry in package.entries() {
                by_id
                    .entry(entry.id)
                    .or_default()
                    .push((pkg_index, entry.clone()));
            }
            packages.push((source, package));
        }
        Ok(Self { packages, by_id })
    }

    /// Number of vanilla packages.
    pub fn package_count(&self) -> usize {
        self.packages.len()
    }

    /// Number of distinct vanilla TGIs.
    pub fn resource_count(&self) -> usize {
        self.by_id.len()
    }

    /// File names of the vanilla packages, in lookup order.
    pub fn package_names(&self) -> Vec<String> {
        self.packages.iter().map(|(s, _)| s.name.clone()).collect()
    }

    /// Decompressed payloads of every vanilla copy of `id`, in the order [`collect_packages`] gave.
    ///
    /// Returns the package name with each payload; empty when the TGI is not vanilla.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryReadError::LimitExceeded`] when a copy declares more than
    /// `max_decoded_bytes`, and [`MemoryReadError::Decode`] when a copy cannot be decoded.
    pub fn read_all(
        &self,
        id: ResourceId,
        max_decoded_bytes: usize,
    ) -> Result<Vec<(&str, Vec<u8>)>, MemoryReadError> {
        let Some(hits) = self.by_id.get(&id) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::with_capacity(hits.len());
        for (pkg_index, entry) in hits {
            if u64::from(entry.decompressed_size) > max_decoded_bytes as u64 {
                return Err(MemoryReadError::LimitExceeded {
                    id,
                    declared: entry.decompressed_size,
                    limit: max_decoded_bytes,
                });
            }
            let (source, package) = &self.packages[*pkg_index];
            out.push((source.name.as_str(), package.read(entry)?));
        }
        Ok(out)
    }
}
