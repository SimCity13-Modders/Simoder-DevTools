//! Schema 4 region-mod inspection through the single validator crate.
//!
//! `simoder-convert` does not re-implement any Schema 4 rule, role, dictionary entry or extent
//! ladder: [`inspect_schema4_mod`] calls [`simoder_mods::schema4::load_region_mod`], the same
//! parser/validator the runtime loader (`simoder-d3d9`) runs, and only formats its result. Every
//! rejection therefore carries the stable [`simoder_mods::schema4::RuleId`] string, location and
//! message the loader logs (see `docs/package-conversion.md`).
//!
//! A mod-level refusal (invalid `mod.toml`, legacy `region.toon`/schema-2/3 layout, a `.package`
//! container anywhere in the mod, unsafe path, I/O) is reported as [`Schema4ModReport::error`] with
//! no regions; region-level refusals are reported per [`Schema4RegionReport`] so one invalid region
//! never hides its siblings. The report is machine-readable JSON ([`SCHEMA4_INSPECT_SCHEMA`]) and
//! human-readable text ([`format_schema4_report`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use simoder_mods::schema4::{
    RESOURCE_DICTIONARY_VERSION, RegionOutcome, RegionSource, RuleId, Schema4Error, load_region_mod,
};

/// JSON schema identifier of a Schema 4 inspection report.
pub const SCHEMA4_INSPECT_SCHEMA: &str = "simoder.convert.schema4-inspect.v1";

/// Stable name of the validator crate the report was produced by.
pub const SCHEMA4_VALIDATOR: &str = "simoder-mods::schema4";

/// One named rule failure: stable rule id, location and human-readable message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schema4RuleReport {
    /// Stable kebab-case rule id (`unknown-field`, `bad-raster-class`, `legacy-schema`, …).
    pub rule: String,
    /// Failure location (`mod.toml`, `regions/<name>/region.toml:widthMeters`, …).
    pub location: String,
    /// Human-readable detail, including migration hints for `legacy-schema`.
    pub message: String,
}

impl Schema4RuleReport {
    fn from_error(error: &Schema4Error) -> Self {
        Self {
            rule: error.rule().as_str().to_string(),
            location: error.location().to_string(),
            message: error.message().to_string(),
        }
    }
}

/// Profile numbers of one city as derived by the validator (single extents/raster owner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schema4ProfileReport {
    /// City side in meters.
    pub side_meters: u32,
    /// EcoMap side in cells.
    pub eco_side: u32,
    /// F0 terrain tile side in pixels.
    pub f0_side: u32,
    /// Physics face side.
    pub physics_face: u32,
    /// Control-map render-target side.
    pub control_rt_side: u32,
    /// Layer variant name (`quality` in v1).
    pub layer_variant: String,
}

/// One declared deposit layer and its pinned native map instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schema4DepositReport {
    /// Stable dictionary role (for example `city.deposits.coal`).
    pub role: String,
    /// Native deposit-map instance id (`0x…`).
    pub instance: String,
}

/// One validated city of a valid region.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schema4CityReport {
    /// City identity (folder name under `cities/`).
    pub name: String,
    /// City width in meters.
    pub width_meters: u32,
    /// City height in meters.
    pub height_meters: u32,
    /// Exact raster class of the width axis, in pixels.
    pub raster_width: u32,
    /// Exact raster class of the height axis, in pixels.
    pub raster_height: u32,
    /// Derived dimension profile.
    pub profile: Schema4ProfileReport,
    /// Declared deposit layers (role + native instance).
    pub deposits: Vec<Schema4DepositReport>,
    /// Authored data-raster table: role → side in pixels.
    pub rasters: BTreeMap<String, u32>,
    /// Every dictionary role the city uses (deposit roles + raster roles), sorted.
    pub roles: Vec<String>,
}

/// Outcome of one region in the mod: valid (with its cities/roles) or rejected with a rule report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schema4RegionReport {
    /// Region identity (folder name under `regions/`).
    pub region: String,
    /// `true` when the region passed every rule.
    pub valid: bool,
    /// Region width in meters (valid regions only).
    pub width_meters: Option<u32>,
    /// Region height in meters (valid regions only).
    pub height_meters: Option<u32>,
    /// Locale key for the region/level display name (valid regions only).
    pub level_name_key: Option<String>,
    /// Locale key for the region/level description (valid regions only).
    pub level_description_key: Option<String>,
    /// Declared region icon path (valid regions only).
    pub icon: Option<String>,
    /// UI image slots: role → mod-relative image path (valid regions only).
    pub image_slots: BTreeMap<String, String>,
    /// Validated cities in lexical folder order.
    pub cities: Vec<Schema4CityReport>,
    /// Every dictionary role the region uses (image slots + city roles), sorted.
    pub roles: Vec<String>,
    /// Named rule failure for a rejected region.
    pub error: Option<Schema4RuleReport>,
}

