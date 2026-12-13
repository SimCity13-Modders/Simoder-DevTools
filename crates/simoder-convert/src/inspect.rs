//! Whole-collection inspection: per-mod classification and cross-mod conflicts.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::Path;

use dbpf::{IndexEntry, MemoryPackage, MemoryParseLimits, MemoryReadError, ResourceId};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::classify::{ResourceClass, classify_resource};
use crate::source::{PackageSource, RefusalReason, VanillaIndex};
use crate::{PACKAGE_INFO_GROUP_ID, PROP_TYPE_ID};

/// What a mod package would convert into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversionTarget {
    /// Only scalar float changes: one Schema 2 `simoder.authoring` mod, no binary payloads.
    AuthoringPatches,
    /// No float-only PROPs: one Schema 3 `simoder.raw-resources` mod.
    RawResources,
    /// Both kinds: Schema 2 patches plus Schema 3 resources.
    Split,
    /// Every resource equals vanilla: nothing to export.
    NoChanges,
    /// At least one resource, or the package itself, cannot be converted.
    Refused,
}

impl ConversionTarget {
    /// Short machine name, matching the serialized form.
    pub fn name(self) -> &'static str {
        match self {
            Self::AuthoringPatches => "authoring_patches",
            Self::RawResources => "raw_resources",
            Self::Split => "split",
            Self::NoChanges => "no_changes",
            Self::Refused => "refused",
        }
    }
}

/// One resource of one mod.
#[derive(Debug, Clone, Serialize)]
pub struct ResourceReport {
    /// `TYPE:GROUP:INSTANCE` in uppercase hex.
    pub tgi: String,
    /// Decompressed payload size in bytes.
    pub size: usize,
    /// Lowercase SHA-256 of the decompressed payload.
    pub sha256: String,
    /// Classification; absent when refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<ResourceClass>,
    /// Refusal, when the resource cannot be converted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<RefusalReason>,
    /// Number of vanilla packages that carry this TGI.
    pub vanilla_copies: usize,
    /// Set when vanilla copies differ from each other; the first copy was used as the reference.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub vanilla_copies_differ: bool,
    /// Vanilla package used as the reference, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vanilla_package: Option<String>,
    /// Later index entries with this TGI in the same package. Retail SimCity uses the first
    /// index entry, so these copies are ignored here as the game ignores them.
    #[serde(skip_serializing_if = "is_zero")]
    pub shadowed_copies: usize,
    /// Set when a shadowed copy differs from the first entry. Worth a manual look: some
    /// packages reuse one TGI for distinct content, and the game only ever loads the first.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shadowed_copies_differ: bool,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// One mod package.
#[derive(Debug, Clone, Serialize)]
pub struct ModReport {
    /// 1-based position in legacy alphabetical load order.
    pub load_order: usize,
    /// Package file name.
    pub name: String,
    /// Overall target.
    pub target: ConversionTarget,
    /// Package-level refusal (unreadable package), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<RefusalReason>,
    /// Count of resources per class name, plus `refused`.
    pub counts: BTreeMap<String, usize>,
    /// Every resource, in index order.
    pub resources: Vec<ResourceReport>,
}

/// A TGI that more than one mod changes.
#[derive(Debug, Clone, Serialize)]
pub struct Conflict {
    /// `TYPE:GROUP:INSTANCE`.
    pub tgi: String,
    /// Mod names in legacy load order. Which one the game keeps is not yet verified.
    pub mods: Vec<String>,
    /// Whether all those mods carry the same bytes for this TGI.
    pub same_bytes: bool,
}

/// Size limits for untrusted mod packages.
///
/// Package indexes declare their own decoded sizes, so a forged or oversized package could
/// otherwise make the reader allocate without bound. Anything over a limit is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadLimits {
    /// Largest `.package` file read, in bytes on disk.
    pub max_package_bytes: u64,
    /// Most index entries one package may declare.
    pub max_entries: u32,
    /// Largest decoded size one resource may declare.
    pub max_resource_bytes: usize,
    /// Largest sum of declared decoded sizes over one package.
    pub max_package_decoded_bytes: u64,
}

