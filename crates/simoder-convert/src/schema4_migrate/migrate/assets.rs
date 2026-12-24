#![forbid(unsafe_code)]

//! Locale mapping, UI artwork pass-through and the emitted `mod.toml`/`region.toml` declarations.

use super::super::*;
use super::{MigrationPlan, MigrationState};

/// Locale result of migration step 6.
pub(super) struct MigratedLocalePhase {
    /// Emitted locale file, when at least one pinned legacy key mapped to a canonical key.
    pub(super) locale: Option<MigratedLocale>,
    /// Legacy locale entries whose hash keys are not recoverable (reported, never guessed).
    pub(super) todos: Vec<LocaleTodo>,
}

/// Map the pinned legacy locale hash keys to canonical Schema 4 keys and stage `locale/en.toml`.
///
/// Unpinned legacy locale hashes are reported as [`LocaleTodo`] entries and never emitted into the
/// locale file; a legacy table with no pinned key is recorded as skipped.
pub(super) fn migrate_locale(
    plan: &MigrationPlan,
    state: &mut MigrationState,
) -> MigratedLocalePhase {
    let (locale, locale_todos, locale_tgi, locale_note) =
        plan_locale(&plan.packages, &plan.region_name, &plan.first_city);
    if let Some(tgi) = locale_tgi {
        match &locale {
            Some(emitted) => state.consume(
                tgi,
                "legacy locale table → locale/en.toml (canonical keys; pinned anchors)",
                Some(&format!(
                    "{} pinned value(s) mapped; {} TODO hash key(s) reported, not guessed",
                    emitted.keys.len(),
                    locale_todos.len()
                )),
            ),
            None => state.skipped.push(SkippedEntry {
                tgi: tgi.label(),
                reason: locale_note
                    .clone()
                    .unwrap_or_else(|| "legacy locale table not emitted".to_string()),
            }),
        }
    }
    if let Some(emitted) = &locale {
        state.pending_files.push((
            emitted.file.clone(),
            render_locale_toml(&emitted.keys).into_bytes(),
        ));
    }
    MigratedLocalePhase {
        locale,
        todos: locale_todos,
    }
}

/// Stage the four UI images (PNG pass-through) and return their `imageSlots` map.
///
/// # Errors
///
/// Returns [`MigrateError::InvalidEntry`] when a matched UI payload is not a PNG.
pub(super) fn migrate_ui_images(
    plan: &MigrationPlan,
    state: &mut MigrationState,
) -> Result<BTreeMap<String, String>, MigrateError> {
    let template_name = &plan.template_name;
    let packages = &plan.packages;
    // 8. UI images from 2F7D0004:0 (template-name hashes); PNG pass-through.
    let ui_rules: [(&str, String, &str); 4] = [
        (
            "ui.isometricMap",
            format!("{template_name}_IsometricMap"),
            "images/map.png",
        ),
        (
            "ui.loadingBackdrop",
            format!("{template_name}_LoadingBackDrop"),
            "images/loading-backdrop.png",
        ),
        (
            "ui.browseSellSheet",
            format!("BrowseSellSheet_{template_name}"),
            "images/browse-sell-sheet.png",
        ),
        (
            "ui.thumb",
            format!("thumb-{template_name}"),
            "images/thumb.png",
        ),
    ];
    let mut image_slots: BTreeMap<String, String> = BTreeMap::new();
    for (role, rule, output_path) in &ui_rules {
        // Legacy UI artwork instances are FNV-1 over the lowercased rule name
        // (`simoder_core::fnv1_name_hash`): `fnv1_lower("OpenSCPHalfCoast_IsometricMap") =
        // 473C0D98`, `..._LoadingBackDrop = F7011803`, `BrowseSellSheet_OpenSCPHalfCoast =
        // 5803C18E`, `thumb-OpenSCPHalfCoast = 21F2F3A5` (exact legacy package entries).
        let instance = fnv1_name_hash(rule);
        let Some((tgi, payload)) = packages
            .iter()
            .find_map(|package| package.find(UI_TYPE, 0, instance))
        else {
            state.skipped.push(SkippedEntry {
                tgi: format!("{UI_TYPE:08X}:00000000:{instance:08X}"),
                reason: format!("UI image for {role} ({rule}) is absent; imageSlots entry omitted"),
            });
            continue;
        };
        if !payload.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            return Err(MigrateError::InvalidEntry {
                tgi: tgi.label(),
                reason: format!("UI image for {role} is not a PNG payload"),
            });
        }
        state
            .pending_files
            .push(((*output_path).to_string(), payload.to_vec()));
        image_slots.insert((*role).to_string(), (*output_path).to_string());
        state.consume(
            tgi,
            &format!("{role} → {output_path}"),
            Some("PNG pass-through"),
        );
    }
    Ok(image_slots)
}

/// Stage `mod.toml` and `regions/<region>/region.toml` and return the rendered `mod.toml` text.
///
/// Region extents use the maximum declared city extent, and `imageSlots` is emitted only when at
/// least one UI image was migrated.
///
/// # Errors
///
/// Returns [`MigrateError::InvalidInput`] when `region.toml` cannot be rendered.
pub(super) fn emit_declarations(
    plan: &MigrationPlan,
    state: &mut MigrationState,
    image_slots: &BTreeMap<String, String>,
) -> Result<String, MigrateError> {
    let region_name = &plan.region_name;
    // 9. Emitted TOML: mod.toml + region.toml (region extents = max city extents).
    let mod_toml = format!(
        "schemaVersion = 4\ncontract = \"simoder.region\"\n\n[[regions]]\nname = \"{region_name}\"\n"
    );
    state
        .pending_files
        .push(("mod.toml".to_string(), mod_toml.clone().into_bytes()));
    let mut region_table = toml::Table::new();
    region_table.insert("name".into(), toml::Value::String(region_name.clone()));
    region_table.insert(
        "levelNameKey".into(),
        toml::Value::String(format!("region.{region_name}.name")),
    );
    region_table.insert(
        "levelDescriptionKey".into(),
        toml::Value::String(format!("region.{region_name}.description")),
    );
    region_table.insert(
        "widthMeters".into(),
        toml::Value::Integer(i64::from(plan.region_side)),
    );
    region_table.insert(
        "heightMeters".into(),
        toml::Value::Integer(i64::from(plan.region_side)),
    );
    if !image_slots.is_empty() {
        let mut slots = toml::Table::new();
        for (role, path) in image_slots {
            slots.insert(role.clone(), toml::Value::String(path.clone()));
        }
        region_table.insert("imageSlots".into(), toml::Value::Table(slots));
    }
    let region_rendered = toml::to_string(&region_table)
        .map_err(|error| MigrateError::InvalidInput(format!("region.toml: {error}")))?;
    state.pending_files.push((
        format!("regions/{region_name}/region.toml"),
        region_rendered.into_bytes(),
    ));
    Ok(mod_toml)
}
