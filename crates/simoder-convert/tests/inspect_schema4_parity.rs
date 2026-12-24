//! CLI ↔ validator findings parity.
//!
//! The shared fixture shapes (valid, retail collision, malformed manifest, bad raster class,
//! undeclared deposit mask, disallowed container, legacy `region.toon`, unknown role, mixed
//! valid+invalid) are run twice: directly through the single validator
//! (`simoder_mods::schema4::load_region_mod`) and through the CLI
//! (`simoder-convert inspect --mods <dir> --json <report>`, schema
//! `simoder.convert.schema4-inspect.v1`). Rule id, location, message, ordering, validity and exit
//! code must be identical — the CLI adds formatting, never rules.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use simoder_mods::schema4::{RegionOutcome, load_region_mod};

const SCHEMA: &str = "simoder.convert.schema4-inspect.v1";

type Finding = (String, String, String);

#[derive(Debug, PartialEq, Eq)]
struct Findings {
    mod_error: Option<Finding>,
    regions: Vec<(String, Option<Finding>)>,
}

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
         \"ui.thumb\" = \"images/thumb.png\"\n"
    )
}

fn city_toml(name: &str) -> String {
    format!(
        "name = \"{name}\"\n\
         nameKey = \"city.{name}.name\"\n\
         descriptionKey = \"city.{name}.description\"\n\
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

fn valid_mod(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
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

/// Valid lossless 16-bit greyscale PNG (zero words) for the undeclared-mask fixture.
fn l16_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().expect("png header");
        let row = vec![0_u8; (width as usize) * 2];
        let data = row.repeat(height as usize);
        writer.write_image_data(&data).expect("png data");
    }
    bytes
}

fn validator_findings(dir: &Path) -> (Findings, bool) {
    match load_region_mod(dir) {
        Err(error) => (
            Findings {
                mod_error: Some((
                    error.rule().as_str().to_string(),
                    error.location().to_string(),
                    error.message().to_string(),
                )),
                regions: Vec::new(),
            },
            false,
        ),
        Ok(loaded) => {
            let mut regions = Vec::new();
            let mut valid = true;
            for outcome in loaded.outcomes() {
                match outcome {
                    RegionOutcome::Valid(region) => regions.push((region.name.clone(), None)),
                    RegionOutcome::Rejected(rejection) => {
                        valid = false;
                        regions.push((
                            rejection.region().to_string(),
                            Some((
                                rejection.rule().as_str().to_string(),
                                rejection.location().to_string(),
                                rejection.message().to_string(),
                            )),
                        ));
                    }
                }
            }
            (
                Findings {
                    mod_error: None,
                    regions,
                },
                valid,
            )
        }
    }
}

fn cli_findings(dir: &Path, report: &Path) -> (Findings, bool, i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_simoder-convert"))
        .args([
            "inspect",
            "--mods",
            dir.to_str().expect("utf-8 fixture path"),
            "--json",
            report.to_str().expect("utf-8 report path"),
        ])
        .output()
        .expect("simoder-convert runs");
    let code = output.status.code().expect("exit code");
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(report).expect("report written")).expect("report json");
    assert_eq!(json["schema"], SCHEMA, "inspect report schema");
    let module = &json["mods"][0];
    let finding = |value: &serde_json::Value| -> Option<Finding> {
        if value.is_null() {
            None
        } else {
            Some((
                value["rule"].as_str().expect("rule").to_string(),
                value["location"].as_str().expect("location").to_string(),
                value["message"].as_str().expect("message").to_string(),
            ))
        }
    };
    let mod_error = finding(&module["error"]);
    let regions = module["regions"]
        .as_array()
        .expect("regions array")
        .iter()
        .map(|region| {
            (
                region["region"].as_str().expect("region name").to_string(),
                finding(&region["error"]),
            )
        })
        .collect();
    let valid = module["valid"].as_bool().expect("valid flag");
    (Findings { mod_error, regions }, valid, code)
}

/// Run both surfaces on one fixture and assert identical findings/validity/exit code.
fn assert_parity(root: &Path, dir: &Path) {
    let (validator, validator_valid) = validator_findings(dir);
    let report = root.join("report.json");
    let (cli, cli_valid, cli_code) = cli_findings(dir, &report);
    let label = dir.file_name().expect("fixture name").to_string_lossy();
    assert_eq!(
        cli, validator,
        "{label}: CLI findings differ from the validator"
    );
    assert_eq!(cli_valid, validator_valid, "{label}: validity differs");
    let expected_code = if validator_valid { 0 } else { 1 };
    assert_eq!(
        cli_code, expected_code,
        "{label}: exit code must be {expected_code}"
    );
}