impl Default for ReadLimits {
    /// Limits far above any known SimCity mod, well below exhausting memory: 1 GiB per package
    /// file, 1 Mi index entries, 256 MiB per resource and 4 GiB decoded per package.
    fn default() -> Self {
        Self {
            max_package_bytes: 1 << 30,
            max_entries: 1 << 20,
            max_resource_bytes: 256 << 20,
            max_package_decoded_bytes: 4 << 30,
        }
    }
}

/// Result of [`inspect()`].
#[derive(Debug, Clone, Serialize)]
pub struct InspectReport {
    /// Report schema version.
    pub report_version: u32,
    /// Vanilla packages indexed.
    pub vanilla_packages: usize,
    /// File names of the vanilla packages used as the reference, in lookup order. The
    /// comparison is only meaningful when these are unmodified retail packages.
    pub vanilla_package_names: Vec<String>,
    /// Distinct vanilla TGIs.
    pub vanilla_resources: usize,
    /// Mods in legacy load order.
    pub mods: Vec<ModReport>,
    /// Cross-mod conflicts, sorted by TGI.
    pub conflicts: Vec<Conflict>,
    /// Number of mods per target.
    pub totals: BTreeMap<String, usize>,
}

/// Inspect `mods` (in the order given) against `vanilla` with default [`ReadLimits`].
///
/// Returns the full report.
pub fn inspect(vanilla: &VanillaIndex, mods: &[PackageSource]) -> InspectReport {
    inspect_with_limits(vanilla, mods, &ReadLimits::default())
}

/// Inspect `mods` against `vanilla`, refusing anything over `limits`.
///
/// Returns the full report.
pub fn inspect_with_limits(
    vanilla: &VanillaIndex,
    mods: &[PackageSource],
    limits: &ReadLimits,
) -> InspectReport {
    let mut reports = Vec::with_capacity(mods.len());
    // TGI -> (mod index, sha256) for every non-dropped, non-refused resource.
    let mut touched: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();

    for (index, source) in mods.iter().enumerate() {
        let report = inspect_mod(vanilla, source, index + 1, limits);
        for resource in &report.resources {
            if resource.class.as_ref().is_some_and(|c| !c.is_dropped()) {
                touched
                    .entry(resource.tgi.clone())
                    .or_default()
                    .push((index, resource.sha256.clone()));
            }
        }
        reports.push(report);
    }

    let conflicts = touched
        .into_iter()
        .filter(|(_, hits)| hits.len() > 1)
        .map(|(tgi, hits)| Conflict {
            tgi,
            same_bytes: hits.windows(2).all(|w| w[0].1 == w[1].1),
            mods: hits.iter().map(|(i, _)| mods[*i].name.clone()).collect(),
        })
        .collect();

    let mut totals = BTreeMap::new();
    for report in &reports {
        *totals.entry(report.target.name().to_owned()).or_insert(0) += 1;
    }

    InspectReport {
        report_version: 2,
        vanilla_packages: vanilla.package_count(),
        vanilla_package_names: vanilla.package_names(),
        vanilla_resources: vanilla.resource_count(),
        mods: reports,
        conflicts,
        totals,
    }
}

