//! Host-side MCP protocol + three-surface parity tests for `simoder-authoring-mcp`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use simoder_authoring_mcp::{TOOL_REGION_VALIDATE, handle_line, serve, validate_region_mod};
use simoder_convert::inspect_schema4_mods;
use simoder_mods::schema4::{RegionOutcome, load_region_mod};

// --- shared parity fixtures (same shapes as Simoder's schema4_rule_matrix and convert's parity) ---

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

fn l16_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().expect("png header");
        let row = vec![0_u8; (width as usize) * 2];
        writer
            .write_image_data(&row.repeat(height as usize))
            .expect("png data");
    }
    bytes
}

type Finding = (String, String, String);

/// One fixture: directory + expected top-level validity.
struct Fixture {
    name: &'static str,
    dir: PathBuf,
}

/// Build the shared fixture set: valid, malformed manifest, retail collision, bad raster class,
/// undeclared mask, disallowed container, mixed valid+invalid.
fn fixtures(root: &Path) -> Vec<Fixture> {
    let mut out = Vec::new();

    out.push(Fixture {
        name: "valid",
        dir: valid_mod(root, "valid"),
    });

    let malformed = root.join("malformed-manifest");
    write(
        &malformed,
        "mod.toml",
        b"schemaVersion = 4\ncontract = [broken\n",
    );
    out.push(Fixture {
        name: "malformed-manifest",
        dir: malformed,
    });

    let retail = root.join("retail-collision");
    write(&retail, "mod.toml", manifest(&["granite-lake"]).as_bytes());
    write_region(
        &retail,
        "granite-lake",
        &region_toml("granite-lake"),
        "c1",
        &city_toml("c1"),
    );
    out.push(Fixture {
        name: "retail-collision",
        dir: retail,
    });

    let bad_class = valid_mod(root, "bad-raster-class");
    write_region(
        &bad_class,
        "superflat",
        &region_toml("superflat"),
        "c1",
        &city_toml("c1")
            .replace("rasterWidth = 1024", "rasterWidth = 1000")
            .replace("rasterHeight = 1024", "rasterHeight = 1000"),
    );
    out.push(Fixture {
        name: "bad-raster-class",
        dir: bad_class,
    });

    let mask = valid_mod(root, "undeclared-mask");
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
        "regions/superflat/cities/c1/masks/ore.raster",
        &l16_png(1024, 1024),
    );
    out.push(Fixture {
        name: "undeclared-mask",
        dir: mask,
    });

    let container = valid_mod(root, "disallowed-container");
    write(&container, "assets/extra.package", b"DBPF\x00\x00\x00\x00");
    out.push(Fixture {
        name: "disallowed-container",
        dir: container,
    });

    let mixed = root.join("mixed");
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
    out.push(Fixture {
        name: "mixed",
        dir: mixed,
    });

    out
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, current: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(current).expect("read dir") {
            let entry = entry.expect("entry");
            let path = entry.path();
            if entry.file_type().expect("file type").is_dir() {
                walk(base, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                    fs::read(&path).expect("read file"),
                );
            }
        }
    }
    walk(root, root, &mut out);
    out
}

