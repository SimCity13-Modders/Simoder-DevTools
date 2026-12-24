//! Schema 4 mod inspection (`simoder-convert inspect`) through the single validator crate.
//!
//! Fixtures are real Schema 4 mod folders on disk; the validator is `simoder-mods::schema4`, so
//! rule ids, locations and messages are the loader's own. Legacy `.package` inspection is covered
//! by the existing suites and keeps its path unchanged.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use simoder_convert::{SCHEMA4_INSPECT_SCHEMA, inspect_schema4_mods};

fn write(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("fixture dir");
    }
    fs::write(path, bytes).expect("fixture file");
}

fn manifest(regions: &[&str]) -> String {
    let mut text = String::from("schemaVersion = 4\ncontract = \"simoder.region\"\n");
    for region in regions {
        text.push_str(&format!("\n[[regions]]\nname = \"{region}\"\n"));
    }
    text
}

fn region_toml(name: &str) -> String {
    format!(
        "name = \"{name}\"\n\
         levelNameKey = \"region.{name}.name\"\n\
         levelDescriptionKey = \"region.{name}.description\"\n\
         icon = \"images/icon.png\"\n\
         widthMeters = 8192\n\
         heightMeters = 8192\n\
         \n\
         [imageSlots]\n\
         \"ui.thumb\" = \"images/thumb.png\"\n\
         \"ui.isometricMap\" = \"images/map.png\"\n"
    )
}

fn city_toml(name: &str) -> String {
    format!(
        "name = \"{name}\"\n\
         nameKey = \"city.{name}.name\"\n\
         descriptionKey = \"city.{name}.description\"\n\
         icon = \"images/city.png\"\n\
         widthMeters = 8192\n\
         heightMeters = 8192\n\
         rasterWidth = 1024\n\
         rasterHeight = 1024\n\
         deposits = [\"city.deposits.coal\", \"city.deposits.ore\"]\n\
         \n\
         [rasters]\n\
         \"deposits.ore\" = 1024\n"
    )
}

fn write_region(root: &Path, region: &str, region_text: &str, city: &str, city_text: &str) {
    write(
        root,
        &format!("regions/{region}/region.toml"),
        region_text.as_bytes(),
    );
    write(
        root,
        &format!("regions/{region}/cities/{city}/city.toml"),
        city_text.as_bytes(),
    );
}

/// One valid Schema 4 mod folder with region `superflat` and city `c1`.
fn valid_mod(root: &Path, mod_name: &str) -> PathBuf {
    let dir = root.join(mod_name);
    write(&dir, "mod.toml", manifest(&["superflat"]).as_bytes());
    write_region(
        &dir,
        "superflat",
        &region_toml("superflat"),
        "c1",
        &city_toml("c1"),
    );
    dir
}