/// Inspect one mod package, reading it within `limits`.
///
/// Returns the mod's report; a package over a limit is refused as a whole.
fn inspect_mod(
    vanilla: &VanillaIndex,
    source: &PackageSource,
    load_order: usize,
    limits: &ReadLimits,
) -> ModReport {
    let refuse_package = |detail: String| ModReport {
        load_order,
        name: source.name.clone(),
        target: ConversionTarget::Refused,
        refused: Some(RefusalReason::UnreadablePackage { detail }),
        counts: BTreeMap::new(),
        resources: Vec::new(),
    };
    let bytes = match read_package_file(&source.path, limits.max_package_bytes) {
        Ok(b) => b,
        Err(detail) => return refuse_package(detail),
    };
    let package = match MemoryPackage::parse_with_limits(
        &bytes,
        MemoryParseLimits {
            max_input_bytes: bytes.len(),
            max_entries: limits.max_entries,
        },
    ) {
        Ok(p) => p,
        Err(e) => return refuse_package(e.to_string()),
    };
    let declared: u64 = package
        .entries()
        .iter()
        .map(|e| u64::from(e.decompressed_size))
        .sum();
    if declared > limits.max_package_decoded_bytes {
        return refuse_package(format!(
            "declares {declared} decoded bytes in total, limit is {}",
            limits.max_package_decoded_bytes
        ));
    }

    let entries = package.entries();
    let mut copies_of: HashMap<ResourceId, Vec<usize>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        copies_of.entry(entry.id).or_default().push(index);
    }
    // Payloads are decoded one at a time; duplicated TGIs keep only a digest per copy.
    let digest = |entry: &IndexEntry| {
        package
            .read(entry, limits.max_resource_bytes)
            .ok()
            .map(|b| Sha256::digest(&b))
    };

    let mut resources = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        // Retail SimCity uses the first index entry for a TGI (verified in game, see
        // docs/package-conversion.md); later copies are shadowed and only counted.
        let copies = &copies_of[&entry.id];
        if copies[0] != index {
            continue;
        }
        let read = package.read(entry, limits.max_resource_bytes);
        let mut report = resource_report(&package, vanilla, entry, &read, limits);
        let shadowed = &copies[1..];
        if !shadowed.is_empty() {
            let first = digest(entry);
            report.shadowed_copies = shadowed.len();
            report.shadowed_copies_differ = shadowed.iter().any(|&i| {
                let other = digest(&entries[i]);
                first.is_none() || other.is_none() || first != other
            });
        }
        resources.push(report);
    }

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for resource in &resources {
        let key = match &resource.class {
            Some(class) => class.name(),
            None => "refused",
        };
        *counts.entry(key.to_owned()).or_insert(0) += 1;
    }

    ModReport {
        load_order,
        name: source.name.clone(),
        target: target_for(&resources),
        refused: None,
        counts,
        resources,
    }
}

/// Reads a package file of at most `max_bytes`.
///
/// The file is opened once; the size is checked on that handle and the read itself is bounded,
/// so a file that grows or is swapped after the check still cannot exceed the limit.
///
/// Returns the file bytes, or a refusal detail.
fn read_package_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    read_bounded(file, len, max_bytes)
}

/// Reads at most `max_bytes` from `reader`, refusing anything longer.
///
/// `declared_len` is the size reported for the source before reading; it is only used to refuse
/// early and to size the buffer. The bound is enforced on the bytes actually read.
fn read_bounded(reader: impl Read, declared_len: u64, max_bytes: u64) -> Result<Vec<u8>, String> {
    let too_large = |len: u64| format!("file is {len} bytes, limit is {max_bytes}");
    if declared_len > max_bytes {
        return Err(too_large(declared_len));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(declared_len).unwrap_or(0));
    reader
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_large(bytes.len() as u64));
    }
    Ok(bytes)
}

/// A stored payload of only zero bytes that carries no content.
///
/// Four zero bytes is a well-formed empty property list (entry count 0) and real game data, so
/// an all-zero payload counts as blank only when it fails to decode or is longer than that.
fn is_blank(package: &MemoryPackage<'_>, entry: &IndexEntry, undecodable: bool) -> bool {
    package.read_raw(entry).is_ok_and(|raw| {
        !raw.is_empty() && raw.iter().all(|&b| b == 0) && (undecodable || raw.len() > 4)
    })
}

impl ResourceReport {
    /// An empty report for one TGI, filled in by the caller.
    ///
    /// Returns a report with no class, no refusal and zero counts.
    fn new(tgi: String) -> Self {
        Self {
            tgi,
            size: 0,
            sha256: String::new(),
            class: None,
            refused: None,
            vanilla_copies: 0,
            vanilla_copies_differ: false,
            vanilla_package: None,
            shadowed_copies: 0,
            shadowed_copies_differ: false,
        }
    }
}

