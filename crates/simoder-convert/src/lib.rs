#![forbid(unsafe_code)]
#![deny(missing_docs)]

//! Host-only inspection of legacy SimCity (2013) `.package` mods for conversion to Simoder mods.
//!
//! [`inspect`] compares every resource of every mod package against the same TGI in a local
//! vanilla reference (the user's own retail packages, read in place) and classifies it:
//!
//! | [`ResourceClass`] | Meaning | Conversion target |
//! | :--- | :--- | :--- |
//! | `FloatDelta` | PROP whose only differences are existing scalar floats | Schema 2 `simoder.authoring` float patches |
//! | `PropDelta` | PROP with other changed, added or removed properties | Schema 3 `replace` |
//! | `Replaced` | Non-PROP (or unparseable PROP) resource that differs from vanilla | Schema 3 `replace` |
//! | `New` | TGI absent from the vanilla reference | Schema 3 `add` |
//! | `Identical` / `Equivalent` | Same bytes, or same properties in another encoding | Dropped: never re-export unchanged game data |
//! | `Refused` | Cannot be represented safely (see [`RefusalReason`]) | Not exported |
//!
//! It also reports TGIs that more than one mod touches, in legacy alphabetical load order.
//!
//! The report carries TGIs, property hashes, scalar values and SHA-256 digests only: never
//! resource payloads. Nothing is written next to the inputs.

pub mod classify;
pub mod inspect;
pub mod source;

pub use classify::{PropertyChange, ResourceClass, classify_resource};
pub use inspect::{Conflict, ConversionTarget, InspectReport, ModReport, ResourceReport, inspect};
pub use source::{
    PackageSource, RefusalReason, SourceError, VanillaIndex, collect_packages, keep_newest_versions,
};

/// DBPF type ID of binary property lists (`PROP`).
pub const PROP_TYPE_ID: u32 = 0x00B1_B104;

/// DBPF group of the package-info header PROP.
///
/// Simoder's in-memory resource bridge refuses this TGI, and retail treats its presence as a
/// signature requirement, so a converter must never emit it.
pub const PACKAGE_INFO_GROUP_ID: u32 = 0x4040_4000;
