#![forbid(unsafe_code)]

//! Unit tests for migrator output guards, PNG round-trips and error paths.

use super::*;

use std::io::Cursor;

#[test]
fn png_round_trips_l16_words() {
    let words: Vec<u16> = (0..16 * 16).map(|index| index as u16).collect();
    let png = encode_l16_png(&words, 16).expect("png");
    let decoder = png::Decoder::new(Cursor::new(png));
    let mut reader = decoder.read_info().expect("header");
    let mut buffer = vec![0_u8; reader.output_buffer_size().expect("buffer")];
    let info = reader.next_frame(&mut buffer).expect("frame");
    assert_eq!(info.width, 16);
    assert_eq!(
        (info.color_type, info.bit_depth),
        (png::ColorType::Grayscale, png::BitDepth::Sixteen)
    );
    let decoded: Vec<u16> = buffer[..info.buffer_size()]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes(*pair))
        .collect();
    assert_eq!(decoded, words);
}

#[test]
fn empty_or_inside_game_output_is_refused() {
    let root = tempfile::tempdir().expect("temp dir");
    let legacy = root.path().join("legacy");
    fs::create_dir_all(&legacy).unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("keep.txt"), b"x").unwrap();
    let error = migrate_legacy_region_mod(&legacy, &out).expect_err("non-empty out refused");
    assert!(matches!(error, MigrateError::InvalidInput(_)), "{error}");
}
