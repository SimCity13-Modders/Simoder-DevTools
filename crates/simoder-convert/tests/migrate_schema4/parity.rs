//! Synthetic single-city legacy mod byte/word parity with the Schema 4 encoders.

use std::fs;

use simoder_convert::{SCHEMA4_MIGRATE_SCHEMA, inspect_schema4_mod};
use simoder_mods::schema4::{
    CITY_F0_FLAT_5696_DIGEST, ED_FIELD_SIDE, ED_TILE_BYTES, ED_TILE_HEADER, RegionOutcome,
    eco_word, ed_instances, ed_tile_bytes, ed_tiles_from_field, f0_instances, f0_pyramid,
    load_region_mod, masks_downsample, parse_locale_file, synthesize_region,
};

use super::common::*;

#[test]
fn a_synthetic_legacy_mod_migrates_to_a_valid_schema4_tree_with_byte_parity() {
    let root = tempfile::tempdir().expect("temp dir");
    // Shipped-style flat city height PNG → CITY_F0_FLAT_5696_DIGEST is the parity anchor.
    let fixture = build_fixture(
        root.path(),
        "superflat",
        "superflat-city",
        true,
        &tiny_png(1),
    );
    assert_eq!(
        sha256_hex(&fixture.height_payload),
        CITY_F0_FLAT_5696_DIGEST
    );
    let out = root.path().join("schema4-tree");
    let report_path = root.path().join("migrate-report.json");
    let output = convert(&[
        "migrate",
        "--mod",
        fixture.mod_dir.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert!(
        output.status.success(),
        "migration succeeds: status {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // The emitted tree passes the loader's single validator with the expected Schema 4 content.
    let inspection = inspect_schema4_mod(&out);
    assert!(inspection.valid, "{inspection:?}");
    let module = &inspection;
    assert_eq!(module.declared_regions, ["superflat"]);
    let region = &module.regions[0];
    assert_eq!(region.region, "superflat");
    assert_eq!(region.width_meters, Some(8192));
    let city = &region.cities[0];
    assert_eq!(city.name, "superflat-city");
    assert_eq!((city.width_meters, city.height_meters), (8192, 8192));
    assert_eq!((city.raster_width, city.raster_height), (1024, 1024));
    assert_eq!(city.profile.side_meters, 8192);
    assert_eq!(city.profile.eco_side, 512);
    let deposit_roles: Vec<&str> = city.deposits.iter().map(|d| d.role.as_str()).collect();
    assert_eq!(deposit_roles, ["city.deposits.coal", "city.deposits.water"]);
    assert!(
        city.rasters.is_empty(),
        "R6c retires terrain.height; city F0 derives from terrain.png"
    );
    let roles: Vec<&str> = region.roles.iter().map(String::as_str).collect();
    for role in [
        "ui.thumb",
        "ui.isometricMap",
        "ui.loadingBackdrop",
        "ui.browseSellSheet",
    ] {
        assert!(roles.contains(&role), "missing role {role}: {roles:?}");
    }

    // R6c: no per-city height.png; city F0 derives from the region terrain.png crop.
    assert!(
        !out.join("regions/superflat/cities/superflat-city/height.png")
            .exists(),
        "per-city height.png is retired"
    );

    // terrain.png → f0_pyramid reproduces all 341 legacy tiles byte for byte.
    let (tw, th, field) = decode_png(&out.join("regions/superflat/terrain.png"));
    assert_eq!((tw, th), (4096, 4096));
    let rebuilt_pyramid = f0_pyramid(&field).expect("rebuilt pyramid");
    assert_eq!(rebuilt_pyramid.tiles.len(), 341);
    assert_eq!(fixture.tile_payloads.len(), 341);
    for tile in &rebuilt_pyramid.tiles {
        let legacy = fixture
            .tile_payloads
            .get(&tile.instance)
            .unwrap_or_else(|| panic!("no legacy tile {:08X}", tile.instance));
        assert_eq!(
            &tile.bytes, legacy,
            "F0 tile {:08X} byte parity",
            tile.instance
        );
    }
    assert_eq!(rebuilt_pyramid.tiles.len(), f0_instances().len());

    // eco.png → fixed 2048² RGB8 flat soil (legacy donor ED 0x00FF00FF → R=255, G=0, B=255);
    // ed_tiles_from_field reproduces all 341 legacy ED tiles byte for byte.
    let (ew, eh, eco_rgb) = decode_rgb8_png(&out.join("regions/superflat/eco.png"));
    assert_eq!((ew, eh), (ED_FIELD_SIDE, ED_FIELD_SIDE));
    assert_eq!(
        eco_rgb.len(),
        (ED_FIELD_SIDE as usize) * (ED_FIELD_SIDE as usize) * 3
    );
    assert!(
        eco_rgb
            .as_chunks::<3>()
            .0
            .iter()
            .all(|pixel| *pixel == [255, 0, 255]),
        "donor flat ED 0x00FF00FF migrates to flat soil (255, 0, 255)"
    );
    let eco_field: Vec<u32> = eco_rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|pixel| eco_word(pixel[0], pixel[1], pixel[2]))
        .collect();
    let rebuilt_ed = ed_tiles_from_field(&eco_field).expect("rebuilt ED pyramid");
    assert_eq!(rebuilt_ed.len(), 341);
    assert_eq!(
        ED_TILE_HEADER,
        [
            0, 0, 0, 0, 0, 0, 0, 128, 0, 0, 0, 128, 0, 0, 0, 2, 0, 1, 0, 0
        ]
    );
    assert_eq!(ED_TILE_BYTES, 65_556);
    for (_, _, _, instance) in ed_instances() {
        let tile = rebuilt_ed
            .iter()
            .find(|tile| tile.instance == instance)
            .expect("ED tile");
        assert_eq!(
            tile.bytes,
            ed_tile_bytes(),
            "ED tile {instance:08X} byte parity"
        );
    }

    // masks: coal + water emitted at class 1024 as the exact 2× nearest replication of the eco 512
    // maps; ore/oil are zero and must not be emitted; downsample returns the legacy eco maps.
    let masks_dir = out.join("regions/superflat/cities/superflat-city/masks");
    let mut emitted: Vec<String> = fs::read_dir(&masks_dir)
        .expect("masks dir")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    emitted.sort();
    assert_eq!(emitted, ["coal.png", "water.png"]);
    for (kind, eco_map) in [("coal", &fixture.coal_eco), ("water", &fixture.water_eco)] {
        let (mw, mh, mask) = decode_png(&masks_dir.join(format!("{kind}.png")));
        assert_eq!((mw, mh), (1024, 1024));
        let eco = 512_usize;
        for y in 0..eco {
            for x in 0..eco {
                let value = eco_map[y * eco + x];
                for dy in 0..2 {
                    let start = (y * 2 + dy) * 1024 + x * 2;
                    assert_eq!(mask[start], value, "{kind} ({x},{y}) replication");
                    assert_eq!(mask[start + 1], value, "{kind} ({x},{y}) replication");
                }
            }
        }
        let down = masks_downsample(&mask, 1024, 512).expect("downsample");
        assert_eq!(&down, eco_map, "{kind} mask downsample round-trip");
    }

    // images: PNG pass-through under images/ and imageSlots in region.toml.
    let region_toml =
        fs::read_to_string(out.join("regions/superflat/region.toml")).expect("region.toml");
    assert!(region_toml.contains("ui.thumb"), "{region_toml}");
    assert!(region_toml.contains("images/map.png"), "{region_toml}");
    assert!(
        region_toml.contains("images/loading-backdrop.png"),
        "{region_toml}"
    );
    assert!(
        region_toml.contains("images/browse-sell-sheet.png"),
        "{region_toml}"
    );
    for (role, bytes) in &fixture.images {
        let file = match role.as_str() {
            "ui.isometricMap" => "images/map.png",
            "ui.loadingBackdrop" => "images/loading-backdrop.png",
            "ui.browseSellSheet" => "images/browse-sell-sheet.png",
            "ui.thumb" => "images/thumb.png",
            other => panic!("unexpected role {other}"),
        };
        assert_eq!(
            &fs::read(out.join(file)).expect("image"),
            bytes,
            "{role} byte pass-through"
        );
    }
    // city.egb is omitted (state re-synthesized at mount).
    assert!(
        !out.join("regions/superflat/cities/superflat-city/city.egb")
            .exists()
    );
    assert!(
        !out.join("regions/superflat/cities/superflat-city/masks/ore.png")
            .exists()
    );

    // JSON report: mapped / skipped / unmapped / digests.
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
    assert_eq!(json["schema"], SCHEMA4_MIGRATE_SCHEMA);
    assert_eq!(json["region"], "superflat");
    assert_eq!(json["city"], "superflat-city");
    assert_eq!(json["templateName"], "OpenSCPHalfCoast");
    assert_eq!(json["cityUid"], 1026);
    assert_eq!(json["cityEnvironment"], "0xE11F2425");
    assert_eq!(json["regionEnvironment"], "0x6BEC5DFF");
    assert_eq!(json["rasterClass"], 1024);
    assert_eq!(
        json["digests"]["city_f0_payload_sha256"],
        CITY_F0_FLAT_5696_DIGEST
    );
    let mapped_roles: Vec<&str> = json["mapped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["role"].as_str().unwrap())
        .collect();
    assert!(
        mapped_roles.iter().any(
            |role| role.contains("terrain.png") && role.contains("per-city height.png retired")
        ),
        "{mapped_roles:?}"
    );
    assert!(
        mapped_roles.iter().any(|role| role.contains("terrain.png")),
        "{mapped_roles:?}"
    );
    assert!(
        mapped_roles.iter().any(|role| role.contains("eco.png")),
        "eco.png is mapped: {mapped_roles:?}"
    );
    let skipped: Vec<String> = json["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["reason"].as_str().unwrap().to_string())
        .collect();
    assert!(
        skipped.iter().any(|reason| reason.contains("all zero")),
        "zero deposit maps are skipped: {skipped:?}"
    );
    // Locale: the four pinned anchors are emitted with canonical keys; the unknown hash is a TODO
    // in the report and is never guessed into the locale file.
    assert_eq!(json["locale"]["tag"], "en");
    assert_eq!(json["locale"]["file"], "locale/en.toml");
    assert_eq!(
        json["locale"]["keys"]["region.superflat.name"],
        "Half Coast"
    );
    assert_eq!(
        json["locale"]["keys"]["region.superflat.description"],
        "An eight-kilometre coast with one city."
    );
    assert_eq!(
        json["locale"]["keys"]["city.superflat-city.name"],
        "East Shore"
    );
    assert_eq!(
        json["locale"]["keys"]["city.superflat-city.description"],
        "A highway crosses the eastern half."
    );
    assert_eq!(json["localeTodos"][0]["hash"], "0xdeadbeef");
    assert_eq!(json["localeTodos"][0]["value"], "Mystery Text");
    assert!(
        json["localeTodos"][0]["note"]
            .as_str()
            .unwrap()
            .contains("cannot be reversed"),
        "{:?}",
        json["localeTodos"]
    );
    assert!(
        mapped_roles
            .iter()
            .any(|role| role.contains("locale/en.toml")),
        "locale table is mapped: {mapped_roles:?}"
    );
    let locale_path = out.join("locale/en.toml");
    let locale_text = fs::read_to_string(&locale_path).expect("locale file");
    let parsed_locale = parse_locale_file(&locale_text, "locale/en.toml").expect("locale parses");
    assert_eq!(parsed_locale.len(), 4);
    assert_eq!(parsed_locale["region.superflat.name"], "Half Coast");
    assert_eq!(parsed_locale["city.superflat-city.name"], "East Shore");
    assert!(
        !locale_text.contains("Mystery Text"),
        "unknown hash value is never emitted: {locale_text}"
    );
    // Canonical keys match the keys region.toml/city.toml reference.
    let region_toml_text = fs::read_to_string(out.join("regions/superflat/region.toml")).unwrap();
    let city_toml_text =
        fs::read_to_string(out.join("regions/superflat/cities/superflat-city/city.toml")).unwrap();
    for key in parsed_locale.keys() {
        assert!(
            region_toml_text.contains(key) || city_toml_text.contains(key),
            "locale key {key} is not referenced by region.toml/city.toml"
        );
    }
    // The loader/synthesis consumes the emitted locale file into a usable locale table entry.
    let loaded = load_region_mod(&out).expect("migrated tree loads");
    let region_source = loaded
        .outcomes()
        .iter()
        .find_map(|outcome| match outcome {
            RegionOutcome::Valid(region) => Some(region.clone()),
            RegionOutcome::Rejected(_) => None,
        })
        .expect("one valid region");
    let synthesized = match synthesize_region(&out, "mod.migrated", &region_source) {
        Ok(synthesized) => synthesized,
        Err(error) if format!("{error:?}").contains("GameDataUnavailable") => {
            eprintln!(
                "SKIP: retail SimCity data is not configured; migrated-tree synthesis parity did not run"
            );
            return;
        }
        Err(error) => panic!("migrated tree synthesizes: {error:?}"),
    };
    let locale_entry = synthesized
        .plan
        .entries
        .iter()
        .find(|entry| entry.role() == "locale.en")
        .expect("synthesis emits a locale.en entry from locale/en.toml");
    let locale_payload = String::from_utf8_lossy(&locale_entry.data);
    for value in [
        "Half Coast",
        "An eight-kilometre coast with one city.",
        "East Shore",
        "A highway crosses the eastern half.",
    ] {
        assert!(
            locale_payload.contains(value),
            "locale table misses {value:?}: {locale_payload}"
        );
    }
    assert!(!locale_payload.contains("Mystery Text"));
    let unmapped: Vec<&str> = json["unmapped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["tgi"].as_str().unwrap())
        .collect();
    assert!(
        !unmapped.iter().any(|tgi| tgi.starts_with("03E421ED:")),
        "ED tiles are migrated to eco.png, not unmapped: {unmapped:?}"
    );
    assert!(
        unmapped.contains(&"00B1B104:DEADBEEF:00000001"),
        "unknown PROP entry is reported: {unmapped:?}"
    );

    // A second migration into the non-empty output is refused before any write.
    let again = convert(&[
        "migrate",
        "--mod",
        fixture.mod_dir.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(again.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&again.stderr).contains("absent or empty"),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
}
