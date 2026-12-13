//! Compressed payloads and size limits for untrusted packages.

mod common;

use common::*;
use simoder_convert::{
    ConversionTarget, ReadLimits, RefusalReason, ResourceClass, VanillaIndex, collect_packages,
    inspect_with_limits, keep_newest_versions,
};

fn run_with(fx: &Fixture, limits: &ReadLimits) -> simoder_convert::InspectReport {
    let (kept, _) =
        keep_newest_versions(collect_packages(std::slice::from_ref(&fx.vanilla)).unwrap());
    let vanilla = VanillaIndex::open(kept).unwrap();
    inspect_with_limits(
        &vanilla,
        &collect_packages(std::slice::from_ref(&fx.mods)).unwrap(),
        limits,
    )
}

#[test]
fn compressed_payload_is_decoded_and_compared() {
    let fx = fixture();
    let data: Vec<u8> = (0..=250u8).collect();
    write_compressed_package(
        &fx.mods,
        "packed.package",
        id(RW4, 0xC0FF_EE00),
        &data,
        data.len() as u32,
    );
    let report = run(&fx);
    let resource = &report.mods[0].resources[0];
    assert_eq!(resource.class, Some(ResourceClass::New));
    assert_eq!(resource.size, data.len());
    assert_eq!(resource.sha256, sha_hex(&data));
}

#[test]
fn forged_decoded_size_is_refused_without_allocating() {
    let fx = fixture();
    write_compressed_package(
        &fx.mods,
        "forged.package",
        id(RW4, 0xBAD0_0001),
        &[1, 2, 3, 4],
        u32::MAX,
    );
    let report = run(&fx);
    let m = &report.mods[0];
    assert_eq!(m.target, ConversionTarget::Refused);
    assert_eq!(
        m.resources[0].refused,
        Some(RefusalReason::ResourceTooLarge {
            declared: u32::MAX,
            limit: ReadLimits::default().max_resource_bytes,
        })
    );
}

#[test]
fn package_over_total_decoded_budget_is_refused() {
    let fx = fixture();
    write_compressed_package(&fx.mods, "big.package", id(RW4, 0xB16_0001), &[9; 64], 64);
    let limits = ReadLimits {
        max_package_decoded_bytes: 63,
        ..ReadLimits::default()
    };
    let m = &run_with(&fx, &limits).mods[0];
    assert_eq!(m.target, ConversionTarget::Refused);
    assert!(matches!(
        m.refused,
        Some(RefusalReason::UnreadablePackage { .. })
    ));
    assert!(m.resources.is_empty());
}

#[test]
fn package_file_over_size_limit_is_refused() {
    let fx = fixture();
    write_package(&fx.mods, "file.package", vec![(id(RW4, 1), vec![1; 100])]);
    let limits = ReadLimits {
        max_package_bytes: 50,
        ..ReadLimits::default()
    };
    let m = &run_with(&fx, &limits).mods[0];
    assert!(matches!(
        m.refused,
        Some(RefusalReason::UnreadablePackage { .. })
    ));
}

#[test]
fn malformed_compressed_payload_is_refused() {
    let fx = fixture();
    // Declares 16 decoded bytes, but the stream only produces 4.
    write_compressed_package(
        &fx.mods,
        "short.package",
        id(RW4, 0x5407_0001),
        &[1, 2, 3, 4],
        16,
    );
    let report = run(&fx);
    assert!(matches!(
        report.mods[0].resources[0].refused,
        Some(RefusalReason::UnreadableResource { .. })
    ));
}
