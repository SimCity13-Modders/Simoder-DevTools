#![forbid(unsafe_code)]

//! Public migration report/error model and the legacy TGI key.

use super::*;

/// One TGI key of a legacy resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Tgi {
    pub(super) type_id: u32,
    pub(super) group: u32,
    pub(super) instance: u32,
}

impl Tgi {
    pub(super) fn label(self) -> String {
        format!(
            "{:08X}:{:08X}:{:08X}",
            self.type_id, self.group, self.instance
        )
    }
}

/// Why a legacy region mod could not be migrated. Fail-closed: no partial tree is presented as a
/// successful migration.
#[derive(Debug, Error)]
pub enum MigrateError {
    /// Filesystem read/write failure.
    #[error("I/O error at {path}: {source}")]
    Io {
        /// Path that failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The input or output path is not usable for migration.
    #[error("invalid migration input: {0}")]
    InvalidInput(String),
    /// The legacy `region.toon` declaration is unreadable or invalid.
    #[error("cannot read the legacy region declaration: {0}")]
    LegacyDeclaration(String),
    /// A required legacy package entry is missing.
    #[error("required legacy package entry is missing: {0}")]
    MissingEntry(String),
    /// A legacy entry does not have the shape the migration can trust.
    #[error("legacy entry {tgi} is not migratable: {reason}")]
    InvalidEntry {
        /// Offending TGI.
        tgi: String,
        /// What is wrong with it.
        reason: String,
    },
    /// A byte/word round-trip check failed (the emitted file would not reproduce the legacy data).
    #[error("migration round-trip mismatch: {0}")]
    RoundTripMismatch(String),
    /// The emitted tree was rejected by the loader's single validator.
    #[error("migrated tree failed Schema 4 validation: {0}")]
    Validation(String),
    /// The output report could not be written.
    #[error("cannot write migration report: {0}")]
    Report(String),
}

/// One legacy package consumed as migration input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigratedPackage {
    /// Mod-relative package path from the legacy declaration.
    pub path: String,
    /// SHA-256 of the package bytes.
    pub sha256: String,
    /// Number of index entries.
    pub entries: usize,
}

/// One legacy entry mapped to a Schema 4 artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedEntry {
    /// Legacy TGI (`TYPE:GROUP:INSTANCE`).
    pub tgi: String,
    /// Schema 4 role or file it maps to.
    pub role: String,
    /// SHA-256 of the consumed legacy payload.
    pub sha256: String,
    /// Optional extra note (for example `341 tiles verified`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One legacy entry recognized but intentionally not migrated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedEntry {
    /// Legacy TGI (`TYPE:GROUP:INSTANCE`).
    pub tgi: String,
    /// Why it is not part of the editable tree.
    pub reason: String,
}

/// One file written to the output tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigratedFile {
    /// Output-relative path.
    pub path: String,
    /// File size in bytes.
    pub bytes: u64,
    /// SHA-256 of the written bytes.
    pub sha256: String,
}

/// One legacy entry the migrator does not model (grouped by TGI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnmappedTgi {
    /// Legacy TGI (`TYPE:GROUP:INSTANCE`).
    pub tgi: String,
    /// Number of index entries with this TGI.
    pub count: usize,
    /// Sum of their payload bytes.
    pub bytes: u64,
}

/// One migrated city: its identity, legacy F0 anchor and emitted deposit masks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigratedCity {
    /// Schema 4 city name (legacy city box id).
    pub name: String,
    /// City width in meters.
    pub width_meters: u32,
    /// City height in meters.
    pub height_meters: u32,
    /// T3 authored raster class in pixels.
    pub raster_class: u32,
    /// Legacy city environment (`0x…`), from the legacy declaration.
    pub legacy_environment: String,
    /// City uid from the template metadata (save-directory identity); `0` when absent.
    pub city_uid: u32,
    /// Legacy city F0 entry instance (`03E421F0:<environment>:<instance>`).
    pub f0_instance: String,
    /// Authored deposit roles in coal/ore/oil/water order (non-zero masks only).
    pub deposits: Vec<String>,
    /// SHA-256 of the legacy city F0 entry payload (header + words).
    pub city_f0_payload_sha256: String,
    /// SHA-256 of the decoded height words (little-endian bytes).
    pub height_words_sha256: String,
}

/// The emitted locale file: canonical Schema 4 keys → pinned legacy values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigratedLocale {
    /// Locale tag (file stem; `en` for the shipped English table).
    pub tag: String,
    /// Output-relative file path (`locale/en.toml`).
    pub file: String,
    /// Flat canonical key → text map.
    pub keys: BTreeMap<String, String>,
}

/// One legacy locale entry whose `fnv1` hash key could not be mapped to a canonical key.
///
/// The value is preserved verbatim in the report for the author to map; the migrator never guesses
/// a key↔value assignment and never emits such a value into the migrated locale file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleTodo {
    /// Legacy locale key hash (`0x…`) or `(unparsed)`.
    pub hash: String,
    /// Legacy value text, preserved verbatim (empty when the table was unparsable).
    pub value: String,
    /// Why this entry was not emitted and what the author must do.
    pub note: String,
}

/// Complete migration report (text + JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateReport {
    /// Always [`SCHEMA4_MIGRATE_SCHEMA`].
    pub schema: String,
    /// Legacy mod directory as given on the command line.
    pub source_mod: String,
    /// Output tree directory.
    pub output: String,
    /// Schema 4 region name (from the legacy declaration).
    pub region: String,
    /// First Schema 4 city name (legacy city box id; equals `cities[0].name`).
    pub city: String,
    /// First legacy city environment (`0xE11F2425` shipped).
    pub city_environment: String,
    /// Legacy region-group environment (`0x6BEC5DFF` shipped), read from the region state header.
    pub region_environment: String,
    /// Legacy template display name from the template metadata JSON.
    pub template_name: String,
    /// First city uid from the template metadata (save-directory identity).
    pub city_uid: u32,
    /// Region extent in meters (max city extent; equals the city extent for the shipped package).
    pub side_meters: u32,
    /// First city's T3 authored raster class in pixels.
    pub raster_class: u32,
    /// Every migrated city in legacy declaration order.
    pub cities: Vec<MigratedCity>,
    /// Emitted locale file, when at least one pinned legacy key mapped to a canonical key.
    pub locale: Option<MigratedLocale>,
    /// Legacy locale entries whose hash keys are not recoverable (TODO for the author, never guessed).
    pub locale_todos: Vec<LocaleTodo>,
    /// Packages consumed.
    pub packages: Vec<MigratedPackage>,
    /// Legacy entries mapped to artifacts.
    pub mapped: Vec<MappedEntry>,
    /// Legacy entries recognized but not migrated.
    pub skipped: Vec<SkippedEntry>,
    /// Legacy entries not modeled by the migration.
    pub unmapped: Vec<UnmappedTgi>,
    /// Files written to the output tree.
    pub files: Vec<MigratedFile>,
    /// Key round-trip digests (`height_words_sha256`, `terrain_field_sha256`,
    /// `city_f0_payload_sha256`, `f0_instance_set_sha256`, `manifest_sha256`, …).
    pub digests: BTreeMap<String, String>,
    /// Pinned evidence anchors observed in the legacy package.
    pub anchors: Vec<String>,
}
