//! End-to-end inspection over synthetic packages built in a temp directory.
//!
//! Every fixture is generated here: no game files, no third-party mods.

use std::fs;
use std::path::{Path, PathBuf};

use dbpf::{OverlayEntry, ResourceId, write_uncompressed_overlay};
use sc_properties::{Kind, PropType, Property, PropertyEncoding, PropertyFile, Value};
use simoder_convert::{
    ConversionTarget, InspectReport, PACKAGE_INFO_GROUP_ID, PROP_TYPE_ID, PropertyChange,
    RefusalReason, ResourceClass, VanillaIndex, collect_packages, inspect, keep_newest_versions,
};

const RW4: u32 = 0x2F4E_681B;
const GROUP: u32 = 0x40E0_C000;

fn id(type_id: u32, instance: u32) -> ResourceId {
    ResourceId {
        type_id,
        group: GROUP,
        instance,
    }
}

fn prop(values: &[(u32, Value)]) -> Vec<u8> {
    let file = PropertyFile {
        values: values
            .iter()
            .map(|(hash, value)| Property {
                hash: *hash,
                prop_type: match value {
                    Value::Float(_) => PropType::Float,
                    Value::Int32(_) => PropType::Int32,
                    Value::Bool(_) => PropType::Bool,
                    other => panic!("fixture type not covered: {other:?}"),
                },
                kind: Kind::Scalar(value.clone()),
                encoding: PropertyEncoding::default(),
            })
            .collect(),
        claimed_count: values.len() as u32,
    };
    file.encode_canonical().expect("encode fixture PROP")
}

/// A float PROP written in descending hash order: same properties, different bytes.
fn prop_floats_descending(values: &[(u32, f32)]) -> Vec<u8> {
    let mut sorted = values.to_vec();
    sorted.sort_by_key(|(hash, _)| std::cmp::Reverse(*hash));
    let mut out = (sorted.len() as u32).to_be_bytes().to_vec();
    for (hash, value) in sorted {
        out.extend_from_slice(&hash.to_be_bytes());
        out.extend_from_slice(&PropType::Float.file_type().to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&value.to_be_bytes());
    }
    out
}

fn write_package(dir: &Path, name: &str, entries: Vec<(ResourceId, Vec<u8>)>) -> PathBuf {
    let entries: Vec<OverlayEntry> = entries
        .into_iter()
        .map(|(id, data)| OverlayEntry::new(id, data))
        .collect();
    let path = dir.join(name);
    fs::write(
        &path,
        write_uncompressed_overlay(&entries).expect("write fixture package"),
    )
    .expect("store fixture package");
    path
}

struct Fixture {
    _root: tempfile::TempDir,
    vanilla: PathBuf,
    mods: PathBuf,
}

/// Vanilla: two PROPs and one model.
fn fixture() -> Fixture {
    // Under the target dir rather than the system temp dir, which some sandboxes deny.
    let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("tempdir");
    let vanilla = root.path().join("vanilla");
    let mods = root.path().join("mods");
    fs::create_dir_all(&vanilla).unwrap();
    fs::create_dir_all(&mods).unwrap();
    write_package(
        &vanilla,
        "Vanilla-Scripts.package",
        vec![
            (
                id(PROP_TYPE_ID, 1),
                prop(&[
                    (0x0A2F_86E4, Value::Float(15.0)),
                    (0x0C52_409E, Value::Float(1000.0)),
                ]),
            ),
            (
                id(PROP_TYPE_ID, 2),
                prop(&[
                    (0x0A2F_86E4, Value::Float(8.0)),
                    (0x0B00_0001, Value::Int32(4)),
                ]),
            ),
            (id(RW4, 3), vec![1, 2, 3, 4]),
        ],
    );
    Fixture {
        _root: root,
        vanilla,
        mods,
    }
}

fn run(fx: &Fixture) -> InspectReport {
    let vanilla =
        VanillaIndex::open(collect_packages(std::slice::from_ref(&fx.vanilla)).unwrap()).unwrap();
    let mods = collect_packages(std::slice::from_ref(&fx.mods)).unwrap();
    inspect(&vanilla, &mods)
}