/// Map one MCP/inspect report JSON to `(mod_error, region findings in order)`, and compare it
/// against the single validator (`load_region_mod`) for `dir`.
fn assert_findings_match_validator(dir: &Path, report: &Value) {
    let module = &report["mods"][0];
    let region_reports = module["regions"].as_array().expect("regions array");
    match load_region_mod(dir) {
        Err(error) => {
            assert_eq!(module["valid"], false);
            assert_eq!(module["error"]["rule"], error.rule().as_str());
            assert_eq!(module["error"]["location"], error.location());
            assert_eq!(module["error"]["message"], error.message());
            assert!(
                region_reports.is_empty(),
                "mod-level failure has no region outcomes"
            );
        }
        Ok(loaded) => {
            assert!(
                module["error"].is_null(),
                "unexpected mod-level error: {:?}",
                module["error"]
            );
            let mut expected_regions: Vec<(String, Option<Finding>)> = Vec::new();
            let mut all_valid = true;
            for outcome in loaded.outcomes() {
                match outcome {
                    RegionOutcome::Valid(region) => {
                        expected_regions.push((region.name.clone(), None));
                    }
                    RegionOutcome::Rejected(rejection) => {
                        all_valid = false;
                        expected_regions.push((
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
            assert_eq!(module["valid"], all_valid);
            assert_eq!(
                region_reports.len(),
                expected_regions.len(),
                "region outcome count/order"
            );
            for (report_region, (name, finding)) in region_reports.iter().zip(&expected_regions) {
                assert_eq!(report_region["region"], name.as_str(), "region name/order");
                match finding {
                    None => {
                        assert_eq!(report_region["valid"], true);
                        assert!(
                            report_region["error"].is_null(),
                            "valid region carries no error"
                        );
                    }
                    Some((rule, location, message)) => {
                        assert_eq!(report_region["valid"], false);
                        assert_eq!(report_region["error"]["rule"], rule.as_str());
                        assert_eq!(report_region["error"]["location"], location.as_str());
                        assert_eq!(report_region["error"]["message"], message.as_str());
                    }
                }
            }
        }
    }
}

fn without_valid(report: &Value) -> Value {
    let mut clone = report.clone();
    if let Some(object) = clone.as_object_mut() {
        object.remove("valid");
    }
    clone
}

// --- in-process protocol + parity tests ---------------------------------------------------------

#[test]
fn region_validate_matches_validator_and_inspect_contract_for_shared_fixtures() {
    let root = tempfile::tempdir().expect("temp dir");
    for fixture in fixtures(root.path()) {
        let before = snapshot(&fixture.dir);
        let outcome = validate_region_mod(&fixture.dir)
            .unwrap_or_else(|error| panic!("{}: {error}", fixture.name));
        // No arbitrary writes: the read-only tool leaves the mod tree byte-identical.
        assert_eq!(
            snapshot(&fixture.dir),
            before,
            "{}: tool modified the mod tree",
            fixture.name
        );

        // Same report contract as `simoder-convert inspect --json` (same mapping + same validator).
        let report = inspect_schema4_mods(std::slice::from_ref(&fixture.dir));
        let expected = serde_json::to_value(&report).expect("report json");
        assert_eq!(
            without_valid(&outcome.json),
            expected,
            "{}: inspect JSON contract",
            fixture.name
        );
        assert_eq!(
            outcome.valid,
            report.is_valid(),
            "{}: top-level valid",
            fixture.name
        );
        assert_eq!(outcome.json["valid"], outcome.valid);
        assert_eq!(outcome.json["schema"], "simoder.convert.schema4-inspect.v1");
        assert_eq!(outcome.json["validator"], "simoder-mods::schema4");
        assert_findings_match_validator(&fixture.dir, &outcome.json);
    }
}

#[test]
fn in_process_protocol_handles_handshake_tools_and_errors() {
    // Handshake.
    let init = handle_line(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }
    }).to_string()).expect("initialize response");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        init["result"]["serverInfo"]["name"],
        "simoder-authoring-mcp"
    );
    assert!(init["result"]["capabilities"]["tools"].is_object());

    // Notifications (no id) produce no response, including notifications/initialized.
    assert!(
        handle_line(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string())
            .is_none()
    );
    assert!(handle_line("").is_none());
    assert!(handle_line("   ").is_none());

    // ping.
    let ping = handle_line(&json!({"jsonrpc":"2.0","id":"p","method":"ping"}).to_string()).unwrap();
    assert_eq!(ping["id"], "p");
    assert_eq!(ping["result"], json!({}));

    // tools/list: exactly region_validate with a strict input schema.
    let listed =
        handle_line(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}).to_string()).unwrap();
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], TOOL_REGION_VALIDATE);
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["path"]));
    assert_eq!(tools[0]["inputSchema"]["additionalProperties"], false);

    // Protocol errors.
    let parse = handle_line("{not json").unwrap();
    assert_eq!(parse["error"]["code"], -32700);
    assert!(parse["id"].is_null());
    let bad_request = handle_line("[1,2,3]").unwrap();
    assert_eq!(bad_request["error"]["code"], -32600);
    let wrong_version =
        handle_line(&json!({"jsonrpc":"1.0","id":3,"method":"ping"}).to_string()).unwrap();
    assert_eq!(wrong_version["error"]["code"], -32600);
    let unknown_method =
        handle_line(&json!({"jsonrpc":"2.0","id":4,"method":"nope"}).to_string()).unwrap();
    assert_eq!(unknown_method["error"]["code"], -32601);
    let unknown_tool = handle_line(
        &json!({
            "jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope","arguments":{}}
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(unknown_tool["error"]["code"], -32602);
    let missing_path = handle_line(&json!({
        "jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":TOOL_REGION_VALIDATE,"arguments":{}}
    }).to_string()).unwrap();
    assert_eq!(missing_path["error"]["code"], -32602);
    let extra_arg = handle_line(
        &json!({
            "jsonrpc":"2.0","id":7,"method":"tools/call",
            "params":{"name":TOOL_REGION_VALIDATE,"arguments":{"path":"x","write":true}}
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(extra_arg["error"]["code"], -32602);
}

#[test]
fn path_errors_are_readable_and_no_fixture_is_written() {
    let root = tempfile::tempdir().expect("temp dir");
    // Missing path -> readable tool error.
    let missing = root.path().join("does-not-exist");
    let error = validate_region_mod(&missing).unwrap_err();
    assert!(error.to_string().contains("cannot inspect"), "{error}");
    // File instead of directory -> readable tool error.
    let file = root.path().join("not-a-dir.txt");
    fs::write(&file, b"hello").unwrap();
    let error = validate_region_mod(&file).unwrap_err();
    assert!(error.to_string().contains("not a directory"), "{error}");
    // Empty / NUL / over-long path -> readable path errors.
    assert!(validate_region_mod(Path::new("")).is_err());
    let long = "a".repeat(simoder_authoring_mcp::MAX_PATH_BYTES + 1);
    assert!(validate_region_mod(Path::new(&long)).is_err());

    // Existing directory without mod.toml is a validator finding (`io` at mod.toml), not a crash:
    // a successful tool call with valid=false and readable findings.
    let empty = root.path().join("empty-mod-dir");
    fs::create_dir(&empty).unwrap();
    let outcome = validate_region_mod(&empty).expect("existing dir yields a report");
    assert!(!outcome.valid);
    assert_eq!(outcome.json["mods"][0]["error"]["rule"], "io");
    assert_eq!(outcome.json["mods"][0]["error"]["location"], "mod.toml");
    assert_findings_match_validator(&empty, &outcome.json);

    // A valid mod tree is not modified by validation (read-only tool, no arbitrary writes).
    let valid = valid_mod(root.path(), "valid-readonly");
    let before = snapshot(&valid);
    let outcome = validate_region_mod(&valid).expect("valid mod");
    assert!(outcome.valid);
    assert_eq!(snapshot(&valid), before);
}

#[test]
fn serve_bounds_request_lines_and_answers_parse_errors() {
    let mut input = Vec::new();
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n");
    // Over-long line (MAX_LINE_BYTES + 1) must be rejected without unbounded buffering.
    input.extend_from_slice(&vec![b'x'; simoder_authoring_mcp::MAX_LINE_BYTES + 1]);
    input.push(b'\n');
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n");
    let mut output = Vec::new();
    let responses = serve(std::io::Cursor::new(input), &mut output).expect("serve");
    assert_eq!(responses, 3);
    let lines: Vec<&str> = std::str::from_utf8(&output).unwrap().lines().collect();
    assert_eq!(lines.len(), 3);
    let first: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(first["id"], 1);
    let second: Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(second["error"]["code"], -32700);
    let third: Value = serde_json::from_str(lines[2]).unwrap();
    assert_eq!(third["id"], 2);
}

// --- real stdio binary test ---------------------------------------------------------------------

#[test]
fn stdio_binary_runs_initialize_tools_list_and_region_validate() {
    let root = tempfile::tempdir().expect("temp dir");
    let valid = valid_mod(root.path(), "valid-stdio");
    let invalid = root.path().join("invalid-stdio");
    fs::create_dir(&invalid).unwrap();
    write(&invalid, "mod.toml", manifest(&["granite-lake"]).as_bytes());
    write_region(
        &invalid,
        "granite-lake",
        &region_toml("granite-lake"),
        "c1",
        &city_toml("c1"),
    );
    let missing = root.path().join("missing-mod");
    let file = root.path().join("a-file");
    fs::write(&file, b"x").unwrap();

    let requests = [
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name":"test","version":"1"} }
        }),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"region_validate","arguments":{"path": valid.to_string_lossy()}}
        }),
        json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"region_validate","arguments":{"path": invalid.to_string_lossy()}}
        }),
        json!({
            "jsonrpc":"2.0","id":5,"method":"tools/call",
            "params":{"name":"region_validate","arguments":{"path": missing.to_string_lossy()}}
        }),
        json!({
            "jsonrpc":"2.0","id":6,"method":"tools/call",
            "params":{"name":"region_validate","arguments":{"path": file.to_string_lossy()}}
        }),
        json!({"jsonrpc":"2.0","id":7,"method":"no/such/method"}),
    ];
    let mut child = Command::new(env!("CARGO_BIN_EXE_simoder-authoring-mcp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn simoder-authoring-mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        for request in &requests {
            writeln!(stdin, "{request}").expect("write request");
        }
    }
    let output = child.wait_with_output().expect("wait");
    assert!(
        output.status.success(),
        "server exited: {:?}",
        output.status
    );
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    let responses: Vec<Value> = stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("response json"))
        .collect();
    // 8 requests, 1 notification -> 7 responses (initialize, tools/list, 4 calls, unknown method).
    assert_eq!(responses.len(), 7, "stdout: {stdout}");
    let by_id = |id: i64| -> &Value {
        responses
            .iter()
            .find(|response| response["id"] == id)
            .unwrap_or_else(|| panic!("missing response id {id}: {responses:?}"))
    };

    assert_eq!(
        by_id(1)["result"]["serverInfo"]["name"],
        "simoder-authoring-mcp"
    );
    assert_eq!(by_id(2)["result"]["tools"][0]["name"], "region_validate");

    // Valid mod: clear pass result, same report contract as inspect.
    let valid_result = &by_id(3)["result"];
    assert_eq!(valid_result["isError"], false);
    let valid_report = &valid_result["structuredContent"];
    assert_eq!(valid_report["valid"], true);
    assert_eq!(valid_report["schema"], "simoder.convert.schema4-inspect.v1");
    assert_eq!(valid_report["mods"][0]["valid"], true);
    let text: Value =
        serde_json::from_str(valid_result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(&text, valid_report, "content text equals structuredContent");
    let cli_report =
        serde_json::to_value(inspect_schema4_mods(std::slice::from_ref(&valid))).unwrap();
    assert_eq!(without_valid(valid_report), cli_report);
    assert_findings_match_validator(&valid, valid_report);

    // Invalid mod: findings are a successful call with valid=false and exact rule/location/message.
    let invalid_result = &by_id(4)["result"];
    assert_eq!(invalid_result["isError"], false);
    let report = &invalid_result["structuredContent"];
    assert_eq!(report["valid"], false);
    assert_eq!(report["mods"][0]["valid"], false);
    assert_eq!(
        report["mods"][0]["regions"][0]["error"]["rule"],
        "retail-name-collision"
    );
    assert_eq!(
        report["mods"][0]["regions"][0]["error"]["location"],
        "regions/granite-lake/region.toml:name"
    );
    assert_findings_match_validator(&invalid, report);

    // Missing path / file path: readable isError tool results, never a crash or a write.
    let missing_result = &by_id(5)["result"];
    assert_eq!(missing_result["isError"], true);
    assert!(
        missing_result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("cannot inspect")
    );
    let file_result = &by_id(6)["result"];
    assert_eq!(file_result["isError"], true);
    assert!(
        file_result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("not a directory")
    );

    // Unknown method: JSON-RPC method-not-found.
    assert_eq!(by_id(7)["error"]["code"], -32601);
}
