//! Ignored end-to-end migration check against the installed shipped 8 km superflat legacy mod.

use std::fs;
use std::path::Path;

use simoder_convert::{inspect_schema4_mod, migrate_legacy_region_mod};
use simoder_mods::schema4::{
    CITY_F0_FLAT_5696_DIGEST, DEPOSIT_ORDER, F0_TILE_BYTES, TILE_PX, f0_pyramid,
};

use super::common::*;

#[test]
#[ignore = "requires the installed shipped 8 km superflat legacy mod"]
fn the_shipped_superflat_mod_migrates_with_anchor_parity() {
    let legacy = Path::new(r"C:\Games\SimCity\mods\simoder.superflat-region");
    if !legacy.join("assets/superflat.package").is_file() {
        eprintln!("skipping: shipped superflat legacy mod is not installed");
        return;
    }
    let root = tempfile::tempdir().expect("temp dir");
    let out = root.path().join("superflat-schema4");
    let report = migrate_legacy_region_mod(legacy, &out).expect("real migration");
    assert_eq!(report.region, "superflat");
    assert_eq!(report.city, "superflat-city");
    assert_eq!(report.template_name, "OpenSCPHalfCoast");
    assert_eq!(report.city_uid, 1026);
    assert_eq!(report.city_environment, "0xE11F2425");
    assert_eq!(report.region_environment, "0x6BEC5DFF");
    assert_eq!(report.raster_class, 1024);
    assert_eq!(
        report
            .digests
            .get("city_f0_payload_sha256")
            .map(String::as_str),
        Some(CITY_F0_FLAT_5696_DIGEST)
    );
    let inspection = inspect_schema4_mod(&out);
    assert!(inspection.valid, "{inspection:?}");
    // terrain.png → f0_pyramid: 341 tiles, instance set digest anchors (include mip0 tile count).
    let (_, _, field) = decode_png(&out.join("regions/superflat/terrain.png"));
    let pyramid = f0_pyramid(&field).expect("pyramid");
    assert_eq!(pyramid.tiles.len(), 341);
    assert_eq!(
        report
            .digests
            .get("f0_instance_set_sha256")
            .map(String::as_str),
        Some("94168aff11f986cd9c51085afbb8dd3d126e9cc2ae14d4c8b05086408acb1ac5"),
        "shipped 341 F0 instance set digest"
    );
    assert_eq!(
        pyramid.tiles.iter().filter(|tile| tile.level == 4).count(),
        256
    );
    // DEPOSIT_ORDER: coal + ore are the shipped non-zero maps; oil/water are skipped when zero.
    let masks: Vec<String> =
        fs::read_dir(out.join("regions/superflat/cities/superflat-city/masks"))
            .expect("masks")
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
    assert!(
        !masks.is_empty(),
        "shipped deposit masks are emitted: {masks:?}"
    );
    assert!(masks.iter().all(|name| name.ends_with(".png")), "{masks:?}");
    assert!(
        masks.iter().all(|name| {
            report
                .mapped
                .iter()
                .any(|entry| entry.role.contains(name.trim_end_matches(".png")))
        }),
        "every emitted mask is reported as mapped: {masks:?}"
    );
    let locale = report
        .locale
        .as_ref()
        .expect("shipped locale table is mapped");
    assert_eq!(locale.file, "locale/en.toml");
    assert_eq!(
        locale
            .keys
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (
                "city.superflat-city.description",
                "A highway crosses the eastern half."
            ),
            ("city.superflat-city.name", "East Shore"),
            (
                "region.superflat.description",
                "An eight-kilometre coast with one city."
            ),
            ("region.superflat.name", "Half Coast"),
        ]
    );
    assert!(
        report.locale_todos.is_empty(),
        "shipped anchors cover all four keys: {:?}",
        report.locale_todos
    );
    let _ = (DEPOSIT_ORDER, F0_TILE_BYTES, TILE_PX);
}
