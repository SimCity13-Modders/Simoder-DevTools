//! Resource classes, targets, refusals, conflicts and report shape.

mod common;

use std::fs;

use common::*;
use dbpf::ResourceId;
use sc_properties::Value;
use simoder_convert::{
    ConversionTarget, PACKAGE_INFO_GROUP_ID, PROP_TYPE_ID, PropertyChange, RefusalReason,
    ResourceClass,
};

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
