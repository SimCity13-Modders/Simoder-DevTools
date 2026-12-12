//! Whole-collection inspection: per-mod classification and cross-mod conflicts.

use std::collections::{BTreeMap, HashMap};

use dbpf::{Package, ResourceId};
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
    /// Extra byte-identical copies of this TGI in the same package, collapsed into this entry.
    #[serde(skip_serializing_if = "is_zero")]
    pub identical_duplicates: usize,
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

/// Result of [`inspect`].
#[derive(Debug, Clone, Serialize)]
pub struct InspectReport {
    /// Report schema version.
    pub report_version: u32,
    /// Vanilla packages indexed.
    pub vanilla_packages: usize,
    /// Distinct vanilla TGIs.
    pub vanilla_resources: usize,
    /// Mods in legacy load order.
    pub mods: Vec<ModReport>,
    /// Cross-mod conflicts, sorted by TGI.
    pub conflicts: Vec<Conflict>,
    /// Number of mods per target.
    pub totals: BTreeMap<String, usize>,
}

/// Inspect `mods` (in the order given) against `vanilla`.
pub fn inspect(vanilla: &VanillaIndex, mods: &[PackageSource]) -> InspectReport {
    let mut reports = Vec::with_capacity(mods.len());
    // TGI -> (mod index, sha256) for every non-dropped, non-refused resource.
    let mut touched: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();

    for (index, source) in mods.iter().enumerate() {
        let report = inspect_mod(vanilla, source, index + 1);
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
        report_version: 1,
        vanilla_packages: vanilla.package_count(),
        vanilla_resources: vanilla.resource_count(),
        mods: reports,
        conflicts,
        totals,
    }
}

fn inspect_mod(vanilla: &VanillaIndex, source: &PackageSource, load_order: usize) -> ModReport {
    let package = match Package::open(&source.path) {
        Ok(p) => p,
        Err(e) => {
            return ModReport {
                load_order,
                name: source.name.clone(),
                target: ConversionTarget::Refused,
                refused: Some(RefusalReason::UnreadablePackage {
                    detail: e.to_string(),
                }),
                counts: BTreeMap::new(),
                resources: Vec::new(),
            };
        }
    };

    // Read every entry first so duplicate TGIs can be compared by content.
    let reads: Vec<(ResourceId, Result<Vec<u8>, dbpf::Error>)> = package
        .entries()
        .iter()
        .map(|entry| (entry.id, package.read(entry)))
        .collect();
    let mut copies_of: HashMap<ResourceId, Vec<usize>> = HashMap::new();
    for (index, (id, _)) in reads.iter().enumerate() {
        copies_of.entry(*id).or_default().push(index);
    }

    let mut resources = Vec::with_capacity(reads.len());
    for (index, (id, read)) in reads.iter().enumerate() {
        let id = *id;
        let tgi = id.to_string();
        let bytes = match read {
            Ok(b) => b,
            Err(e) => {
                resources.push(refused(
                    tgi,
                    0,
                    String::new(),
                    RefusalReason::UnreadableResource {
                        detail: e.to_string(),
                    },
                ));
                continue;
            }
        };
        let sha256 = hex::encode(Sha256::digest(bytes));
        if id.type_id == PROP_TYPE_ID && id.group == PACKAGE_INFO_GROUP_ID {
            resources.push(refused(
                tgi,
                bytes.len(),
                sha256,
                RefusalReason::PackageInfoHeader,
            ));
            continue;
        }
        // Byte-identical duplicates collapse into the first copy; differing ones are ambiguous.
        let copies = &copies_of[&id];
        let mut identical_duplicates = 0;
        if copies.len() > 1 {
            let all_same = copies
                .iter()
                .all(|&i| reads[i].1.as_ref().is_ok_and(|other| other == bytes));
            if !all_same {
                resources.push(refused(
                    tgi,
                    bytes.len(),
                    sha256,
                    RefusalReason::DuplicateTgi,
                ));
                continue;
            }
            if copies[0] != index {
                continue;
            }
            identical_duplicates = copies.len() - 1;
        }
        let vanilla_copies = match vanilla.read_all(id) {
            Ok(c) => c,
            Err(e) => {
                resources.push(refused(
                    tgi,
                    bytes.len(),
                    sha256,
                    RefusalReason::UnreadableResource {
                        detail: format!("vanilla copy: {e}"),
                    },
                ));
                continue;
            }
        };
        let reference = vanilla_copies.first();
        let class = classify_resource(id.type_id, bytes, reference.map(|(_, b)| b.as_slice()));
        resources.push(ResourceReport {
            tgi,
            size: bytes.len(),
            sha256,
            class: Some(class),
            refused: None,
            vanilla_copies: vanilla_copies.len(),
            vanilla_copies_differ: vanilla_copies.windows(2).any(|w| w[0].1 != w[1].1),
            vanilla_package: reference.map(|(name, _)| (*name).to_owned()),
            identical_duplicates,
        });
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

fn refused(tgi: String, size: usize, sha256: String, reason: RefusalReason) -> ResourceReport {
    ResourceReport {
        tgi,
        size,
        sha256,
        class: None,
        refused: Some(reason),
        vanilla_copies: 0,
        vanilla_copies_differ: false,
        vanilla_package: None,
        identical_duplicates: 0,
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
            ResourceClass::Identical | ResourceClass::Equivalent => {}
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
