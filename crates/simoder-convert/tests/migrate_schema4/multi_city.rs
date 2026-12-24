//! Two-city legacy mod migration: both cities, deposits, locale and JSON report anchors.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use simoder_convert::{inspect_schema4_mod, migrate_legacy_region_mod};
use simoder_formats::{ResourceId, build_resource_overlay};
use simoder_mods::schema4::{
    CITY_F0_ANCHOR_CLASS_PX, DepositLayerMasks, REGION_FIELD_PX, StateHeader, city_f0_payload,
    city_state_maps, ed_instances, ed_tile_bytes, encode_state_prefix, f0_pyramid, fnv1_name_hash,
    gzip_state, parse_locale_file, region_state_maps,
};

use super::common::*;

const CITY_B_ENV: u32 = 0xE11F_2426;

/// Build a two-city legacy region mod (`city-a` env `0xE11F2425`, `city-b` env `0xE11F2426`):
/// distinct per-city F0 heights (flat 5696 / flat 6000), city-a has coal only, city-b has ore only,
/// metadata uids 1026/1027, the four pinned locale anchors, region F0/state + UI images.
fn build_multi_city_fixture(root: &Path, include_city_b_f0: bool) -> (PathBuf, Vec<u8>, Vec<u8>) {
    let mod_dir = root.join("legacy-multi");
    write(
        &mod_dir,
        "region.toon",
        b"region:\n  id: superflat\n  resources[1]: assets/legacy.package\n  city[2]{box,environment,sideMeters,controlRtSide}:\n    city-a,3776914469,8192,2048\n    city-b,3776914470,8192,2048\npreferredSlot: 9\n",
    );

    let class = CITY_F0_ANCHOR_CLASS_PX;
    let payload_a = city_f0_payload(&vec![5696_u16; (class * class) as usize], class).unwrap();
    let payload_b = city_f0_payload(&vec![6000_u16; (class * class) as usize], class).unwrap();

    let field: Vec<u16> = (0..REGION_FIELD_PX * REGION_FIELD_PX)
        .map(|index| 5696 + ((index / REGION_FIELD_PX + index % REGION_FIELD_PX) % 2000) as u16)
        .collect();
    let pyramid = f0_pyramid(&field).unwrap();
    let mut tile_payloads = BTreeMap::new();
    for tile in &pyramid.tiles {
        tile_payloads.insert(tile.instance, tile.bytes.clone());
    }

    let eco = 512_usize;
    let zero = vec![0_u16; eco * eco];
    let mut coal = vec![0_u16; eco * eco];
    for (index, value) in coal.iter_mut().enumerate() {
        if index % 97 == 0 {
            *value = 200;
        }
    }
    let mut ore = vec![0_u16; eco * eco];
    for (index, value) in ore.iter_mut().enumerate() {
        if index % 101 == 0 {
            *value = 77;
        }
    }
    let maps_a = city_state_maps(
        eco as u32,
        &DepositLayerMasks {
            coal: Some(&coal),
            ore: Some(&zero),
            oil: Some(&zero),
            water: Some(&zero),
        },
    )
    .unwrap();
    let maps_b = city_state_maps(
        eco as u32,
        &DepositLayerMasks {
            coal: Some(&zero),
            ore: Some(&ore),
            oil: Some(&zero),
            water: Some(&zero),
        },
    )
    .unwrap();
    let state_a = gzip_state(&encode_state_prefix(&StateHeader::shipped_city(), &maps_a).unwrap());
    let state_b = gzip_state(
        &encode_state_prefix(
            &StateHeader {
                environment: CITY_B_ENV,
                ..StateHeader::shipped_city()
            },
            &maps_b,
        )
        .unwrap(),
    );
    let region_state = gzip_state(
        &encode_state_prefix(&StateHeader::shipped_region(), &region_state_maps()).unwrap(),
    );

    let metadata = br#"{"name":"OpenSCPHalfCoast","key":"2012907934","map":{"cities":[{"uid":"1026","x":0,"y":0,"z":-870},{"uid":"1027","x":1,"y":0,"z":-870}],"greatWorks":[]}}"#;
    let mut entries: Vec<(ResourceId, Vec<u8>)> = Vec::new();
    let mut push = |type_id: u32, group: u32, instance: u32, data: Vec<u8>| {
        entries.push((
            ResourceId {
                type_id,
                group,
                instance,
            },
            data,
        ));
    };
    push(0x0A98_EAF0, 0x77FA_899E, 0x4529_F96F, metadata.to_vec());
    push(0x03E4_21F0, CITY_ENV, 0x8238_C400, payload_a.clone());
    if include_city_b_f0 {
        push(0x03E4_21F0, CITY_B_ENV, 0x8238_C401, payload_b.clone());
    }
    for (instance, bytes) in &tile_payloads {
        push(0x03E4_21F0, REGION_ENV, *instance, bytes.clone());
    }
    for (_, _, _, instance) in ed_instances() {
        push(0x03E4_21ED, REGION_ENV, instance, ed_tile_bytes());
    }
    push(0x0806_8AED, 0x77FA_899E, 0x031B_DB87, state_a);
    push(0x0806_8AED, 0x77FA_899E, 0x031B_DB88, state_b);
    push(0x0806_8AED, 0x77FA_899E, 0x7439_CB9C, region_state);
    let image_rules = [
        "OpenSCPHalfCoast_IsometricMap",
        "OpenSCPHalfCoast_LoadingBackDrop",
        "BrowseSellSheet_OpenSCPHalfCoast",
        "thumb-OpenSCPHalfCoast",
    ];
    for rule in image_rules {
        push(0x2F7D_0004, 0, fnv1_name_hash(rule), tiny_png(1));
    }
    push(
        0x0A98_EAF0,
        0x02FA_BF01,
        0x477A_301C,
        "\u{feff}{\r\n    \"0x384614f4\": \"Half Coast\",\r\n    \"0x2d9fdcc1\": \"An eight-kilometre coast with one city.\",\r\n    \"0x944da9f3\": \"East Shore\",\r\n    \"0xffed1a1c\": \"A highway crosses the eastern half.\"\r\n}\r\n"
            .as_bytes()
            .to_vec(),
    );
    push(0x00B1_B104, 0xDEAD_BEEF, 0x0000_0002, b"prop".to_vec());

    let package = build_resource_overlay(&entries).expect("multi overlay builds");
    write(&mod_dir, "assets/legacy.package", &package);
    (mod_dir, payload_a, payload_b)
}