fn only_class(report: &InspectReport, mod_name: &str) -> ResourceClass {
    let m = report
        .mods
        .iter()
        .find(|m| m.name == mod_name)
        .expect("mod in report");
    assert_eq!(m.resources.len(), 1, "fixture mods carry one resource");
    m.resources[0].class.clone().expect("classified")
}

#[test]
fn float_only_change_targets_authoring_patches() {
    let fx = fixture();
    write_package(
        &fx.mods,
        "01_faster.package",
        vec![(
            id(PROP_TYPE_ID, 1),
            prop(&[
                (0x0A2F_86E4, Value::Float(20.0)),
                (0x0C52_409E, Value::Float(1000.0)),
            ]),
        )],
    );
    let report = run(&fx);
    assert_eq!(report.mods[0].target, ConversionTarget::AuthoringPatches);
    assert_eq!(
        only_class(&report, "01_faster.package"),
        ResourceClass::FloatDelta {
            changes: vec![PropertyChange::Float {
                hash: 0x0A2F_86E4,
                vanilla: 15.0,
                modded: 20.0,
            }],
        }
    );
}

#[test]
fn non_float_change_targets_raw_resources() {
    let fx = fixture();
    write_package(
        &fx.mods,
        "int.package",
        vec![(
            id(PROP_TYPE_ID, 2),
            prop(&[
                (0x0A2F_86E4, Value::Float(8.0)),
                (0x0B00_0001, Value::Int32(6)),
            ]),
        )],
    );
    let report = run(&fx);
    assert_eq!(report.mods[0].target, ConversionTarget::RawResources);
    let ResourceClass::PropDelta { changes } = only_class(&report, "int.package") else {
        panic!("expected prop_delta");
    };
    assert!(matches!(
        changes.as_slice(),
        [PropertyChange::Other {
            hash: 0x0B00_0001,
            ..
        }]
    ));
}

#[test]
fn added_float_property_is_not_a_float_patch() {
    let fx = fixture();
    write_package(
        &fx.mods,
        "added.package",
        vec![(
            id(PROP_TYPE_ID, 1),
            prop(&[
                (0x0A2F_86E4, Value::Float(15.0)),
                (0x0C52_409E, Value::Float(1000.0)),
                (0x0D00_0001, Value::Float(1.5)),
            ]),
        )],
    );
    let report = run(&fx);
    let ResourceClass::PropDelta { changes } = only_class(&report, "added.package") else {
        panic!("expected prop_delta");
    };
    assert!(matches!(
        changes.as_slice(),
        [PropertyChange::Added {
            hash: 0x0D00_0001,
            ..
        }]
    ));
}

#[test]
fn unchanged_resources_are_dropped() {
    let fx = fixture();
    write_package(
        &fx.mods,
        "same.package",
        vec![(id(RW4, 3), vec![1, 2, 3, 4])],
    );
    write_package(
        &fx.mods,
        "reordered.package",
        vec![(
            id(PROP_TYPE_ID, 1),
            prop_floats_descending(&[(0x0A2F_86E4, 15.0), (0x0C52_409E, 1000.0)]),
        )],
    );
    let report = run(&fx);
    assert_eq!(
        only_class(&report, "same.package"),
        ResourceClass::Identical
    );
    assert_eq!(
        only_class(&report, "reordered.package"),
        ResourceClass::Equivalent
    );
    assert!(
        report
            .mods
            .iter()
            .all(|m| m.target == ConversionTarget::NoChanges)
    );
    assert!(
        report.conflicts.is_empty(),
        "dropped resources never conflict"
    );
}