/// Inspection of one Schema 4 mod folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schema4ModReport {
    /// Input folder path as given on the command line.
    pub path: String,
    /// Folder name (the mod's identity on disk).
    pub mod_name: String,
    /// `true` when the mod has no mod-level error and every region is valid.
    pub valid: bool,
    /// `mod.toml` `schemaVersion` (always `4` when the manifest parsed).
    pub schema_version: Option<i64>,
    /// `mod.toml` `contract` when the manifest parsed.
    pub contract: Option<String>,
    /// Declared region folder names in declaration order.
    pub declared_regions: Vec<String>,
    /// Per-region outcomes in lexical region-name order.
    pub regions: Vec<Schema4RegionReport>,
    /// Mod-level refusal (no region outcomes are reported in that case).
    pub error: Option<Schema4RuleReport>,
}

/// Complete Schema 4 inspection report for one invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schema4InspectReport {
    /// Always [`SCHEMA4_INSPECT_SCHEMA`].
    pub schema: String,
    /// Always [`SCHEMA4_VALIDATOR`].
    pub validator: String,
    /// Resource-dictionary version the validator applied ([`RESOURCE_DICTIONARY_VERSION`]).
    pub role_dictionary_version: u32,
    /// Inspected mods in input order.
    pub mods: Vec<Schema4ModReport>,
}

impl Schema4InspectReport {
    /// `true` when every inspected mod is valid (no rejected region, no mod-level error).
    pub fn is_valid(&self) -> bool {
        self.mods.iter().all(|module| module.valid)
    }
}

/// Inspect one Schema 4 mod folder with the loader's validator.
///
/// Calls [`load_region_mod`]; the report never fails at this level: mod-level and region-level
/// rejections are recorded in the report (so the CLI can exit non-zero with the rule ids).
pub fn inspect_schema4_mod(path: &Path) -> Schema4ModReport {
    let mod_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let base = Schema4ModReport {
        path: path.display().to_string(),
        mod_name,
        valid: false,
        schema_version: None,
        contract: None,
        declared_regions: Vec::new(),
        regions: Vec::new(),
        error: None,
    };
    match load_region_mod(path) {
        Ok(loaded) => {
            let manifest = loaded.manifest();
            let regions: Vec<Schema4RegionReport> = loaded
                .outcomes()
                .iter()
                .map(|outcome| match outcome {
                    RegionOutcome::Valid(region) => region_report(region),
                    RegionOutcome::Rejected(rejection) => Schema4RegionReport {
                        region: rejection.region().to_string(),
                        valid: false,
                        width_meters: None,
                        height_meters: None,
                        level_name_key: None,
                        level_description_key: None,
                        icon: None,
                        image_slots: BTreeMap::new(),
                        cities: Vec::new(),
                        roles: Vec::new(),
                        error: Some(Schema4RuleReport {
                            rule: rejection.rule().as_str().to_string(),
                            location: rejection.location().to_string(),
                            message: rejection.message().to_string(),
                        }),
                    },
                })
                .collect();
            let valid = regions.iter().all(|region| region.valid);
            Schema4ModReport {
                valid,
                schema_version: Some(manifest.schema_version),
                contract: Some(manifest.contract.clone()),
                declared_regions: manifest.regions.clone(),
                regions,
                ..base
            }
        }
        Err(error) => Schema4ModReport {
            error: Some(Schema4RuleReport::from_error(&error)),
            ..base
        },
    }
}

/// Inspect every Schema 4 mod folder in input order.
pub fn inspect_schema4_mods(mods: &[PathBuf]) -> Schema4InspectReport {
    Schema4InspectReport {
        schema: SCHEMA4_INSPECT_SCHEMA.to_string(),
        validator: SCHEMA4_VALIDATOR.to_string(),
        role_dictionary_version: RESOURCE_DICTIONARY_VERSION,
        mods: mods.iter().map(|path| inspect_schema4_mod(path)).collect(),
    }
}