#[test]
fn a_two_city_legacy_mod_migrates_both_cities_and_fails_closed_on_missing_f0() {
    let root = tempfile::tempdir().expect("temp dir");
    let (mod_dir, _payload_a, _payload_b) = build_multi_city_fixture(root.path(), true);
    let out = root.path().join("multi-tree");
    let report_path = root.path().join("multi-report.json");
    let output = convert(&[
        "migrate",
        "--mod",
        mod_dir.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert!(
        output.status.success(),
        "multi-city migration succeeds: status {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // The migrated tree carries both cities and passes the single validator.
    let inspection = inspect_schema4_mod(&out);
    assert!(inspection.valid, "{inspection:?}");
    let region = &inspection.regions[0];
    assert_eq!(region.region, "superflat");
    assert_eq!(region.width_meters, Some(8192));
    let names: Vec<&str> = region
        .cities
        .iter()
        .map(|city| city.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["city-a", "city-b"],
        "both cities, lexical validator order"
    );
    let city_a = &region.cities[0];
    let city_b = &region.cities[1];
    assert_eq!(
        city_a
            .deposits
            .iter()
            .map(|d| d.role.as_str())
            .collect::<Vec<_>>(),
        ["city.deposits.coal"]
    );
    assert_eq!(
        city_b
            .deposits
            .iter()
            .map(|d| d.role.as_str())
            .collect::<Vec<_>>(),
        ["city.deposits.ore"]
    );
    assert!(
        city_a.rasters.is_empty(),
        "R6c retires terrain.height; city F0 derives from terrain.png"
    );
    assert_eq!(
        city_b
            .rasters
            .iter()
            .map(|(role, side)| (role.as_str(), *side))
            .collect::<Vec<_>>(),
        [("deposits.ore", 1024)]
    );

    // R6c: per-city height.png is retired; city F0 derives from region terrain.png.
    for city in ["city-a", "city-b"] {
        assert!(
            !out.join(format!("regions/superflat/cities/{city}/height.png"))
                .exists(),
            "{city}: per-city height.png is retired"
        );
    }
    // Per-city masks: each city has only its own non-zero deposit mask.
    let masks_a: Vec<String> = fs::read_dir(out.join("regions/superflat/cities/city-a/masks"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let masks_b: Vec<String> = fs::read_dir(out.join("regions/superflat/cities/city-b/masks"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(masks_a, ["coal.png"], "{masks_a:?}");
    assert_eq!(masks_b, ["ore.png"], "{masks_b:?}");
    // The pinned locale anchors map the region + first city canonical keys.
    let locale_text = fs::read_to_string(out.join("locale/en.toml")).expect("multi locale");
    let locale = parse_locale_file(&locale_text, "locale/en.toml").unwrap();
    assert_eq!(locale.len(), 4);
    assert_eq!(locale["region.superflat.name"], "Half Coast");
    assert_eq!(locale["city.city-a.name"], "East Shore");
    // Locale keys of all cities remain consistent with the emitted TOML.
    let city_b_toml =
        fs::read_to_string(out.join("regions/superflat/cities/city-b/city.toml")).unwrap();
    assert!(
        city_b_toml.contains("city.city-b.name") && city_b_toml.contains("city.city-b.description")
    );

    // JSON report: cities in declaration order with their legacy environments, uids and F0 anchors.
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
    let cities = json["cities"].as_array().expect("cities array");
    assert_eq!(cities.len(), 2);
    assert_eq!(cities[0]["name"], "city-a");
    assert_eq!(cities[0]["legacyEnvironment"], "0xE11F2425");
    assert_eq!(cities[0]["cityUid"], 1026);
    assert_eq!(cities[0]["f0Instance"], "8238C400");
    assert_eq!(
        cities[0]["deposits"],
        serde_json::json!(["city.deposits.coal"])
    );
    assert_eq!(cities[1]["name"], "city-b");
    assert_eq!(cities[1]["legacyEnvironment"], "0xE11F2426");
    assert_eq!(cities[1]["cityUid"], 1027);
    assert_eq!(cities[1]["f0Instance"], "8238C401");
    assert_eq!(
        cities[1]["deposits"],
        serde_json::json!(["city.deposits.ore"])
    );
    assert_eq!(
        json["cityUid"], 1026,
        "top-level single-city anchors keep the first city"
    );
    assert_eq!(json["locale"]["keys"]["city.city-a.name"], "East Shore");

    // Fail closed when one city's F0 entry is missing: the error names the city and its group.
    let root2 = tempfile::tempdir().expect("temp dir");
    let (mod_dir2, _, _) = build_multi_city_fixture(root2.path(), false);
    let out2 = root2.path().join("multi-tree-broken");
    let error = migrate_legacy_region_mod(&mod_dir2, &out2).expect_err("missing city-b F0");
    let message = error.to_string();
    assert!(
        message.contains("city F0 height 03E421F0:E11F2426:* missing for city 'city-b'"),
        "{message}"
    );
    assert!(
        !out2.join("mod.toml").exists(),
        "no tree is written on failure"
    );
}