fn convert(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_simoder-convert"))
        .args(args)
        .output()
        .expect("simoder-convert runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_valid_schema4_mod_is_inspected_without_a_vanilla_reference_and_exits_zero() {
    let root = tempfile::tempdir().expect("temp dir");
    let dir = valid_mod(root.path(), "simoder.small");
    let report_path = root.path().join("schema4-report.json");
    let output = convert(&[
        "inspect",
        "--mods",
        dir.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert!(
        output.status.success(),
        "valid mod exits 0: status {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        stdout(&output),
        stderr(&output)
    );

    let text = stdout(&output);
    for needle in [
        "schema4: validator simoder-mods::schema4 (role dictionary v1), mods: 1",
        "region 'superflat': valid (8192x8192 m, roles=[",
        "city 'c1': 8192x8192 m, raster class 1024x1024, profile side=8192 eco=512 f0=1024 physics=1024 control=4096 layer=quality",
        "deposits=[city.deposits.coal:0x",
        "rasters=[deposits.ore=1024]",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
    for role in [
        "city.deposits.coal",
        "city.deposits.ore",
        "deposits.ore",
        "ui.thumb",
        "ui.isometricMap",
    ] {
        assert!(
            text.contains(role),
            "dictionary role {role:?} missing from the report:\n{text}"
        );
    }

    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(&report_path).expect("report written")).expect("json");
    assert_eq!(json["schema"], SCHEMA4_INSPECT_SCHEMA);
    assert_eq!(json["validator"], "simoder-mods::schema4");
    assert_eq!(json["roleDictionaryVersion"], 1);
    let module = &json["mods"][0];
    assert_eq!(module["modName"], "simoder.small");
    assert_eq!(module["valid"], true);
    assert_eq!(module["schemaVersion"], 4);
    assert_eq!(module["contract"], "simoder.region");
    assert_eq!(module["declaredRegions"], serde_json::json!(["superflat"]));
    assert!(module["error"].is_null());
    let region = &module["regions"][0];
    assert_eq!(region["region"], "superflat");
    assert_eq!(region["valid"], true);
    assert_eq!(region["widthMeters"], 8192);
    assert!(region["error"].is_null());
    let city = &region["cities"][0];
    assert_eq!(city["name"], "c1");
    assert_eq!(city["widthMeters"], 8192);
    assert_eq!(city["rasterWidth"], 1024);
    assert_eq!(city["rasterHeight"], 1024);
    assert_eq!(city["profile"]["sideMeters"], 8192);
    assert_eq!(city["profile"]["ecoSide"], 512);
    assert_eq!(city["profile"]["f0Side"], 1024);
    assert_eq!(city["profile"]["physicsFace"], 1024);
    assert_eq!(city["profile"]["controlRtSide"], 4096);
    assert_eq!(city["profile"]["layerVariant"], "quality");
    assert_eq!(city["rasters"]["deposits.ore"], 1024);
    let deposit_roles: Vec<&str> = city["deposits"]
        .as_array()
        .expect("deposits array")
        .iter()
        .map(|deposit| deposit["role"].as_str().expect("role"))
        .collect();
    assert_eq!(deposit_roles, ["city.deposits.coal", "city.deposits.ore"]);
    assert!(
        city["deposits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|deposit| deposit["instance"].as_str().unwrap().starts_with("0x"))
    );
    let roles: Vec<&str> = city["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .map(|role| role.as_str().expect("role"))
        .collect();
    assert_eq!(
        roles,
        ["city.deposits.coal", "city.deposits.ore", "deposits.ore"]
    );
}

#[test]
fn rejected_regions_report_the_validator_rule_ids_and_exit_one() {
    let root = tempfile::tempdir().expect("temp dir");
    let dir = root.path().join("simoder.rules");
    write(
        &dir,
        "mod.toml",
        manifest(&["alpha", "beta", "gamma", "delta"]).as_bytes(),
    );
    write_region(
        &dir,
        "alpha",
        &region_toml("alpha"),
        "city-a",
        &city_toml("city-a"),
    );
    // Bad raster class: 1000 is not a supported class / not the 1024 class the 8 km ladder needs.
    write_region(
        &dir,
        "beta",
        &region_toml("beta"),
        "city-b",
        &city_toml("city-b")
            .replace("rasterWidth = 1024", "rasterWidth = 1000")
            .replace("rasterHeight = 1024", "rasterHeight = 1000"),
    );
    // Unknown role in the deposits list.
    write_region(
        &dir,
        "gamma",
        &region_toml("gamma"),
        "city-g",
        &city_toml("city-g").replace(
            "deposits = [\"city.deposits.coal\", \"city.deposits.ore\"]",
            "deposits = [\"city.deposits.gold\"]",
        ),
    );
    // Unknown top-level field in city.toml (`deny_unknown_fields`).
    write_region(
        &dir,
        "delta",
        &region_toml("delta"),
        "city-d",
        &format!("mystery = 1\n{}", city_toml("city-d")),
    );
    let report_path = root.path().join("report.json");
    let output = convert(&[
        "inspect",
        "--mods",
        dir.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1), "any rejected region exits 1");
    let text = stdout(&output);
    for needle in [
        "region 'alpha': valid",
        "region 'beta': rejected [bad-raster-class]",
        "region 'delta': rejected [unknown-field]",
        "region 'gamma': rejected [unknown-role]",
        "mod error:",
    ] {
        assert!(
            if needle == "mod error:" {
                !text.contains(needle)
            } else {
                text.contains(needle)
            },
            "unexpected report for {needle:?}:\n{text}"
        );
    }
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
    let module = &json["mods"][0];
    assert_eq!(module["valid"], false);
    assert!(module["error"].is_null());
    let regions = module["regions"].as_array().expect("regions");
    let by_name = |name: &str| {
        regions
            .iter()
            .find(|region| region["region"] == name)
            .unwrap_or_else(|| panic!("region {name}"))
    };
    assert_eq!(by_name("alpha")["valid"], true);
    assert_eq!(by_name("beta")["valid"], false);
    assert_eq!(by_name("beta")["error"]["rule"], "bad-raster-class");
    assert!(
        by_name("beta")["error"]["location"]
            .as_str()
            .unwrap()
            .contains("city.toml"),
        "{}",
        by_name("beta")["error"]["location"]
    );
    assert!(
        !by_name("beta")["error"]["message"]
            .as_str()
            .unwrap()
            .is_empty()
    );
    assert_eq!(by_name("delta")["error"]["rule"], "unknown-field");
    assert_eq!(by_name("gamma")["error"]["rule"], "unknown-role");
    // Lexical order of region outcomes is the validator's deterministic order.
    let order: Vec<&str> = regions
        .iter()
        .map(|region| region["region"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["alpha", "beta", "delta", "gamma"]);

    // The library entry point reports the same thing the CLI prints.
    let report = inspect_schema4_mods(&[dir]);
    assert!(!report.is_valid());
    assert_eq!(report.mods[0].regions.len(), 4);
}

#[test]
fn mod_level_refusals_report_their_rule_and_exit_one() {
    let root = tempfile::tempdir().expect("temp dir");

    // A `.package` container anywhere in a Schema 4 mod is refused mod-wide.
    let package_dir = valid_mod(root.path(), "simoder.package");
    write(
        &package_dir,
        "assets/extra.package",
        b"not even a real package",
    );
    let report_path = root.path().join("package-report.json");
    let output = convert(&[
        "inspect",
        "--mods",
        package_dir.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
    let module = &json["mods"][0];
    assert_eq!(module["valid"], false);
    assert_eq!(module["error"]["rule"], "disallowed-container");
    assert_eq!(module["error"]["location"], "assets/extra.package");
    assert_eq!(module["regions"], serde_json::json!([]));
    assert!(stdout(&output).contains("mod error: [disallowed-container] assets/extra.package"));

    // A lone legacy `region.toon` folder has no Schema 4 accept path; the migration hint is shown.
    let legacy_dir = root.path().join("simoder.legacy");
    write(
        &legacy_dir,
        "region.toon",
        b"region:\n  id: superflat\npreferredSlot: 9\n",
    );
    let report_path = root.path().join("legacy-report.json");
    let output = convert(&[
        "inspect",
        "--mods",
        legacy_dir.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
    let module = &json["mods"][0];
    assert_eq!(module["error"]["rule"], "legacy-schema");
    assert_eq!(module["error"]["location"], "region.toon");
    let message = module["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("migration") && message.contains("region.toon"),
        "{message}"
    );
    assert!(stdout(&output).contains("mod error: [legacy-schema] region.toon"));

    // A schema-2 manifest without an authored package is also reported as legacy-schema.
    let schema2_dir = root.path().join("simoder.schema2");
    write(
        &schema2_dir,
        "mod.toml",
        b"schemaVersion = 2\nformat = \"simoder.authoring\"\n\n[metadata]\nid = \"simoder.superflat-region\"\nname = \"SuperFlat Region\"\nversion = \"0.1.0-alpha\"\n",
    );
    let report = inspect_schema4_mods(&[schema2_dir]);
    assert!(!report.is_valid());
    assert_eq!(
        report.mods[0].error.as_ref().expect("mod error").rule,
        "legacy-schema"
    );
}

#[test]
fn mixing_legacy_packages_and_schema4_folders_or_omitting_vanilla_is_a_usage_error() {
    let root = tempfile::tempdir().expect("temp dir");
    let schema4 = valid_mod(root.path(), "simoder.mixed");
    let legacy_package = root.path().join("legacy.package");
    fs::write(&legacy_package, b"DBPF").expect("legacy package fixture");

    // Mixed inputs are refused before any work (exit 2): run inspect separately for each kind.
    let mixed = convert(&[
        "inspect",
        "--mods",
        legacy_package.to_str().unwrap(),
        "--mods",
        schema4.to_str().unwrap(),
    ]);
    assert_eq!(mixed.status.code(), Some(2), "stderr: {}", stderr(&mixed));
    let mixed_err = stderr(&mixed);
    assert!(
        mixed_err.contains("Schema 4") && mixed_err.contains("run inspect separately"),
        "{mixed_err}"
    );

    // Legacy `.package` inputs still require --vanilla (exit 2, unchanged).
    let no_vanilla = convert(&["inspect", "--mods", legacy_package.to_str().unwrap()]);
    assert_eq!(
        no_vanilla.status.code(),
        Some(2),
        "stderr: {}",
        stderr(&no_vanilla)
    );
    assert!(
        stderr(&no_vanilla).contains("--vanilla"),
        "{}",
        stderr(&no_vanilla)
    );

    // Schema 4-only inspection never requires --vanilla.
    let schema4_only = convert(&["inspect", "--mods", schema4.to_str().unwrap()]);
    assert!(schema4_only.status.success(), "{}", stderr(&schema4_only));
}
