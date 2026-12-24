#![forbid(unsafe_code)]

//! Final migration report assembly (step 11): unmapped entries, digests and evidence anchors.

use super::super::*;
use super::assets::MigratedLocalePhase;
use super::terrain::RegionTerrain;
use super::{MigrationPlan, MigrationState};

/// Phase outputs consumed by [`build_report`].
pub(super) struct ReportInputs<'a> {
    /// Resolved legacy inputs (steps 1-4).
    pub(super) plan: &'a MigrationPlan,
    /// Mapped/skipped ledger and consumed TGI set filled by every phase.
    pub(super) state: MigrationState,
    /// Region rasters and rebuilt F0 pyramid (steps 5-5b).
    pub(super) terrain: RegionTerrain,
    /// Migrated cities in declaration order (step 7).
    pub(super) cities: Vec<MigratedCity>,
    /// Locale mapping result (step 6).
    pub(super) locale: MigratedLocalePhase,
    /// Rendered `mod.toml` text (step 9) whose digest is recorded.
    pub(super) mod_toml: &'a str,
    /// Migration output tree directory (the report's `output`).
    pub(super) output_dir: &'a Path,
    /// Files written to the output tree (step 9b).
    pub(super) files: Vec<MigratedFile>,
}

/// Assemble the complete [`MigrateReport`] from the phase outputs.
///
/// Groups every legacy entry not consumed by any phase as `unmapped`, records the key round-trip
/// digests, and lists the evidence anchors observed in the legacy package. Both `mapped` and
/// `skipped` are sorted by TGI for a stable report.
pub(super) fn build_report(inputs: ReportInputs<'_>) -> MigrateReport {
    let ReportInputs {
        plan,
        mut state,
        terrain,
        cities,
        locale,
        mod_toml,
        output_dir,
        files,
    } = inputs;
    let locale_todos = locale.todos;
    let locale = locale.locale;
    let packages = &plan.packages;

    // 11. Report: unmapped entries (everything not consumed, grouped by TGI).
    let mut unmapped: BTreeMap<Tgi, (usize, u64)> = BTreeMap::new();
    for package in packages {
        for (tgi, payload) in &package.entries {
            if state.consumed.contains(tgi) {
                continue;
            }
            let entry = unmapped.entry(*tgi).or_insert((0, 0));
            entry.0 += 1;
            entry.1 += payload.len() as u64;
        }
    }
    let unmapped: Vec<UnmappedTgi> = unmapped
        .into_iter()
        .map(|(tgi, (count, bytes))| UnmappedTgi {
            tgi: tgi.label(),
            count,
            bytes,
        })
        .collect();

    let mut digests = BTreeMap::new();
    if cities.len() == 1 {
        digests.insert(
            "height_words_sha256".to_string(),
            cities[0].height_words_sha256.clone(),
        );
        digests.insert(
            "city_f0_payload_sha256".to_string(),
            cities[0].city_f0_payload_sha256.clone(),
        );
    }
    let field_sha = sha256_hex(
        &terrain
            .field
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    digests.insert("terrain_field_sha256".to_string(), field_sha);
    digests.insert(
        "f0_instance_set_sha256".to_string(),
        sha256_hex(
            terrain
                .pyramid
                .tiles
                .iter()
                .map(|tile| tile.instance)
                .collect::<BTreeSet<_>>()
                .iter()
                .map(|instance| format!("{instance:08X}\n"))
                .collect::<String>()
                .as_bytes(),
        ),
    );
    digests.insert(
        "manifest_sha256".to_string(),
        sha256_hex(mod_toml.as_bytes()),
    );
    let mut anchors = Vec::new();
    anchors.push(format!(
        "template metadata: {} (template '{}', city uids {:?})",
        plan.metadata
            .as_ref()
            .map(|(tgi, _, _)| tgi.label())
            .unwrap_or_default(),
        plan.template_name,
        plan.metadata_uids
    ));
    for city in &cities {
        anchors.push(format!(
            "city '{}': environment {}, uid {}, F0 instance {}, class {} px, deposits {:?}",
            city.name,
            city.legacy_environment,
            city.city_uid,
            city.f0_instance,
            city.raster_class,
            city.deposits
        ));
    }
    anchors.push(format!(
        "region environment: 0x{:08X} (from region state header); region extents {} m",
        plan.region_environment, plan.region_side
    ));
    anchors.push(format!(
        "locale: {} ({} pinned value(s) mapped, {} TODO hash key(s) reported, never guessed)",
        locale
            .as_ref()
            .map(|emitted| emitted.file.as_str())
            .unwrap_or("none emitted"),
        locale.as_ref().map_or(0, |emitted| emitted.keys.len()),
        locale_todos.len()
    ));
    anchors.push(
        "city.egb / region state / ED / control / normal / routes are re-synthesized or authored outside this slice; see skipped/unmapped entries"
            .to_string(),
    );

    state.mapped.sort_by(|a, b| a.tgi.cmp(&b.tgi));
    state.skipped.sort_by(|a, b| a.tgi.cmp(&b.tgi));

    MigrateReport {
        schema: SCHEMA4_MIGRATE_SCHEMA.to_string(),
        source_mod: plan.source_mod.clone(),
        output: output_dir.display().to_string(),
        region: plan.region_name.clone(),
        city: plan.first_city.clone(),
        city_environment: format!("0x{:08X}", plan.first_environment),
        region_environment: format!("0x{:08X}", plan.region_environment),
        template_name: plan.template_name.clone(),
        city_uid: cities[0].city_uid,
        side_meters: plan.region_side,
        raster_class: plan.first_class,
        cities,
        locale,
        locale_todos,
        packages: packages
            .iter()
            .map(|package| MigratedPackage {
                path: package.path.clone(),
                sha256: package.sha256.clone(),
                entries: package.entries.len(),
            })
            .collect(),
        mapped: state.mapped,
        skipped: state.skipped,
        unmapped,
        files,
        digests,
        anchors,
    }
}
