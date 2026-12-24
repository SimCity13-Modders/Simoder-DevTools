#![forbid(unsafe_code)]
#![deny(missing_docs)]

//! Host-only inspection of legacy SimCity (2013) `.package` mods for conversion to Simoder mods.
//!
//! [`inspect()`] compares every resource of every mod package against the same TGI in a local
//! vanilla reference (the user's own retail packages, read in place) and classifies it:
//!
//! | [`ResourceClass`] | Meaning | Conversion target |
//! | :--- | :--- | :--- |
//! | `FloatDelta` | PROP whose only differences are existing scalar floats | Schema 2 `simoder.authoring` float patches |
//! | `PropDelta` | PROP with other changed, added or removed properties | Schema 3 `replace` |
//! | `Replaced` | Non-PROP (or unparseable PROP) resource that differs from vanilla | Schema 3 `replace` |
//! | `New` | TGI absent from the vanilla reference | Schema 3 `add` |
//! | `Identical` / `Equivalent` | Same bytes, or same properties in another encoding | Dropped: never re-export unchanged game data |
//! | `Blank` | Stored payload is all zero bytes | Dropped: nothing to convert, vanilla stays in effect |
//! | `Refused` | Cannot be represented safely (see [`RefusalReason`]) | Not exported |
//!
//! It also reports TGIs that more than one mod touches, in legacy alphabetical load order.
//!
//! The report carries TGIs, property hashes, scalar values and SHA-256 digests only: never
//! resource payloads. Nothing is written next to the inputs.
//!
//! Mod packages are untrusted: they are read within [`ReadLimits`], and anything over a limit is
//! refused rather than allocated. The vanilla reference must be the user's **unmodified** retail
//! packages; a modified install makes every comparison relative to that modification.

pub mod classify;
pub mod inspect;
pub mod output;
pub mod schema4;
pub mod schema4_migrate;
pub mod source;

pub use classify::{PropertyChange, ResourceClass, classify_resource};
pub use inspect::{
    Conflict, ConversionTarget, InspectReport, ModReport, ReadLimits, ResourceReport, inspect,
    inspect_with_limits,
};
pub use output::{OutputError, is_inside_game_install, write_report_file};
pub use schema4::{
    SCHEMA4_INSPECT_SCHEMA, Schema4CityReport, Schema4DepositReport, Schema4InspectReport,
    Schema4ModReport, Schema4ProfileReport, Schema4RegionReport, Schema4RuleReport,
    format_schema4_report, inspect_schema4_mod, inspect_schema4_mods,
};
pub use schema4_migrate::{
    LocaleTodo, MappedEntry, MigrateError, MigrateReport, MigratedCity, MigratedFile,
    MigratedLocale, MigratedPackage, SCHEMA4_MIGRATE_SCHEMA, SkippedEntry, UnmappedTgi,
    format_migrate_report, migrate_legacy_region_mod,
};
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
