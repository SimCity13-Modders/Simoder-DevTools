#![forbid(unsafe_code)]

//! End-to-end legacy region-mod migration: assemble rasters, rebuild declarations and validate.
//!
//! [`migrate_legacy_region_mod`] is the single public entry point. It runs the cohesive phases in
//! order: [`plan`] resolves the legacy declaration, packages, states and metadata; [`terrain`]
//! rebuilds the region F0/ED pyramids; [`cities`] migrates each city's height, deposit masks and
//! `city.toml`; [`assets`] maps locale, UI images and declarations; [`report`] assembles the
//! machine-readable report. The shared [`MigrationState`] ledger records consumed/skipped legacy
//! entries and the files staged for writing, so the output directory is only written after every
//! legacy extraction and round-trip check passes.

use super::*;

mod assets;
mod cities;
mod plan;
mod report;
mod terrain;

use assets::*;
use cities::*;
use plan::*;
use report::*;
use terrain::*;

/// Staged migration output and the legacy-entry ledger shared by every phase.
struct MigrationState {
    /// SHA-256 of every legacy entry payload, keyed by TGI (the report's `mapped[].sha256`).
    digest_lookup: BTreeMap<Tgi, String>,
    /// Legacy TGIs already mapped to a Schema 4 artifact or intentionally consumed.
    consumed: BTreeSet<Tgi>,
    /// Mapped-entry rows (`mapped` in the report; sorted by TGI before the report is built).
    mapped: Vec<MappedEntry>,
    /// Skipped-entry rows (`skipped` in the report; sorted by TGI before the report is built).
    skipped: Vec<SkippedEntry>,
    /// Output-relative files staged in emission order; written only after every check passes.
    pending_files: Vec<(String, Vec<u8>)>,
}

impl MigrationState {
    /// Build the ledger for `packages`, indexing each legacy payload digest once.
    fn new(packages: &[LegacyPackage]) -> Self {
        let mut digest_lookup: BTreeMap<Tgi, String> = BTreeMap::new();
        for package in packages {
            for (tgi, payload) in &package.entries {
                digest_lookup.insert(*tgi, sha256_hex(payload));
            }
        }
        Self {
            digest_lookup,
            consumed: BTreeSet::new(),
            mapped: Vec::new(),
            skipped: Vec::new(),
            pending_files: Vec::new(),
        }
    }

    /// Mark `tgi` consumed and append its mapped report row with the payload digest.
    fn consume(&mut self, tgi: Tgi, role: &str, note: Option<&str>) {
        let sha256 = self.digest_lookup.get(&tgi).cloned().unwrap_or_default();
        self.consumed.insert(tgi);
        self.mapped.push(MappedEntry {
            tgi: tgi.label(),
            role: role.to_string(),
            sha256,
            note: note.map(str::to_string),
        });
    }
}

/// Migrate one legacy region mod directory into an editable Schema 4 source tree.
///
/// # Errors
///
/// Returns [`MigrateError`] when the legacy declaration cannot be read, a required legacy entry
/// is missing or malformed, a round-trip check fails, or the emitted tree is rejected by the
/// loader's single validator. The output directory is only written after all legacy checks pass.
pub fn migrate_legacy_region_mod(
    mod_dir: &Path,
    out_dir: &Path,
) -> Result<MigrateReport, MigrateError> {
    if !mod_dir.is_dir() {
        return Err(MigrateError::InvalidInput(format!(
            "legacy mod path is not a directory: {}",
            mod_dir.display()
        )));
    }
    prepare_output(out_dir)?;

    // 1-4. Legacy declaration, packages, state entries and template metadata.
    let plan = plan_migration(mod_dir)?;
    let mut state = MigrationState::new(&plan.packages);
    record_plan_mappings(&plan, &mut state);

    // 5-5b. Region F0 height and ED terrain-material pyramids → terrain.png + eco.png.
    let terrain = migrate_region_terrain(&plan, &mut state)?;

    // 6. Locale: pinned legacy hash keys → canonical Schema 4 keys; unknown hashes become TODOs.
    let locale = migrate_locale(&plan, &mut state);

    // 7. Per-city: F0 height, deposit masks, city.toml.
    let cities = migrate_cities(&plan, &mut state)?;

    // 8. UI images from 2F7D0004:0 (template-name hashes); PNG pass-through.
    let image_slots = migrate_ui_images(&plan, &mut state)?;

    // 9. Emitted TOML: mod.toml + region.toml (region extents = max city extents).
    let mod_toml = emit_declarations(&plan, &mut state, &image_slots)?;

    // 9b. Write the prepared tree only after every legacy extraction and round-trip check passed:
    // a failure anywhere above leaves the output directory empty (no partial tree).
    let files = write_pending_files(out_dir, &state.pending_files)?;

    // 10. Validate the emitted tree with the loader's single validator.
    validate_output(out_dir)?;

    // 11. Report: unmapped entries, digests, anchors.
    Ok(build_report(ReportInputs {
        plan: &plan,
        state,
        terrain,
        cities,
        locale,
        mod_toml: &mod_toml,
        output_dir: out_dir,
        files,
    }))
}

/// Write every staged output file after all legacy checks passed.
fn write_pending_files(
    out_dir: &Path,
    pending_files: &[(String, Vec<u8>)],
) -> Result<Vec<MigratedFile>, MigrateError> {
    let mut files: Vec<MigratedFile> = Vec::with_capacity(pending_files.len());
    for (relative, bytes) in pending_files {
        files.push(write_file(out_dir, relative, bytes)?);
    }
    Ok(files)
}

/// Validate the emitted tree with the loader's single validator.
///
/// # Errors
///
/// Returns [`MigrateError::Validation`] listing every top-level and per-region validator error.
fn validate_output(out_dir: &Path) -> Result<(), MigrateError> {
    let inspection = inspect_schema4_mod(out_dir);
    if !inspection.valid {
        let mut reasons: Vec<String> = Vec::new();
        if let Some(error) = &inspection.error {
            reasons.push(format!(
                "[{}] {}: {}",
                error.rule, error.location, error.message
            ));
        }
        for region in &inspection.regions {
            if let Some(error) = &region.error {
                reasons.push(format!(
                    "region '{}': [{}] {}: {}",
                    region.region, error.rule, error.location, error.message
                ));
            }
        }
        return Err(MigrateError::Validation(reasons.join("; ")));
    }
    Ok(())
}
