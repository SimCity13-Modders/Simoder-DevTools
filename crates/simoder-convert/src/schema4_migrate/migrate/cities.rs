#![forbid(unsafe_code)]

//! Per-city migration: legacy F0 height verification, deposit masks and `city.toml`.

use super::super::*;
use super::{MigrationPlan, MigrationState};

/// Migrate every declared city: verify its legacy F0 height, resample non-zero deposit maps to
/// masks, and stage `cities/<city>/city.toml`.
///
/// # Errors
///
/// Returns [`MigrateError`] when a city has no or ambiguous F0 height entry, a height/mask word is
/// outside `0..=65534`, a deposit state map is absent or malformed, a round-trip check fails, or
/// `city.toml` cannot be rendered.
pub(super) fn migrate_cities(
    plan: &MigrationPlan,
    state: &mut MigrationState,
) -> Result<Vec<MigratedCity>, MigrateError> {
    let region_name = &plan.region_name;
    let packages = &plan.packages;
    let mut cities: Vec<MigratedCity> = Vec::with_capacity(plan.city_plans.len());
    for (index, city) in plan.city_plans.iter().enumerate() {
        let city_name = &city.name;
        let city_environment = city.environment;
        let side_meters = city.side_meters;
        let raster_class = city.raster_class;
        let raster_side = raster_class as usize;
        let city_rel = format!("regions/{region_name}/cities/{city_name}");
        let city_uid = plan.metadata_uids.get(index).copied().unwrap_or(0);

        // City F0 height: the single F0 entry in the city's environment group (the legacy donor
        // instance for the shipped single-city package; multi-city per-city instance ids are not
        // pinned, so >1 distinct instance in one group is refused rather than guessed).
        let mut entries: Vec<(Tgi, &[u8])> = Vec::new();
        for package in packages {
            for (tgi, payload) in package.by_type(CITY_F0_TYPE) {
                if tgi.group == city_environment {
                    entries.push((tgi, payload));
                }
            }
        }
        if entries.is_empty() {
            return Err(MigrateError::MissingEntry(format!(
                "city F0 height {CITY_F0_TYPE:08X}:{city_environment:08X}:* missing for city '{city_name}'"
            )));
        }
        let instances: BTreeSet<u32> = entries.iter().map(|(tgi, _)| tgi.instance).collect();
        if instances.len() > 1 {
            return Err(MigrateError::InvalidEntry {
                tgi: entries[0].0.label(),
                reason: format!(
                    "city '{city_name}' has {} F0 entries in environment group {city_environment:08X} \
                     (instances {:?}); per-city F0 instance ids are not pinned, refusing to guess",
                    entries.len(),
                    instances
                ),
            });
        }
        let (height_tgi, height_payload) = entries[0];
        if height_payload.len() != F0_TILE_HEADER.len() + raster_side * raster_side * 2 {
            return Err(MigrateError::InvalidEntry {
                tgi: height_tgi.label(),
                reason: format!(
                    "expected 20 + {raster_side}²×2 bytes for class {raster_class}, got {}",
                    height_payload.len()
                ),
            });
        }
        let height_words: Vec<u16> = height_payload[20..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        if let Some((word_index, value)) = height_words
            .iter()
            .enumerate()
            .find(|(_, word)| **word > 65534)
        {
            return Err(MigrateError::InvalidEntry {
                tgi: height_tgi.label(),
                reason: format!("height word {word_index} = {value} is outside 0..=65534"),
            });
        }
        let rebuilt_height = city_f0_payload(&height_words, raster_class).map_err(|error| {
            MigrateError::RoundTripMismatch(format!("city F0 payload rebuild failed: {error}"))
        })?;
        if rebuilt_height != height_payload {
            return Err(MigrateError::RoundTripMismatch(format!(
                "city F0 payload for {} does not reproduce the legacy entry bytes",
                height_tgi.label()
            )));
        }
        let height_words_sha256 = sha256_hex(
            &height_words
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        state.consume(
            height_tgi,
            &format!(
                "terrain.height of '{city_name}' → derived from regions/{region_name}/terrain.png (per-city height.png retired)"
            ),
            Some("legacy city F0 payload round-trip verified; no city height file emitted"),
        );

        // Deposit masks: city state maps, non-zero only, eco → class by nearest replication.
        let city_state = plan.city_state(index);
        let eco_side = city_state.maps.first().map(|map| map.side).ok_or_else(|| {
            MigrateError::InvalidEntry {
                tgi: city_state.tgi.label(),
                reason: "city state carries no maps".to_string(),
            }
        })?;
        let ratio = raster_class / eco_side;
        if !raster_class.is_multiple_of(eco_side) || ratio == 0 || !ratio.is_power_of_two() {
            return Err(MigrateError::InvalidInput(format!(
                "cannot resample deposit state maps of '{city_name}' from eco side {eco_side} to \
                 mask class {raster_class} (nearest replication requires a power-of-two ratio)"
            )));
        }
        let ratio_usize = ratio as usize;
        let kind_names = ["coal", "ore", "oil", "water"];
        let mut deposits: Vec<String> = Vec::new();
        let mut rasters: BTreeMap<String, u32> = BTreeMap::new();
        for (layer_index, map_id) in DEPOSIT_ORDER.iter().enumerate() {
            let kind = kind_names[layer_index];
            let Some(map) = city_state.maps.iter().find(|map| map.id == *map_id) else {
                state.skipped.push(SkippedEntry {
                    tgi: format!("{STATE_TYPE:08X}:{:08X}:map-{map_id:08X}", city_state.tgi.group),
                    reason: format!(
                        "deposit map {map_id:08X} ({kind}) of '{city_name}' is absent from the city state; no mask emitted"
                    ),
                });
                continue;
            };
            if map.side != eco_side {
                return Err(MigrateError::InvalidEntry {
                    tgi: city_state.tgi.label(),
                    reason: format!(
                        "deposit map {map_id:08X} of '{city_name}' has side {}, expected {eco_side}",
                        map.side
                    ),
                });
            }
            let mut eco_words = Vec::with_capacity(map.values.len());
            for &value in &map.values {
                if !(0..=65534).contains(&value) {
                    return Err(MigrateError::InvalidEntry {
                        tgi: city_state.tgi.label(),
                        reason: format!(
                            "deposit map {map_id:08X} of '{city_name}' value {value} is outside 0..=65534"
                        ),
                    });
                }
                eco_words.push(value as u16);
            }
            if eco_words.iter().all(|&word| word == 0) {
                state.skipped.push(SkippedEntry {
                    tgi: format!("{STATE_TYPE:08X}:{:08X}:map-{map_id:08X}", city_state.tgi.group),
                    reason: format!(
                        "deposit map {map_id:08X} ({kind}) of '{city_name}' is all zero; no mask emitted"
                    ),
                });
                continue;
            }
            let mut mask = vec![0_u16; raster_side * raster_side];
            for y in 0..eco_side as usize {
                for x in 0..eco_side as usize {
                    let value = eco_words[y * eco_side as usize + x];
                    for dy in 0..ratio_usize {
                        let start = (y * ratio_usize + dy) * raster_side + x * ratio_usize;
                        mask[start..start + ratio_usize].fill(value);
                    }
                }
            }
            let downsampled = masks_downsample(&mask, raster_class, eco_side).map_err(|error| {
                MigrateError::RoundTripMismatch(format!("mask downsample failed: {error}"))
            })?;
            if downsampled != eco_words {
                return Err(MigrateError::RoundTripMismatch(format!(
                    "deposit mask {kind} of '{city_name}' resample does not invert to the legacy eco map"
                )));
            }
            let png = encode_l16_png(&mask, raster_class)?;
            state
                .pending_files
                .push((format!("{city_rel}/masks/{kind}.png"), png));
            deposits.push(format!("city.deposits.{kind}"));
            if kind == "ore" || kind == "oil" {
                rasters.insert(format!("deposits.{kind}"), raster_class);
            }
            state.mapped.push(MappedEntry {
                tgi: format!("{STATE_TYPE:08X}:{:08X}:map-{map_id:08X}", city_state.tgi.group),
                role: format!("city.deposits.{kind} of '{city_name}' → {city_rel}/masks/{kind}.png"),
                sha256: sha256_hex(
                    &mask
                        .iter()
                        .flat_map(|word| word.to_le_bytes())
                        .collect::<Vec<_>>(),
                ),
                note: Some(format!(
                    "resampled {eco_side}→{raster_class} by {ratio}× nearest replication; downsample round-trip verified"
                )),
            });
        }

        // city.toml: extents, class, deposits, [rasters].
        let mut city_table = toml::Table::new();
        city_table.insert("name".into(), toml::Value::String(city_name.clone()));
        city_table.insert(
            "nameKey".into(),
            toml::Value::String(format!("city.{city_name}.name")),
        );
        city_table.insert(
            "descriptionKey".into(),
            toml::Value::String(format!("city.{city_name}.description")),
        );
        city_table.insert(
            "widthMeters".into(),
            toml::Value::Integer(i64::from(side_meters)),
        );
        city_table.insert(
            "heightMeters".into(),
            toml::Value::Integer(i64::from(side_meters)),
        );
        city_table.insert(
            "rasterWidth".into(),
            toml::Value::Integer(i64::from(raster_class)),
        );
        city_table.insert(
            "rasterHeight".into(),
            toml::Value::Integer(i64::from(raster_class)),
        );
        city_table.insert(
            "deposits".into(),
            toml::Value::Array(
                deposits
                    .iter()
                    .map(|role| toml::Value::String(role.clone()))
                    .collect(),
            ),
        );
        let mut raster_table = toml::Table::new();
        for (role, size) in &rasters {
            raster_table.insert(role.clone(), toml::Value::Integer(i64::from(*size)));
        }
        city_table.insert("rasters".into(), toml::Value::Table(raster_table));
        let city_rendered = toml::to_string(&city_table)
            .map_err(|error| MigrateError::InvalidInput(format!("city.toml: {error}")))?;
        state
            .pending_files
            .push((format!("{city_rel}/city.toml"), city_rendered.into_bytes()));

        cities.push(MigratedCity {
            name: city_name.clone(),
            width_meters: side_meters,
            height_meters: side_meters,
            raster_class,
            legacy_environment: format!("0x{city_environment:08X}"),
            city_uid,
            f0_instance: format!("{:08X}", height_tgi.instance),
            deposits,
            city_f0_payload_sha256: sha256_hex(height_payload),
            height_words_sha256,
        });
    }
    Ok(cities)
}
