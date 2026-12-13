//! Shared builders for the integration tests: synthetic packages in a temp directory.
//!
//! Every fixture is generated here: no game files, no third-party mods.
#![allow(dead_code)] // each test crate uses a different subset

use std::fs;
use std::path::{Path, PathBuf};

use dbpf::{OverlayEntry, ResourceId, write_uncompressed_overlay};
use sc_properties::{Kind, PropType, Property, PropertyEncoding, PropertyFile, Value};
use sha2::{Digest, Sha256};
use simoder_convert::{
    InspectReport, PROP_TYPE_ID, ResourceClass, VanillaIndex, collect_packages, inspect,
};

pub const RW4: u32 = 0x2F4E_681B;
pub const GROUP: u32 = 0x40E0_C000;

pub fn id(type_id: u32, instance: u32) -> ResourceId {
    ResourceId {
        type_id,
        group: GROUP,
        instance,
    }
}

pub fn prop(values: &[(u32, Value)]) -> Vec<u8> {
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
pub fn prop_floats_descending(values: &[(u32, f32)]) -> Vec<u8> {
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

pub fn write_package(dir: &Path, name: &str, entries: Vec<(ResourceId, Vec<u8>)>) -> PathBuf {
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

pub struct Fixture {
    pub _root: tempfile::TempDir,
    pub vanilla: PathBuf,
    pub mods: PathBuf,
}

/// Vanilla: two PROPs and one model.
pub fn fixture() -> Fixture {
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

pub fn run(fx: &Fixture) -> InspectReport {
    let vanilla =
        VanillaIndex::open(collect_packages(std::slice::from_ref(&fx.vanilla)).unwrap()).unwrap();
    let mods = collect_packages(std::slice::from_ref(&fx.mods)).unwrap();
    inspect(&vanilla, &mods)
}

pub fn only_class(report: &InspectReport, mod_name: &str) -> ResourceClass {
    let m = report
        .mods
        .iter()
        .find(|m| m.name == mod_name)
        .expect("mod in report");
    assert_eq!(m.resources.len(), 1, "fixture mods carry one resource");
    m.resources[0].class.clone().expect("classified")
}

/// Write a package whose two index records share one TGI, holding `first` and `second`.
///
/// The writer rejects duplicates, so this writes two distinct TGIs and rewrites the second
/// index record's instance to match the first. With `first_payload_last`, the records' location
/// fields are swapped so the first index entry points at the payload stored later in the file.
pub fn write_duplicate_package(
    dir: &Path,
    name: &str,
    first: Vec<u8>,
    second: Vec<u8>,
    first_payload_last: bool,
) {
    let (a, b) = if first_payload_last {
        (second, first)
    } else {
        (first, second)
    };
    let path = write_package(
        dir,
        name,
        vec![(id(RW4, 0x1111_1111), a), (id(RW4, 0x2222_2222), b)],
    );
    let mut bytes = fs::read(&path).unwrap();
    let r0 = record_at(&bytes, RW4, 0x1111_1111);
    let r1 = record_at(&bytes, RW4, 0x2222_2222);
    bytes[r1 + 8..r1 + 12].copy_from_slice(&0x1111_1111u32.to_le_bytes());
    if first_payload_last {
        // Offset, stored size and decompressed size follow the 12-byte key.
        for k in 12..24 {
            bytes.swap(r0 + k, r1 + k);
        }
    }
    fs::write(&path, bytes).unwrap();
}

pub fn sha_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Byte offset of the index record for `type_id:GROUP:instance` in a package written by
/// [`write_package`].
pub fn record_at(bytes: &[u8], type_id: u32, instance: u32) -> usize {
    let mut key = Vec::new();
    for word in [type_id, GROUP, instance] {
        key.extend_from_slice(&word.to_le_bytes());
    }
    let hits: Vec<usize> = bytes
        .windows(key.len())
        .enumerate()
        .filter(|(_, w)| *w == key.as_slice())
        .map(|(i, _)| i)
        .collect();
    assert_eq!(hits.len(), 1, "index record must be unique");
    hits[0]
}

/// A minimal RefPack stream that decodes to `data`: a 5-byte header, then literal-only
/// commands. Real game packages use RefPack; `dbpf` can read it but has no encoder.
pub fn refpack_literals(data: &[u8]) -> Vec<u8> {
    let len = data.len() as u32;
    assert!(len < 1 << 24);
    let mut out = vec![0x10, 0xFB, (len >> 16) as u8, (len >> 8) as u8, len as u8];
    let mut rest = data;
    // Literal runs of 4..=112 bytes in multiples of 4 (command 0xE0..=0xFB).
    while rest.len() >= 4 {
        let run = (rest.len() / 4 * 4).min(112);
        out.push(0xE0 | ((run / 4 - 1) as u8));
        out.extend_from_slice(&rest[..run]);
        rest = &rest[run..];
    }
    // Stop command carrying the last 0..=3 literals.
    out.push(0xFC | rest.len() as u8);
    out.extend_from_slice(rest);
    out
}

/// Write a one-resource package whose payload is stored RefPack-compressed and whose index
/// declares `declared_size` decoded bytes.
pub fn write_compressed_package(
    dir: &Path,
    name: &str,
    id: ResourceId,
    data: &[u8],
    declared_size: u32,
) -> PathBuf {
    let path = write_package(dir, name, vec![(id, refpack_literals(data))]);
    let mut bytes = fs::read(&path).unwrap();
    let r = record_at(&bytes, id.type_id, id.instance);
    // Record: key (12), offset (4), stored size (4), decoded size (4), compression flag (i16).
    bytes[r + 20..r + 24].copy_from_slice(&declared_size.to_le_bytes());
    bytes[r + 24..r + 26].copy_from_slice(&(-1i16).to_le_bytes());
    fs::write(&path, bytes).unwrap();
    path
}
