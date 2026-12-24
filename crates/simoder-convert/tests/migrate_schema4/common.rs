use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use simoder_formats::{ResourceId, build_resource_overlay};
use simoder_mods::schema4::{
    CITY_F0_ANCHOR_CLASS_PX, DepositLayerMasks, REGION_FIELD_PX, StateHeader, city_f0_payload,
    city_state_maps, ed_instances, ed_tile_bytes, encode_state_prefix, f0_pyramid, fnv1_name_hash,
    gzip_state, region_state_maps,
};

pub const CITY_ENV: u32 = 0xE11F_2425;
pub const REGION_ENV: u32 = 0x6BEC_5DFF;
pub const CITY_F0_INSTANCE: u32 = 0x8238_C400;

pub fn write(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("fixture dir");
    }
    fs::write(path, bytes).expect("fixture file");
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// A tiny valid PNG used for the four UI image entries.
pub fn tiny_png(side: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().expect("png header");
        writer
            .write_image_data(&vec![0_u8; (side * side * 2) as usize])
            .expect("png data");
    }
    out
}

pub fn decode_png(path: &Path) -> (u32, u32, Vec<u16>) {
    let bytes = fs::read(path).expect("png file");
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder.read_info().expect("png header");
    let mut buffer = vec![0_u8; reader.output_buffer_size().expect("png buffer")];
    let info = reader.next_frame(&mut buffer).expect("png frame");
    assert_eq!(info.color_type, png::ColorType::Grayscale);
    assert_eq!(info.bit_depth, png::BitDepth::Sixteen);
    let words = buffer[..info.buffer_size()]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes(*pair))
        .collect();
    (info.width, info.height, words)
}

/// Decode an RGB8 PNG into `(width, height, rgb bytes)`.
pub fn decode_rgb8_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let bytes = fs::read(path).expect("eco.png");
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder.read_info().expect("eco.png header");
    let info = reader.info();
    let width = info.width;
    let height = info.height;
    assert_eq!(info.color_type, png::ColorType::Rgb, "eco.png is RGB8");
    assert_eq!(info.bit_depth, png::BitDepth::Eight, "eco.png is 8-bit");
    let mut buffer = vec![0_u8; reader.output_buffer_size().expect("eco buffer")];
    let frame = reader.next_frame(&mut buffer).expect("eco pixels");
    buffer.truncate(frame.buffer_size());
    (width, height, buffer)
}

pub fn convert(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_simoder-convert"))
        .args(args)
        .output()
        .expect("simoder-convert runs")
}

pub struct Fixture {
    pub mod_dir: PathBuf,
    pub height_payload: Vec<u8>,
    pub tile_payloads: BTreeMap<u32, Vec<u8>>,
    pub coal_eco: Vec<u16>,
    pub water_eco: Vec<u16>,
    pub images: Vec<(String, Vec<u8>)>,
}

