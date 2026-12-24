#![forbid(unsafe_code)]

//! Region terrain migration: F0 height and ED EcoData pyramids → `terrain.png`/`eco.png`.

use simoder_mods::schema4::F0Pyramid;

use super::super::*;
use super::{MigrationPlan, MigrationState};

/// Region rasters derived and round-trip verified in steps 5 and 5b.
pub(super) struct RegionTerrain {
    /// Assembled `4096²` F0 height field (u16 words).
    pub(super) field: Vec<u16>,
    /// Rebuilt F0 pyramid verified byte-for-byte against every legacy tile.
    pub(super) pyramid: F0Pyramid,
}

/// Migrate the region F0 height and ED terrain-material pyramids.
///
/// Assembles both mip0 tile sets into their fixed fields, rebuilds the full 341-tile pyramids,
/// verifies every legacy tile reproduces byte-for-byte, and stages `regions/<region>/terrain.png`
/// and `regions/<region>/eco.png` (R=soil, G=forest, B=groundwater).
///
/// # Errors
///
/// Returns [`MigrateError`] when a pyramid tile is missing, a tile payload has the wrong
/// length/header, or a rebuilt pyramid does not reproduce the legacy bytes.
pub(super) fn migrate_region_terrain(
    plan: &MigrationPlan,
    state: &mut MigrationState,
) -> Result<RegionTerrain, MigrateError> {
    let region_environment = plan.region_environment;
    let region_name = &plan.region_name;
    let packages = &plan.packages;

    // 5. Region F0 pyramid: mip0 tiles → 4096² field, verified against all 341 legacy tiles.
    let mut region_tiles: BTreeMap<u32, &[u8]> = BTreeMap::new();
    let mut region_tile_tgis: BTreeMap<u32, Tgi> = BTreeMap::new();
    for package in packages {
        for (tgi, payload) in package.by_type(CITY_F0_TYPE) {
            if tgi.group == region_environment {
                region_tiles.entry(tgi.instance).or_insert(payload);
                region_tile_tgis.entry(tgi.instance).or_insert(tgi);
            }
        }
    }
    let pyramid_layout = f0_instances();
    let missing: Vec<String> = pyramid_layout
        .iter()
        .filter(|(_, _, _, instance)| !region_tiles.contains_key(instance))
        .map(|(level, x, y, instance)| format!("{instance:08X}(L{level} {x},{y})"))
        .take(8)
        .collect();
    if !missing.is_empty() {
        return Err(MigrateError::MissingEntry(format!(
            "region F0 pyramid in group {region_environment:08X} is missing {} of {} tiles (first: {})",
            pyramid_layout.len() - region_tiles.len(),
            pyramid_layout.len(),
            missing.join(", ")
        )));
    }
    let mut field = vec![0_u16; REGION_FIELD_PX * REGION_FIELD_PX];
    for (level, x, y, instance) in &pyramid_layout {
        let payload = region_tiles[instance];
        if payload.len() != F0_TILE_BYTES {
            return Err(MigrateError::InvalidEntry {
                tgi: region_tile_tgis[instance].label(),
                reason: format!(
                    "F0 tile is {} bytes, expected {F0_TILE_BYTES}",
                    payload.len()
                ),
            });
        }
        if *level == 4 {
            let words: Vec<u16> = payload[20..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            let origin_x = x * TILE_PX;
            let origin_y = y * TILE_PX;
            for row in 0..TILE_PX {
                let start = (origin_y + row) * REGION_FIELD_PX + origin_x;
                field[start..start + TILE_PX]
                    .copy_from_slice(&words[row * TILE_PX..(row + 1) * TILE_PX]);
            }
        }
    }
    let pyramid = f0_pyramid(&field).map_err(|error| {
        MigrateError::RoundTripMismatch(format!("f0_pyramid of the migrated field failed: {error}"))
    })?;
    for (level, x, y, instance) in &pyramid_layout {
        let rebuilt = pyramid.bytes_for(*instance).ok_or_else(|| {
            MigrateError::RoundTripMismatch(format!("f0_pyramid lost tile {instance:08X}"))
        })?;
        let legacy = region_tiles[instance];
        if rebuilt != legacy {
            return Err(MigrateError::RoundTripMismatch(format!(
                "region F0 tile {instance:08X} (L{level} {x},{y}) does not reproduce the legacy bytes"
            )));
        }
    }
    let terrain_png = encode_l16_png(&field, REGION_FIELD_PX as u32)?;
    state
        .pending_files
        .push((format!("regions/{region_name}/terrain.png"), terrain_png));
    for package in packages {
        for (tgi, _) in package.by_type(CITY_F0_TYPE) {
            if tgi.group == region_environment {
                state.consume(
                    tgi,
                    "terrain height (region F0 tile) → regions/<region>/terrain.png",
                    Some("pyramid round-trip verified"),
                );
            }
        }
    }

    // 5b. Region ED (EcoData / terrain material) pyramid: mip0 tiles → fixed 2048² field → RGB8
    // `eco.png` (R=soil, G=forest, B=groundwater), verified against all 341 legacy ED tiles.
    let mut ed_tiles_legacy: BTreeMap<u32, &[u8]> = BTreeMap::new();
    let mut ed_tile_tgis: BTreeMap<u32, Tgi> = BTreeMap::new();
    for package in packages {
        for (tgi, payload) in package.by_type(ED_TYPE) {
            if tgi.group == region_environment {
                ed_tiles_legacy.entry(tgi.instance).or_insert(payload);
                ed_tile_tgis.entry(tgi.instance).or_insert(tgi);
            }
        }
    }
    let ed_layout = ed_instances();
    let missing_ed: Vec<String> = ed_layout
        .iter()
        .filter(|(_, _, _, instance)| !ed_tiles_legacy.contains_key(instance))
        .map(|(level, x, y, instance)| format!("{instance:08X}(L{level} {x},{y})"))
        .take(8)
        .collect();
    if !missing_ed.is_empty() {
        return Err(MigrateError::MissingEntry(format!(
            "region ED pyramid in group {region_environment:08X} is missing {} of {} tiles (first: {})",
            ed_layout.len() - ed_tiles_legacy.len(),
            ed_layout.len(),
            missing_ed.join(", ")
        )));
    }
    let mut ed_field = vec![0_u32; ED_FIELD_WORDS];
    for (level, x, y, instance) in &ed_layout {
        let payload = ed_tiles_legacy[instance];
        if payload.len() != ED_TILE_BYTES {
            return Err(MigrateError::InvalidEntry {
                tgi: ed_tile_tgis[instance].label(),
                reason: format!(
                    "ED tile is {} bytes, expected {ED_TILE_BYTES}",
                    payload.len()
                ),
            });
        }
        if payload[..20] != ED_TILE_HEADER {
            return Err(MigrateError::InvalidEntry {
                tgi: ed_tile_tgis[instance].label(),
                reason: "ED tile header differs from the pinned A8R8G8B8 128² header".to_string(),
            });
        }
        if *level == 4 {
            let words: Vec<u32> = payload[20..]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| u32::from_le_bytes(*chunk))
                .collect();
            let origin_x = x * ED_TILE_PX;
            let origin_y = y * ED_TILE_PX;
            let side = ED_FIELD_SIDE as usize;
            for row in 0..ED_TILE_PX {
                let start = (origin_y + row) * side + origin_x;
                ed_field[start..start + ED_TILE_PX]
                    .copy_from_slice(&words[row * ED_TILE_PX..(row + 1) * ED_TILE_PX]);
            }
        }
    }
    let rebuilt_ed = ed_tiles_from_field(&ed_field).map_err(|error| {
        MigrateError::RoundTripMismatch(format!(
            "ed_tiles_from_field of the migrated field failed: {error}"
        ))
    })?;
    for (level, x, y, instance) in &ed_layout {
        let rebuilt = rebuilt_ed
            .iter()
            .find(|tile| tile.instance == *instance)
            .ok_or_else(|| {
                MigrateError::RoundTripMismatch(format!(
                    "ed_tiles_from_field lost tile {instance:08X}"
                ))
            })?;
        if rebuilt.bytes.as_slice() != ed_tiles_legacy[instance] {
            return Err(MigrateError::RoundTripMismatch(format!(
                "region ED tile {instance:08X} (L{level} {x},{y}) does not reproduce the legacy bytes"
            )));
        }
    }
    let mut eco_rgb = Vec::with_capacity(ED_FIELD_WORDS * 3);
    for word in &ed_field {
        eco_rgb.push(((word >> 16) & 0xFF) as u8); // R=soil
        eco_rgb.push(((word >> 8) & 0xFF) as u8); // G=forest
        eco_rgb.push((word & 0xFF) as u8); // B=groundwater
    }
    let eco_png = encode_rgb8_png(&eco_rgb, ED_FIELD_SIDE)?;
    state
        .pending_files
        .push((format!("regions/{region_name}/eco.png"), eco_png));
    for package in packages {
        for (tgi, _) in package.by_type(ED_TYPE) {
            if tgi.group == region_environment {
                state.consume(
                    tgi,
                    "EcoData terrain material (region ED tile) → regions/<region>/eco.png",
                    Some("pyramid round-trip verified"),
                );
            }
        }
    }

    Ok(RegionTerrain { field, pyramid })
}
