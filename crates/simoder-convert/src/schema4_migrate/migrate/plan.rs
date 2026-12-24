#![forbid(unsafe_code)]

//! Migration planning: read the legacy declaration, packages, state entries and template metadata.

use super::super::*;
use super::MigrationState;

/// One declared legacy city: schema name, environment, extent and authored raster class.
pub(super) struct CityPlan {
    /// Schema 4 city name (the legacy city box id).
    pub(super) name: String,
    /// Legacy city environment group declared in `region.toon`.
    pub(super) environment: u32,
    /// City extent in meters (legacy profile side).
    pub(super) side_meters: u32,
    /// T3 authored raster class in pixels for the city profile.
    pub(super) raster_class: u32,
}

/// Legacy inputs resolved before any output is emitted (migration steps 1-4).
pub(super) struct MigrationPlan {
    /// Legacy mod directory as given (the report's `sourceMod`).
    pub(super) source_mod: String,
    /// Schema 4 region name (the legacy `region.toon` region id).
    pub(super) region_name: String,
    /// Legacy cities in declaration order.
    pub(super) city_plans: Vec<CityPlan>,
    /// Region extent in meters (maximum declared city extent).
    pub(super) region_side: u32,
    /// First city name (the report's legacy single-city `city` field).
    pub(super) first_city: String,
    /// First legacy city environment (the report's `city_environment`).
    pub(super) first_environment: u32,
    /// First city's T3 authored raster class in pixels (the report's `raster_class`).
    pub(super) first_class: u32,
    /// Parsed legacy packages in declaration order.
    pub(super) packages: Vec<LegacyPackage>,
    /// Decoded state entries (city EGBs + region EGB) in package order.
    states: Vec<DecodedState>,
    /// Index into [`Self::states`] per city in declaration order.
    city_state_indices: Vec<usize>,
    /// Index into [`Self::states`] for the regional 128² state entry.
    region_state_index: usize,
    /// Legacy region-group environment read from the region state header.
    pub(super) region_environment: u32,
    /// State entries that could not be decoded, reported as skipped in discovery order.
    pub(super) initial_skipped: Vec<SkippedEntry>,
    /// Template metadata entry, when present: TGI, display name and city uids.
    pub(super) metadata: Option<(Tgi, String, Vec<u32>)>,
    /// Template display name (`metadata` name, or the region id when absent).
    pub(super) template_name: String,
    /// City uids in metadata order (`0` when absent).
    pub(super) metadata_uids: Vec<u32>,
}

impl MigrationPlan {
    /// Decoded state entry for the city at declaration index `index`.
    pub(super) fn city_state(&self, index: usize) -> &DecodedState {
        &self.states[self.city_state_indices[index]]
    }

    /// Decoded regional state entry (`128²` in an environment that belongs to no city).
    pub(super) fn region_state(&self) -> &DecodedState {
        &self.states[self.region_state_index]
    }
}

