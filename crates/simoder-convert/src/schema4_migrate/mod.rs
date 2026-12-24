//! Legacy region mod (`.package` + `region.toon`) → editable Schema 4 source tree migrator.
//!
//! The migrator extracts the authored data of a legacy region mod into the files a Schema 4 mod
//! owns (rasters, UI artwork, the four pinned locale values, declarations), and leaves everything
//! the runtime re-synthesizes (state EGBs, ED/control/normal/routes, framework UI registries) out
//! of the tree:
//!
//! | Schema 4 file | source in the legacy package |
//! | --- | --- |
//! | `regions/<region>/terrain.png` | region F0 entries `03E421F0:<regionEnv>:<instance>`: mip0 (256 × `256²` tiles) assembled to the `4096²` field → L16 PNG; the full 341-tile pyramid is verified by [`f0_pyramid`]. City F0 entries (`03E421F0:<cityEnv>:8238C400`) are verified and consumed but emit no file: per-city `height.png` was retired by R6c and each city's F0 derives from this region field at its `[map.cities]` position |
//! | `regions/<region>/eco.png` | region ED entries `03E421ED:<regionEnv>:<instance>`: mip0 (16 × 16 × `128²` A8R8G8B8 words) assembled to the fixed `2048²` ED field → RGB8 PNG (`R=soil`, `G=forest`, `B=groundwater`); the full 341-tile ED pyramid is verified by [`ed_tiles_from_field`] (legacy donor flat `0x00FF00FF` → flat soil `(255,0,255)`) |
//! | `regions/<region>/cities/<city>/masks/<kind>.png` | city EGB state deposit maps `0xD779C976` (coal), `0xD74AF22B` (ore), `0x76D10FF2` (oil), `0x0F92DC56` (water), non-zero only, resampled `eco → class` by nearest `class/eco` replication (exact inverse of [`masks_downsample`], verified) |
//! | `images/map.png`, `images/loading-backdrop.png`, `images/browse-sell-sheet.png`, `images/thumb.png` + `imageSlots` | UI entries `2F7D0004:0:<fnv1_lower(template_rule)>` (PNG pass-through; FNV-1 over lowercased rule name, `fnv1_name_hash`; shipped `473C0D98`/`F7011803`/`5803C18E`/`21F2F3A5`) |
//! | `mod.toml`, `regions/<region>/region.toml`, `regions/<region>/cities/<city>/city.toml` | the legacy declaration (`region.toon`) + the T1/T3/T4 rules (`simoder-mods::schema4`) |
//!
//! Not migrated (recorded as skipped/unmapped in the report; the runtime re-synthesizes them at
//! mount): city/region state EGBs (`city.egb` is omitted), control/normal/routes/portals/units,
//! and the ED/UI registries. The legacy merged locale table
//! (`0A98EAF0:02FABF01:<fnv1_lower(template)>`, BOM + JSON keyed by `fnv1_lower` of the authored
//! `<slug>_region_name|_region_description|_city_name|_city_description` keys) maps its four pinned
//! hashes (`0x384614f4`/`0x2d9fdcc1`/`0x944da9f3`/`0xffed1a1c`) to canonical Schema 4 keys
//! (`region.<region>.name|.description`, `city.<city>.name|.description`) in `locale/en.toml`;
//! unpinned hashes are reported as TODOs, never guessed.
//!
//! The emitted tree is validated with [`crate::schema4::inspect_schema4_mod`] (the loader's single
//! validator); a rejected tree is a migration error. All legacy bytes are untrusted: reads are
//! bounded, payload shapes are checked exactly, and round-trips (city F0 payload, 341-tile
//! pyramid, mask downsample) are verified before anything is written.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use dbpf::{MemoryPackage, MemoryParseLimits};
use serde::Serialize;
use sha2::{Digest, Sha256};
use simoder_mods::region_document::load_region_declaration;
use simoder_mods::schema4::{
    DEPOSIT_ORDER, ED_FIELD_SIDE, ED_FIELD_WORDS, ED_TILE_BYTES, ED_TILE_HEADER, ED_TILE_PX,
    F0_TILE_BYTES, F0_TILE_HEADER, REGION_FIELD_PX, TILE_PX, authored_raster_class_for_profile,
    city_f0_payload, decode_state_prefix, ed_instances, ed_tiles_from_field, f0_instances,
    f0_pyramid, fnv1_name_hash, gunzip_state, masks_downsample,
};
use thiserror::Error;

use crate::schema4::inspect_schema4_mod;

/// JSON schema identifier of a migration report.
pub const SCHEMA4_MIGRATE_SCHEMA: &str = "simoder.convert.schema4-migrate.v1";

/// Maximum bytes read for one legacy package (same order as the legacy inspector's bound).
const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum bytes decoded for one package resource.
const MAX_RESOURCE_BYTES: usize = 256 * 1024 * 1024;
/// Maximum index entries accepted from one legacy package.
const MAX_PACKAGE_ENTRIES: u32 = 1 << 20;

const CITY_F0_TYPE: u32 = 0x03E4_21F0;
const STATE_TYPE: u32 = 0x0806_8AED;
const METADATA_TYPE: u32 = 0x0A98_EAF0;
const METADATA_INSTANCE: u32 = 0x4529_F96F;
const ED_TYPE: u32 = 0x03E4_21ED;
const UI_TYPE: u32 = 0x2F7D_0004;
const LOCALE_TABLE_GROUP: u32 = 0x02FA_BF01;
const PINNED_LOCALE_TABLE_INSTANCE: u32 = 0x477A_301C;
const LOCALE_TAG: &str = "en";
mod legacy;
mod locale;
mod migrate;
mod model;
mod output;
mod raster;
#[cfg(test)]
mod tests;

pub use migrate::migrate_legacy_region_mod;
pub use model::*;
pub use output::format_migrate_report;

use legacy::*;
use locale::*;
use output::*;
use raster::*;