#[test]
fn cli_and_validator_report_identical_findings_for_shared_fixtures() {
    let root = tempfile::tempdir().expect("temp dir");

    // 1. valid.
    let valid = valid_mod(root.path(), "valid");
    assert_parity(root.path(), &valid);

    // 2. retail-name collision.
    let retail = root.path().join("retail-collision");
    write(&retail, "mod.toml", manifest(&["granite-lake"]).as_bytes());
    write_region(
        &retail,
        "granite-lake",
        &region_toml("granite-lake"),
        "c1",
        &city_toml("c1"),
    );
    assert_parity(root.path(), &retail);
    assert_eq!(
        validator_findings(&retail).0.regions[0]
            .1
            .as_ref()
            .unwrap()
            .0,
        "retail-name-collision"
    );

    // 3. malformed manifest (mod-level).
    let malformed = root.path().join("malformed-manifest");
    write(
        &malformed,
        "mod.toml",
        b"schemaVersion = 4\ncontract = [broken\n",
    );
    assert_parity(root.path(), &malformed);
    assert_eq!(
        validator_findings(&malformed).0.mod_error.unwrap().0,
        "invalid-manifest"
    );

    // 4. bad raster class.
    let bad_class = valid_mod(root.path(), "bad-raster-class");
    write_region(
        &bad_class,
        "superflat",
        &region_toml("superflat"),
        "c1",
        &city_toml("c1")
            .replace("rasterWidth = 1024", "rasterWidth = 1000")
            .replace("rasterHeight = 1024", "rasterHeight = 1000"),
    );
    assert_parity(root.path(), &bad_class);
    assert_eq!(
        validator_findings(&bad_class).0.regions[0]
            .1
            .as_ref()
            .unwrap()
            .0,
        "bad-raster-class"
    );

    // 5. undeclared deposit mask.
    let mask = valid_mod(root.path(), "undeclared-mask");
    write_region(
        &mask,
        "superflat",
        &region_toml("superflat"),
        "c1",
        &city_toml("c1").replace(
            "deposits = [\"city.deposits.coal\", \"city.deposits.ore\"]",
            "deposits = [\"city.deposits.coal\"]",
        ),
    );
    write(
        &mask,
        "regions/superflat/cities/c1/masks/ore.png",
        &l16_png(1024, 1024),
    );
    assert_parity(root.path(), &mask);
    assert_eq!(
        validator_findings(&mask).0.regions[0].1.as_ref().unwrap().0,
        "deposit-mask-undeclared"
    );

    // 6. disallowed container (mod-level).
    let container = valid_mod(root.path(), "disallowed-container");
    write(&container, "assets/extra.package", b"DBPF\x00\x00\x00\x00");
    assert_parity(root.path(), &container);
    assert_eq!(
        validator_findings(&container).0.mod_error.unwrap().0,
        "disallowed-container"
    );

    // 7. legacy schema-2 region.toon layout (mod-level).
    let legacy = root.path().join("legacy-schema");
    write(&legacy, "region.toon", b"name = \"superflat\"\n");
    assert_parity(root.path(), &legacy);
    assert_eq!(
        validator_findings(&legacy).0.mod_error.unwrap().0,
        "legacy-schema"
    );

    // 8. unknown role (region-level).
    let role = valid_mod(root.path(), "unknown-role");
    write_region(
        &role,
        "superflat",
        &region_toml("superflat"),
        "c1",
        &city_toml("c1").replace(
            "deposits = [\"city.deposits.coal\", \"city.deposits.ore\"]",
            "deposits = [\"city.deposits.gold\"]",
        ),
    );
    assert_parity(root.path(), &role);
    assert_eq!(
        validator_findings(&role).0.regions[0].1.as_ref().unwrap().0,
        "unknown-role"
    );

    // 9. mixed valid + invalid regions in one mod keep identical lexical order and findings.
    let mixed = root.path().join("mixed");
    write(&mixed, "mod.toml", manifest(&["alpha", "beta"]).as_bytes());
    write_region(
        &mixed,
        "alpha",
        &region_toml("alpha"),
        "c1",
        &city_toml("c1"),
    );
    write_region(
        &mixed,
        "beta",
        &region_toml("beta"),
        "c2",
        &city_toml("c2")
            .replace("rasterWidth = 1024", "rasterWidth = 1000")
            .replace("rasterHeight = 1024", "rasterHeight = 1000"),
    );
    assert_parity(root.path(), &mixed);
    let (findings, valid) = validator_findings(&mixed);
    assert!(!valid);
    assert_eq!(
        findings.regions,
        vec![
            ("alpha".to_string(), None),
            (
                "beta".to_string(),
                Some((
                    "bad-raster-class".to_string(),
                    "regions/beta/cities/c2/city.toml:rasterWidth".to_string(),
                    findings.regions[1].1.as_ref().unwrap().2.clone(),
                )),
            ),
        ]
    );
}