/// Read and validate the legacy inputs, resolving cities, packages, states and template metadata.
///
/// # Errors
///
/// Returns [`MigrateError`] when the legacy declaration is missing or malformed, declares no
/// cities or `.package` resource, a legacy package cannot be read, or a required city/region state
/// entry is absent.
pub(super) fn plan_migration(mod_dir: &Path) -> Result<MigrationPlan, MigrateError> {
    // 1. Legacy declaration (`region.toon`): region id, resources and one or more cities.
    let document = match load_region_declaration(mod_dir) {
        Ok(Some(document)) => document,
        Ok(None) => {
            return Err(MigrateError::LegacyDeclaration(format!(
                "{} has no region.toon; only legacy region mods are migrated",
                mod_dir.display()
            )));
        }
        Err(error) => return Err(MigrateError::LegacyDeclaration(error.to_string())),
    };
    let declaration = document.declaration();
    let region_name = document.region_id().to_string();
    if declaration.cities().is_empty() {
        return Err(MigrateError::InvalidInput(format!(
            "legacy region '{region_name}' declares no cities"
        )));
    }
    let mut city_plans: Vec<CityPlan> = Vec::with_capacity(declaration.cities().len());
    for city in declaration.cities() {
        let name = city.box_id().to_string();
        let environment_u64 = city.environment();
        let environment = u32::try_from(environment_u64).map_err(|_| {
            MigrateError::InvalidInput(format!(
                "legacy city environment {environment_u64} of '{name}' does not fit u32"
            ))
        })?;
        let profile = city.profile();
        let side_meters = profile.side_meters();
        let raster_class = authored_raster_class_for_profile(&profile);
        city_plans.push(CityPlan {
            name,
            environment,
            side_meters,
            raster_class,
        });
    }
    let region_side = city_plans
        .iter()
        .map(|city| city.side_meters)
        .max()
        .unwrap_or(0);
    let first_city = city_plans[0].name.clone();
    let first_environment = city_plans[0].environment;
    let first_class = city_plans[0].raster_class;
    let package_resources: Vec<String> = declaration
        .resources()
        .iter()
        .filter(|resource| resource.to_ascii_lowercase().ends_with(".package"))
        .cloned()
        .collect();
    if package_resources.is_empty() {
        return Err(MigrateError::LegacyDeclaration(format!(
            "legacy region '{region_name}' declares no .package resource"
        )));
    }

    // 2. Legacy packages.
    let mut packages = Vec::with_capacity(package_resources.len());
    for resource in &package_resources {
        packages.push(read_legacy_package(mod_dir, resource)?);
    }

    // 3. State entries (city EGBs + region EGB) → environments + deposit maps.
    let (states, state_failures) = decode_state_entries(&packages);
    let initial_skipped: Vec<SkippedEntry> = state_failures
        .into_iter()
        .map(|(tgi, reason)| SkippedEntry {
            tgi: tgi.label(),
            reason: format!("state entry is not decodable ({reason}); not migrated"),
        })
        .collect();
    let city_environments: BTreeSet<u32> = city_plans.iter().map(|city| city.environment).collect();
    let mut city_state_indices: Vec<usize> = Vec::with_capacity(city_plans.len());
    for city in &city_plans {
        let state_index = states
            .iter()
            .position(|state| state.environment == city.environment)
            .ok_or_else(|| {
                MigrateError::MissingEntry(format!(
                    "city EGB state {STATE_TYPE:08X}:*:{:08X} (environment) missing for city \
                     '{}'",
                    city.environment, city.name
                ))
            })?;
        city_state_indices.push(state_index);
    }
    // The region state is the regional 128² state in an environment that belongs to no city.
    let region_state_index = states
        .iter()
        .position(|state| {
            !city_environments.contains(&state.environment)
                && state.maps.first().is_some_and(|map| map.side == 128)
        })
        .ok_or_else(|| {
            MigrateError::MissingEntry(format!(
                "region EGB state {STATE_TYPE:08X}:*:* (128² regional state) missing"
            ))
        })?;
    let region_environment = states[region_state_index].environment;

    // 4. Template metadata (display name for UI hashes + per-city uid evidence).
    let metadata = read_metadata(&packages);
    let (template_name, metadata_uids) = match &metadata {
        Some((_, name, uids)) => (name.clone(), uids.clone()),
        None => (region_name.clone(), Vec::new()),
    };

    Ok(MigrationPlan {
        source_mod: mod_dir.display().to_string(),
        region_name,
        city_plans,
        region_side,
        first_city,
        first_environment,
        first_class,
        packages,
        states,
        city_state_indices,
        region_state_index,
        region_environment,
        initial_skipped,
        metadata,
        template_name,
        metadata_uids,
    })
}

/// Record the plan-time mapped/skipped ledger rows in their legacy discovery order.
pub(super) fn record_plan_mappings(plan: &MigrationPlan, state: &mut MigrationState) {
    state.skipped.extend(plan.initial_skipped.iter().cloned());
    if let Some((tgi, _, _)) = &plan.metadata {
        state.consume(
            *tgi,
            "region.template-metadata (template name, city uids)",
            None,
        );
    }
    for (index, city) in plan.city_plans.iter().enumerate() {
        let city_state = plan.city_state(index);
        state.consume(
            city_state.tgi,
            &format!("city state of '{}' (deposit maps)", city.name),
            Some("city.egb re-synthesized at mount"),
        );
    }
    state.consume(
        plan.region_state().tgi,
        "region state (region-group environment)",
        Some("region state re-synthesized at mount"),
    );
}
