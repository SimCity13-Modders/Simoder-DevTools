//! Fail-closed migration checks: missing entries, bad UI payloads and validator rejections.

use simoder_convert::migrate_legacy_region_mod;

use super::common::*;

#[test]
fn a_missing_required_legacy_entry_fails_closed_and_writes_no_tree() {
    let root = tempfile::tempdir().expect("temp dir");
    let fixture = build_fixture(
        root.path(),
        "superflat",
        "superflat-city",
        false,
        &tiny_png(1),
    );
    let out = root.path().join("schema4-tree");
    let error = migrate_legacy_region_mod(&fixture.mod_dir, &out).expect_err("missing height");
    let message = error.to_string();
    assert!(
        message.contains("required legacy package entry is missing"),
        "{message}"
    );
    assert!(
        message.contains("03E421F0:E11F2425:*") && message.contains("city 'superflat-city'"),
        "{message}"
    );
    assert!(
        !out.join("mod.toml").exists(),
        "no tree is written on failure"
    );
    assert!(
        !out.join("regions/superflat/terrain.png").exists(),
        "no terrain is written on failure"
    );
    // The CLI reports the same failure with exit 1 and leaves no tree.
    let out2 = root.path().join("schema4-tree-cli");
    let output = convert(&[
        "migrate",
        "--mod",
        fixture.mod_dir.to_str().unwrap(),
        "--out",
        out2.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("migration failed"));
    assert!(!out2.join("mod.toml").exists());
}

#[test]
fn a_non_png_ui_image_and_a_rejected_region_name_fail_closed() {
    let root = tempfile::tempdir().expect("temp dir");

    // A UI entry that is present but not a PNG payload is refused (never copied blindly).
    let fixture = build_fixture(
        root.path(),
        "superflat",
        "superflat-city",
        true,
        b"not a png",
    );
    let out = root.path().join("tree-bad-ui");
    let error = migrate_legacy_region_mod(&fixture.mod_dir, &out).expect_err("bad UI image");
    assert!(
        error.to_string().contains("is not a PNG payload"),
        "{error}"
    );

    // A legacy region name colliding with a retail region is emitted then rejected by the single
    // validator: the migration fails with the validator's rule id.
    let root2 = tempfile::tempdir().expect("temp dir");
    let fixture = build_fixture(
        root2.path(),
        "granite-lake",
        "granite-lake-city",
        true,
        &tiny_png(1),
    );
    let out2 = root2.path().join("tree-retail-name");
    let error = migrate_legacy_region_mod(&fixture.mod_dir, &out2).expect_err("retail name");
    let message = error.to_string();
    assert!(message.contains("failed Schema 4 validation"), "{message}");
    assert!(message.contains("retail-name-collision"), "{message}");
}
