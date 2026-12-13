//! Package-level behavior: duplicate TGIs, vanilla versions and blank payloads.

mod common;

use common::*;
use simoder_convert::{
    ConversionTarget, PROP_TYPE_ID, ResourceClass, VanillaIndex, collect_packages, inspect,
    keep_newest_versions,
};

#[test]
fn first_index_entry_of_a_duplicate_tgi_wins() {
    for first_payload_last in [false, true] {
        let fx = fixture();
        write_duplicate_package(
            &fx.mods,
            "dup.package",
            vec![1],
            vec![2],
            first_payload_last,
        );
        let report = run(&fx);
        let dup = &report.mods[0];
        assert_eq!(dup.target, ConversionTarget::RawResources);
        assert_eq!(dup.resources.len(), 1);
        let kept = &dup.resources[0];
        assert_eq!(
            kept.sha256,
            sha_hex(&[1]),
            "payload last: {first_payload_last}"
        );
        assert_eq!(kept.shadowed_copies, 1);
        assert!(kept.shadowed_copies_differ);
    }
}

#[test]
fn identical_duplicate_tgis_are_not_flagged() {
    let fx = fixture();
    write_duplicate_package(&fx.mods, "dup.package", vec![7], vec![7], false);
    let report = run(&fx);
    let dup = &report.mods[0];
    assert_eq!(dup.resources.len(), 1);
    assert_eq!(dup.resources[0].shadowed_copies, 1);
    assert!(!dup.resources[0].shadowed_copies_differ);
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

#[test]
fn all_zero_payloads_are_blank_and_dropped() {
    let fx = fixture();
    write_package(
        &fx.mods,
        "blank.package",
        vec![(id(PROP_TYPE_ID, 1), vec![0; 16]), (id(RW4, 0x99), vec![5])],
    );
    let report = run(&fx);
    let m = &report.mods[0];
    assert_eq!(
        m.target,
        ConversionTarget::RawResources,
        "the rest of the mod still converts"
    );
    let blank = m
        .resources
        .iter()
        .find(|r| r.tgi == id(PROP_TYPE_ID, 1).to_string())
        .unwrap();
    assert_eq!(
        blank.class,
        Some(ResourceClass::Blank {
            stored_len: 16,
            declared_len: 16
        })
    );
}

#[test]
fn a_mod_with_only_blank_payloads_has_no_changes() {
    let fx = fixture();
    write_package(
        &fx.mods,
        "blank.package",
        vec![(id(PROP_TYPE_ID, 1), vec![0; 16])],
    );
    let report = run(&fx);
    assert_eq!(report.mods[0].target, ConversionTarget::NoChanges);
}

#[test]
fn empty_property_list_is_real_data_not_blank() {
    let fx = fixture();
    // Four zero bytes: a well-formed PROP with zero entries, present in vanilla too.
    write_package(
        &fx.vanilla,
        "Vanilla-Empty.package",
        vec![(id(PROP_TYPE_ID, 9), vec![0; 4])],
    );
    write_package(
        &fx.mods,
        "empty.package",
        vec![(id(PROP_TYPE_ID, 9), vec![0; 4])],
    );
    let report = run(&fx);
    assert_eq!(
        only_class(&report, "empty.package"),
        ResourceClass::Identical
    );
}