/// Build one synthetic legacy region mod. `ui_png` is written for all four UI entries (pass a
/// non-PNG to exercise the fail-closed image check).
pub fn build_fixture(
    root: &Path,
    region: &str,
    city: &str,
    include_height: bool,
    ui_png: &[u8],
) -> Fixture {
    let mod_dir = root.join("legacy-mod");
    write(
        &mod_dir,
        "region.toon",
        format!(
            "region:\n  id: {region}\n  resources[1]: assets/legacy.package\n  \
             city[1]{{box,environment,sideMeters,controlRtSide}}:\n    {city},3776914469,8192,2048\n\
             preferredSlot: 9\n"
        )
        .as_bytes(),
    );

    // City height: flat 5696 1024² words → the shipped flat-city anchor payload.
    let class = CITY_F0_ANCHOR_CLASS_PX;
    let height_words = vec![5696_u16; (class * class) as usize];
    let height_payload = city_f0_payload(&height_words, class).expect("city F0 payload");

    // Region F0: a deterministic 4096² field → all 341 tiles.
    let field: Vec<u16> = (0..REGION_FIELD_PX * REGION_FIELD_PX)
        .map(|index| 5696 + ((index / REGION_FIELD_PX + index % REGION_FIELD_PX) % 2000) as u16)
        .collect();
    let pyramid = f0_pyramid(&field).expect("pyramid");
    let mut tile_payloads = BTreeMap::new();
    for tile in &pyramid.tiles {
        tile_payloads.insert(tile.instance, tile.bytes.clone());
    }

    // City state: coal + water deposit maps non-zero, ore/oil zero.
    let eco = 512_usize;
    let mut coal_eco = vec![0_u16; eco * eco];
    let mut water_eco = vec![0_u16; eco * eco];
    for (index, value) in coal_eco.iter_mut().enumerate() {
        if index % 97 == 0 {
            *value = 200;
        }
    }
    for (index, value) in water_eco.iter_mut().enumerate() {
        if index % 101 == 0 {
            *value = 55;
        }
    }
    // Explicit zero masks for ore/oil: `None` would fill the stock defaults (non-zero), while the
    // migration must emit only non-zero maps.
    let zero_eco = vec![0_u16; eco * eco];
    let city_maps = city_state_maps(
        eco as u32,
        &DepositLayerMasks {
            coal: Some(&coal_eco),
            ore: Some(&zero_eco),
            oil: Some(&zero_eco),
            water: Some(&water_eco),
        },
    )
    .expect("city maps");
    let city_state_gz =
        gzip_state(&encode_state_prefix(&StateHeader::shipped_city(), &city_maps).unwrap());
    let region_state_gz = gzip_state(
        &encode_state_prefix(&StateHeader::shipped_region(), &region_state_maps()).unwrap(),
    );

    let metadata = br#"{"name":"OpenSCPHalfCoast","key":"2012907934","map":{"cities":[{"uid":"1026","x":0,"y":0,"z":-870}],"greatWorks":[]}}"#;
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
    if include_height {
        push(
            0x03E4_21F0,
            CITY_ENV,
            CITY_F0_INSTANCE,
            height_payload.clone(),
        );
    }
    for (instance, bytes) in &tile_payloads {
        push(0x03E4_21F0, REGION_ENV, *instance, bytes.clone());
    }
    push(0x0806_8AED, 0x77FA_899E, 0x031B_DB87, city_state_gz);
    push(0x0806_8AED, 0x77FA_899E, 0x7439_CB9C, region_state_gz);
    let image_rules = [
        ("ui.isometricMap", "OpenSCPHalfCoast_IsometricMap"),
        ("ui.loadingBackdrop", "OpenSCPHalfCoast_LoadingBackDrop"),
        ("ui.browseSellSheet", "BrowseSellSheet_OpenSCPHalfCoast"),
        ("ui.thumb", "thumb-OpenSCPHalfCoast"),
    ];
    let mut images = Vec::new();
    for (role, rule) in image_rules {
        let bytes = ui_png.to_vec();
        push(0x2F7D_0004, 0, fnv1_name_hash(rule), bytes.clone());
        images.push((role.to_string(), bytes));
    }
    // Legacy merged locale table (BOM + JSON keyed by fnv1 hashes) — skipped by the migrator.
    // Legacy merged locale table (BOM + JSON keyed by fnv1 hashes): all four pinned shipped
    // anchors + one unpinnable hash that must become a TODO (never guessed or emitted).
    push(
        0x0A98_EAF0,
        0x02FA_BF01,
        0x477A_301C,
        "\u{feff}{\r\n    \"0x384614f4\": \"Half Coast\",\r\n    \"0x2d9fdcc1\": \"An eight-kilometre coast with one city.\",\r\n    \"0x944da9f3\": \"East Shore\",\r\n    \"0xffed1a1c\": \"A highway crosses the eastern half.\",\r\n    \"0xdeadbeef\": \"Mystery Text\"\r\n}\r\n"
            .as_bytes()
            .to_vec(),
    );
    // Full legacy ED pyramid (donor flat 0x00FF00FF) → migrates to a flat-soil `eco.png`; plus
    // one unknown PROP entry: unmapped, listed in the report.
    for (_, _, _, instance) in ed_instances() {
        push(0x03E4_21ED, REGION_ENV, instance, ed_tile_bytes());
    }
    push(0x00B1_B104, 0xDEAD_BEEF, 0x0000_0001, b"prop".to_vec());

    let package = build_resource_overlay(&entries).expect("overlay builds");
    write(&mod_dir, "assets/legacy.package", &package);
    Fixture {
        mod_dir,
        height_payload,
        tile_payloads,
        coal_eco,
        water_eco,
        images,
    }
}