fn region_report(region: &RegionSource) -> Schema4RegionReport {
    let mut roles: BTreeSet<String> = region.image_slots.keys().cloned().collect();
    let cities: Vec<Schema4CityReport> = region
        .cities
        .iter()
        .map(|city| {
            let profile = city.profile();
            let deposits: Vec<Schema4DepositReport> = city
                .deposits
                .iter()
                .map(|layer| {
                    roles.insert(layer.role.to_string());
                    Schema4DepositReport {
                        role: layer.role.to_string(),
                        instance: format!("0x{:08X}", layer.instance),
                    }
                })
                .collect();
            roles.extend(city.rasters.keys().cloned());
            Schema4CityReport {
                name: city.name.clone(),
                width_meters: city.width_meters,
                height_meters: city.height_meters,
                raster_width: city.raster_width,
                raster_height: city.raster_height,
                profile: Schema4ProfileReport {
                    side_meters: profile.side_meters(),
                    eco_side: profile.eco_side(),
                    f0_side: profile.f0_side(),
                    physics_face: profile.physics_face(),
                    control_rt_side: profile.control_rt_side(),
                    layer_variant: format!("{:?}", profile.layer_variant()).to_ascii_lowercase(),
                },
                deposits,
                rasters: city.rasters.clone(),
                roles: city
                    .deposits
                    .iter()
                    .map(|layer| layer.role.to_string())
                    .chain(city.rasters.keys().cloned())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
            }
        })
        .collect();
    Schema4RegionReport {
        region: region.name.clone(),
        valid: true,
        width_meters: Some(region.width_meters),
        height_meters: Some(region.height_meters),
        level_name_key: Some(region.level_name_key.clone()),
        level_description_key: Some(region.level_description_key.clone()),
        icon: region.icon.clone(),
        image_slots: region.image_slots.clone(),
        cities,
        roles: roles.into_iter().collect(),
        error: None,
    }
}

/// Render a Schema 4 inspection report as human-readable text for the CLI.
pub fn format_schema4_report(report: &Schema4InspectReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "schema4: validator {} (role dictionary v{}), mods: {}\n",
        report.validator,
        report.role_dictionary_version,
        report.mods.len()
    ));
    for module in &report.mods {
        let status = if module.valid { "valid" } else { "INVALID" };
        out.push_str(&format!("mod {}: {status}\n", module.path));
        if let Some(error) = &module.error {
            out.push_str(&format!(
                "  mod error: [{}] {}: {}\n",
                error.rule, error.location, error.message
            ));
            continue;
        }
        out.push_str(&format!(
            "  mod.toml: schemaVersion={} contract={} regions={:?}\n",
            module.schema_version.unwrap_or_default(),
            module.contract.as_deref().unwrap_or(""),
            module.declared_regions
        ));
        for region in &module.regions {
            if let Some(error) = &region.error {
                out.push_str(&format!(
                    "  region '{}': rejected [{}] {}: {}\n",
                    region.region, error.rule, error.location, error.message
                ));
                continue;
            }
            out.push_str(&format!(
                "  region '{}': valid ({}x{} m, roles=[{}])\n",
                region.region,
                region.width_meters.unwrap_or_default(),
                region.height_meters.unwrap_or_default(),
                region.roles.join(", ")
            ));
            for city in &region.cities {
                let deposits: Vec<String> = city
                    .deposits
                    .iter()
                    .map(|layer| format!("{}:{}", layer.role, layer.instance))
                    .collect();
                let rasters: Vec<String> = city
                    .rasters
                    .iter()
                    .map(|(role, side)| format!("{role}={side}"))
                    .collect();
                out.push_str(&format!(
                    "    city '{}': {}x{} m, raster class {}x{}, profile side={} eco={} \
                     f0={} physics={} control={} layer={}, deposits=[{}], rasters=[{}]\n",
                    city.name,
                    city.width_meters,
                    city.height_meters,
                    city.raster_width,
                    city.raster_height,
                    city.profile.side_meters,
                    city.profile.eco_side,
                    city.profile.f0_side,
                    city.profile.physics_face,
                    city.profile.control_rt_side,
                    city.profile.layer_variant,
                    deposits.join(", "),
                    rasters.join(", ")
                ));
            }
        }
    }
    out
}

/// `RuleId` of a rejected region as a stable kebab-case string (for example `unknown-role`).
///
/// Re-exported for callers that want to compare against the validator's own ids without depending
/// on `simoder-mods` directly.
pub fn rule_id_str(rule: RuleId) -> &'static str {
    rule.as_str()
}