#[test]
fn replaced_new_and_split() {
    let fx = fixture();
    write_package(&fx.mods, "model.package", vec![(id(RW4, 3), vec![9, 9, 9])]);
    write_package(
        &fx.mods,
        "building.package",
        vec![(id(RW4, 0xDEAD), vec![7])],
    );
    write_package(
        &fx.mods,
        "both.package",
        vec![
            (
                id(PROP_TYPE_ID, 1),
                prop(&[
                    (0x0A2F_86E4, Value::Float(15.0)),
                    (0x0C52_409E, Value::Float(900.0)),
                ]),
            ),
            (id(RW4, 0xBEEF), vec![5]),
        ],
    );
    let report = run(&fx);
    assert_eq!(
        only_class(&report, "model.package"),
        ResourceClass::Replaced {
            prop_parse_error: None
        }
    );
    assert_eq!(only_class(&report, "building.package"), ResourceClass::New);
    let both = report
        .mods
        .iter()
        .find(|m| m.name == "both.package")
        .unwrap();
    assert_eq!(both.target, ConversionTarget::Split);
}

#[test]
fn unparseable_prop_falls_back_to_replace() {
    let fx = fixture();
    write_package(
        &fx.mods,
        "broken.package",
        vec![(id(PROP_TYPE_ID, 1), vec![0, 0, 0, 9, 1])],
    );
    let report = run(&fx);
    let ResourceClass::Replaced { prop_parse_error } = only_class(&report, "broken.package") else {
        panic!("expected replaced");
    };
    assert!(prop_parse_error.unwrap().starts_with("mod:"));
}

#[test]
fn package_info_header_and_unreadable_packages_are_refused() {
    let fx = fixture();
    write_package(
        &fx.mods,
        "signed.package",
        vec![(
            ResourceId {
                type_id: PROP_TYPE_ID,
                group: PACKAGE_INFO_GROUP_ID,
                instance: 1,
            },
            prop(&[(1, Value::Bool(true))]),
        )],
    );
    fs::write(fx.mods.join("garbage.package"), b"not a dbpf file at all").unwrap();
    let report = run(&fx);

    let signed = report
        .mods
        .iter()
        .find(|m| m.name == "signed.package")
        .unwrap();
    assert_eq!(signed.target, ConversionTarget::Refused);
    assert_eq!(
        signed.resources[0].refused,
        Some(RefusalReason::PackageInfoHeader)
    );

    let garbage = report
        .mods
        .iter()
        .find(|m| m.name == "garbage.package")
        .unwrap();
    assert_eq!(garbage.target, ConversionTarget::Refused);
    assert!(matches!(
        garbage.refused,
        Some(RefusalReason::UnreadablePackage { .. })
    ));
}

#[test]
fn conflicts_follow_case_insensitive_load_order() {
    let fx = fixture();
    let faster = prop(&[
        (0x0A2F_86E4, Value::Float(20.0)),
        (0x0C52_409E, Value::Float(1000.0)),
    ]);
    let slower = prop(&[
        (0x0A2F_86E4, Value::Float(10.0)),
        (0x0C52_409E, Value::Float(1000.0)),
    ]);
    write_package(
        &fx.mods,
        "b_slower.package",
        vec![(id(PROP_TYPE_ID, 1), slower)],
    );
    write_package(
        &fx.mods,
        "A_faster.package",
        vec![(id(PROP_TYPE_ID, 1), faster)],
    );
    let report = run(&fx);

    let names: Vec<&str> = report.mods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["A_faster.package", "b_slower.package"]);
    assert_eq!(report.mods[0].load_order, 1);
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(report.conflicts[0].tgi, id(PROP_TYPE_ID, 1).to_string());
    assert_eq!(report.conflicts[0].mods, names);
    assert!(!report.conflicts[0].same_bytes);
}