fn refused(tgi: String, size: usize, sha256: String, reason: RefusalReason) -> ResourceReport {
    ResourceReport {
        size,
        sha256,
        refused: Some(reason),
        ..ResourceReport::new(tgi)
    }
}

/// Classifies the first index entry of one TGI in a mod package.
///
/// Returns the resource report; shadowed-copy fields are left at their defaults.
fn resource_report(
    package: &MemoryPackage<'_>,
    vanilla: &VanillaIndex,
    entry: &IndexEntry,
    read: &Result<Vec<u8>, MemoryReadError>,
    limits: &ReadLimits,
) -> ResourceReport {
    let id = entry.id;
    let tgi = id.to_string();
    if let Err(MemoryReadError::LimitExceeded {
        declared, limit, ..
    }) = read
    {
        return refused(
            tgi,
            0,
            String::new(),
            RefusalReason::ResourceTooLarge {
                declared: *declared,
                limit: *limit,
            },
        );
    }
    if is_blank(package, entry, read.is_err()) {
        return ResourceReport {
            size: entry.decompressed_size as usize,
            class: Some(ResourceClass::Blank {
                stored_len: entry.stored_len(),
                declared_len: entry.decompressed_size,
            }),
            ..ResourceReport::new(tgi)
        };
    }
    let bytes = match read {
        Ok(b) => b,
        Err(e) => {
            return refused(
                tgi,
                0,
                String::new(),
                RefusalReason::UnreadableResource {
                    detail: e.to_string(),
                },
            );
        }
    };
    let sha256 = hex::encode(Sha256::digest(bytes));
    if id.type_id == PROP_TYPE_ID && id.group == PACKAGE_INFO_GROUP_ID {
        return refused(tgi, bytes.len(), sha256, RefusalReason::PackageInfoHeader);
    }
    let vanilla_copies = match vanilla.read_all(id, limits.max_resource_bytes) {
        Ok(c) => c,
        Err(e) => {
            return refused(
                tgi,
                bytes.len(),
                sha256,
                RefusalReason::UnreadableResource {
                    detail: format!("vanilla copy: {e}"),
                },
            );
        }
    };
    let reference = vanilla_copies.first();
    ResourceReport {
        size: bytes.len(),
        sha256,
        class: Some(classify_resource(
            id.type_id,
            bytes,
            reference.map(|(_, b)| b.as_slice()),
        )),
        vanilla_copies: vanilla_copies.len(),
        vanilla_copies_differ: vanilla_copies.windows(2).any(|w| w[0].1 != w[1].1),
        vanilla_package: reference.map(|(name, _)| (*name).to_owned()),
        ..ResourceReport::new(tgi)
    }
}

fn target_for(resources: &[ResourceReport]) -> ConversionTarget {
    if resources.iter().any(|r| r.refused.is_some()) {
        return ConversionTarget::Refused;
    }
    let mut floats = false;
    let mut raw = false;
    for class in resources.iter().filter_map(|r| r.class.as_ref()) {
        match class {
            c if c.is_dropped() => {}
            ResourceClass::FloatDelta { .. } => floats = true,
            _ => raw = true,
        }
    }
    match (floats, raw) {
        (false, false) => ConversionTarget::NoChanges,
        (true, false) => ConversionTarget::AuthoringPatches,
        (false, true) => ConversionTarget::RawResources,
        (true, true) => ConversionTarget::Split,
    }
}

#[cfg(test)]
mod tests {
    use super::read_bounded;

    #[test]
    fn bounded_read_refuses_a_source_that_grew_after_the_size_check() {
        // The size check saw 8 bytes; the source now yields 64.
        let grown = [7u8; 64];
        assert!(read_bounded(&grown[..], 8, 16).is_err());
    }

    #[test]
    fn bounded_read_accepts_exactly_the_limit() {
        let data = [1u8; 16];
        assert_eq!(read_bounded(&data[..], 16, 16).unwrap(), data);
    }

    #[test]
    fn bounded_read_refuses_early_on_the_declared_size() {
        assert!(read_bounded(&[][..], 17, 16).is_err());
    }
}