#[test]
fn report_serializes_without_payloads() {
    let fx = fixture();
    write_package(&fx.mods, "model.package", vec![(id(RW4, 3), vec![9, 9, 9])]);
    let json = serde_json::to_value(run(&fx)).unwrap();
    let resource = &json["mods"][0]["resources"][0];
    assert_eq!(resource["class"]["class"], "replaced");
    assert_eq!(resource["size"], 3);
    assert_eq!(resource["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(json["totals"]["raw_resources"], 1);
}

#[test]
fn differing_vanilla_copies_are_flagged() {
    let fx = fixture();
    // A later vanilla package carrying another copy of the model.
    write_package(
        &fx.vanilla,
        "Vanilla-Update.package",
        vec![(id(RW4, 3), vec![4, 3, 2, 1])],
    );
    write_package(&fx.mods, "model.package", vec![(id(RW4, 3), vec![9])]);
    let report = run(&fx);
    let resource = &report.mods[0].resources[0];
    assert_eq!(resource.vanilla_copies, 2);
    assert!(resource.vanilla_copies_differ);
    assert_eq!(
        resource.vanilla_package.as_deref(),
        Some("Vanilla-Scripts.package")
    );
}

/// Write a package whose two index records share one TGI, holding `first` and `second`.
///
/// The writer rejects duplicates, so this writes two distinct TGIs and rewrites the second
/// index record's instance to match the first.
fn write_duplicate_package(dir: &Path, name: &str, first: Vec<u8>, second: Vec<u8>) {
    let path = write_package(
        dir,
        name,
        vec![
            (id(RW4, 0x1111_1111), first),
            (id(RW4, 0x2222_2222), second),
        ],
    );
    let mut bytes = fs::read(&path).unwrap();
    let mut record = Vec::new();
    for word in [RW4, GROUP, 0x2222_2222] {
        record.extend_from_slice(&word.to_le_bytes());
    }
    let at = bytes
        .windows(record.len())
        .position(|w| w == record.as_slice())
        .expect("second index record");
    bytes[at + 8..at + 12].copy_from_slice(&0x1111_1111u32.to_le_bytes());
    fs::write(&path, bytes).unwrap();
}

#[test]
fn differing_duplicate_tgis_are_refused() {
    let fx = fixture();
    write_duplicate_package(&fx.mods, "dup.package", vec![1], vec![2]);
    let report = run(&fx);
    let dup = &report.mods[0];
    assert_eq!(dup.target, ConversionTarget::Refused);
    assert_eq!(dup.resources.len(), 2);
    assert!(
        dup.resources
            .iter()
            .all(|r| r.refused == Some(RefusalReason::DuplicateTgi))
    );
}

#[test]
fn identical_duplicate_tgis_collapse_into_one() {
    let fx = fixture();
    write_duplicate_package(&fx.mods, "dup.package", vec![7], vec![7]);
    let report = run(&fx);
    let dup = &report.mods[0];
    assert_eq!(dup.target, ConversionTarget::RawResources);
    assert_eq!(dup.resources.len(), 1);
    assert_eq!(dup.resources[0].identical_duplicates, 1);
    assert_eq!(dup.resources[0].class, Some(ResourceClass::New));
}

#[test]
fn only_the_newest_vanilla_version_is_the_reference() {
    let fx = fixture();
    write_package(
        &fx.vanilla,
        "Family-Scripts_100.package",
        vec![(id(RW4, 0x77), vec![1])],
    );
    write_package(
        &fx.vanilla,
        "Family-Scripts_200.package",
        vec![(id(RW4, 0x77), vec![2])],
    );
    write_package(
        &fx.vanilla,
        "Family-Scripts_beta.package",
        vec![(id(RW4, 0x78), vec![3])],
    );
    write_package(&fx.mods, "copy.package", vec![(id(RW4, 0x77), vec![2])]);

    let (kept, superseded) =
        keep_newest_versions(collect_packages(std::slice::from_ref(&fx.vanilla)).unwrap());
    let superseded: Vec<&str> = superseded.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(superseded, ["Family-Scripts_100.package"]);
    assert!(
        kept.iter().any(|s| s.name == "Family-Scripts_beta.package"),
        "non-numeric suffix kept"
    );

    let vanilla = VanillaIndex::open(kept).unwrap();
    let mods = collect_packages(std::slice::from_ref(&fx.mods)).unwrap();
    let report = inspect(&vanilla, &mods);
    assert_eq!(
        report.mods[0].resources[0].class,
        Some(ResourceClass::Identical)
    );
    assert_eq!(report.mods[0].resources[0].vanilla_copies, 1);
}
