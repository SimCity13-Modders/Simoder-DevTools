# Mod conversion and Schema 4 inspection (`simoder-convert`)

`simoder-convert` is a host-only tool for turning legacy SimCity (2013) `.package` mods into
Simoder mods and for inspecting Schema 4 region mods. Both modes are **read-only**: `inspect`
classifies every legacy mod/resource and reports what each would become, or validates Schema 4 mod
folders with the runtime loader's own validator. It writes nothing except an optional JSON report.

```powershell
cargo run --release --bin simoder-convert -- inspect `
  --vanilla "<SimCity>\SimCityData" `
  --vanilla "<SimCity>\SimCityUserData\EcoGame" `
  --mods C:\mods\legacy `
  --json C:\mods\inspect.json
```

`--vanilla` and `--mods` accept files or directories (searched recursively for `*.package`) and
may be repeated. The vanilla packages are the user's own installation, read in place.

**The vanilla packages must be unmodified.** Some legacy mods are installed by editing a retail
package in place, keeping its name. Pointing `--vanilla` at such an install makes every
comparison relative to that edit: the edit itself is invisible, and other mods look like changes
against it. Use a clean install, or restore the original packages first. The report lists the
reference packages under `vanilla_package_names`, so a result can be traced back to its baseline.

## Schema 4 mod inspection

A `--mods` entry that is a Schema 4 mod folder (`mod.toml` with `schemaVersion = 4`) is validated by
`simoder-convert` **through the single validator crate**, `simoder-mods`:
`simoder_mods::schema4::load_region_mod` is the same parser/validator the runtime loader
(`simoder-d3d9`) runs. This tool owns no Schema 4 rule, role, dictionary entry or extent ladder;
rule ids, locations, messages, the resource dictionary (`roleDictionaryVersion`) and the derived
city profile are the validator's own. The validator contract lives in the Simoder repository:
`crates/simoder-mods/src/schema4` (module docs and `RuleId`, whose kebab-case strings are the
public contract cited by logs, the Mods list, CI and this CLI) and ADR-0004.

```powershell
cargo run --release --bin simoder-convert -- inspect `
  --mods C:\mods\simoder.small `
  --json C:\mods\schema4-inspect.json
```

No `--vanilla` reference is needed for Schema 4 mods. Legacy `.package` inputs keep the conversion
inspection above (`--vanilla` required); a Schema 4 mod folder needs no retail packages.

What is reported, per mod (input order) and per region (the validator's lexical order):

- mod-level refusal (no regions): invalid `mod.toml`, a legacy `region.toon` / schema-2/3 layout
  (`legacy-schema` with its migration message), a `.package`/`.scmod`/`DBPF` container anywhere in
  the mod (`disallowed-container`), unsafe paths, I/O — with `RuleId`, location and message;
- valid region: name, extent, locale keys, icon, `imageSlots`, each city's extents, raster class
  (`rasterWidth` × `rasterHeight`), derived profile (`sideMeters`, `ecoSide`, `f0Side`,
  `physicsFace`, `controlRtSide`, `layerVariant`), declared deposits (dictionary role + native
  instance id), `[rasters]` table and the dictionary roles the region uses;
- rejected region: name and the validator's `[rule] location: message`; one rejected region never
  hides its valid siblings.

Text output is printed to stdout; `--json <file>` additionally writes the machine-readable report
(`schema: "simoder.convert.schema4-inspect.v1"`, `validator: "simoder-mods::schema4"`,
`roleDictionaryVersion`, `mods[]` with `valid`, `regions[]`, `cities[]`, `error`). The JSON report
is never written inside a SimCity installation (same rule as the legacy report).

**Single rule source & parity.** `inspect` calls `simoder-mods::schema4::load_region_mod` (the runtime loader's own validator); it adds JSON formatting only. Rule ids, locations, messages and region order are identical between the loader bridge and the CLI — pinned by `crates/simoder-convert/tests/inspect_schema4_parity.rs` (9 shared fixtures) and `Simoder/crates/simoder-mods/tests/schema4_surface_parity.rs` (loader bridge ↔ validator). The host-side MCP surface is implemented in `crates/simoder-authoring-mcp` (`region_validate`, stdio JSON-RPC 2.0) and returns the same report contract (inspect JSON plus top-level `valid`); see `Simoder/docs/formats/region-mods.md` "Validator surfaces (single rule source)" for how to run it. The in-game `Simoder-DevTools-MCP` (`simoder-mcp` native DLL) is unchanged and remains game-session routed.

Exit codes: `0` when every inspected mod and region is valid, `1` when any region is rejected or a
mod has a mod-level refusal (the report still lists every outcome), `2` for usage errors.

Routing and compatibility:

- A `.package` file, or a directory containing legacy `*.package` files, keeps the existing
  conversion-inspection path unchanged.
- A directory holding a legacy `region.toon` or schema-2/3 `mod.toml` but no `.package` is sent to
  the Schema 4 inspector so it reports `legacy-schema` instead of failing as "no packages".
- Legacy `.package` inputs and Schema 4 mod folders cannot be mixed in one invocation (usage error);
  run `inspect` separately for each kind.
- Allocation preview (slot/environment assignment) is **not** part of this slice: no cheap public
  allocation-only entry exists yet (`prepare_schema4_mods` synthesizes packages); authoring and the
  legacy → Schema 4 migrator are the next slice.

## Legacy region mod → Schema 4 source tree (`migrate`)

`migrate` converts one legacy region mod (`region.toon` + `assets/*.package`, for example the
shipped 8 km SuperFlat region) into the editable Schema 4 source tree:

```powershell
cargo run --release --bin simoder-convert -- migrate `
  --mod C:\mods\simoder.superflat-region `
  --out C:\mods\simoder.superflat-region-schema4 `
  --json C:\mods\schema4-migrate.json
```

`--out` must be absent or empty and is never written inside a SimCity installation. Legacy bytes are
untrusted: packages are read within the same byte/entry bounds as `inspect`, payload shapes are
checked exactly, and round-trips are verified before the tree is accepted. The emitted tree is
validated with the loader's single validator (`inspect_schema4_mod`, i.e. `load_region_mod`); if a
region is rejected, the migration fails with the validator's rule ids instead of reporting success.

| Emitted file | Legacy source | Round-trip check |
| --- | --- | --- |
| `regions/<region>/terrain.png` (4096² L16 PNG) | region F0 mip0 tiles `03E421F0:<regionEnv>:<instance>` (16×16 × 256²) | `f0_pyramid(field)` reproduces all 341 legacy tiles byte for byte |
| `cities/<city>/masks/<kind>.png` | city EGB state deposit maps (`coal`/`ore`/`oil`/`water` = `0xD779C976`/`0xD74AF22B`/`0x76D10FF2`/`0x0F92DC56`), non-zero only | `masks_downsample(mask, class, eco)` returns the legacy eco map exactly (nearest `class/eco` replication; v1 8 km: 512→1024, 2×) |
| `images/map.png`, `images/loading-backdrop.png`, `images/browse-sell-sheet.png`, `images/thumb.png` | UI entries `2F7D0004:0:<fnv1(template_rule)>` | PNG signature checked, bytes copied unchanged |
| `locale/en.toml` (flat canonical keys `region.<region>.name|description`, `city.<city>.name|description`) | legacy merged locale table (`0A98EAF0:02FABF01:*`, BOM + JSON), **pinned hash anchors only** | round-trips through `parse_locale_file`; loader/synthesis emits a `locale.en` table |
| `mod.toml`, `regions/<region>/region.toml`, `regions/<region>/cities/<city>/city.toml` | legacy declaration (`region.toon`) + template metadata JSON + T1/T3/T4 rules | emitted tree passes `inspect_schema4_mod` |

Mapping notes:

- **No per-city `height.png`.** City F0 entries (`03E421F0:<cityEnv>:8238C400`) are still verified
   against `city_f0_payload(words, class)` and reported (`city_f0_payload_sha256` /
   `height_words_sha256`), but emit no file: R6c retired per-city height rasters and derives each
   city's F0 from `regions/<region>/terrain.png` at its `[map.cities]` position. Earlier migrations
   that wrote `height.png` must have it removed and `[rasters] terrain.height` deleted
   (`retired-city-height`).
- Region name = legacy region id; city name = legacy city box id; extents = the declaration's city
  side (region extents use the same side for v1 single-city); T3 authored class =
  `authored_raster_class_for_profile` (8 km → 1024); levels use canonical keys
  `region.<region>.name|description` and `city.<city>.name|description` (plus `nameKey` /
  `descriptionKey`).
- `[rasters]` lists, when non-zero, `deposits.ore = <class>` / `deposits.oil = <class>` (the T3
   policy family; `terrain.height` is retired); `deposits = [...]` lists every non-zero mask
  (`city.deposits.<kind>` in coal/ore/oil/water order).
- `city.egb` is omitted (the runtime re-synthesizes the city state at mount); the region state
  header is read for the region-group environment and the city state for deposit maps. State EGBs,
  region ED tiles, control/normal/routes/portals/units and UI registries are **not** migrated — the
  runtime re-synthesizes them or they are framework-owned; they are listed as `skipped` /
  `unmapped` in the report.
- **Locale**: the legacy merged locale table (`0A98EAF0:02FABF01:477A301C`, BOM + JSON keyed by
  `fnv1` hashes of the authored `<slug>_region_name|_region_description|_city_name|_city_description`
  keys) stores only hashes, so authored key strings are unrecoverable in general. Four shipped
  hashes are **pinned anchors** (`0x384614f4` region-name "Half Coast", `0x2d9fdcc1`
  region-description "An eight-kilometre coast with one city.", `0x944da9f3` city-name "East
  Shore", `0xffed1a1c` city-description "A highway crosses the eastern half."); a matching hash maps
  its package value to the canonical key the migrated TOMLs reference. Any other hash is **never
  guessed**: its value is preserved verbatim in the migration report under `localeTodos` (TODO for
  the author to map) and is not emitted. The emitted `locale/en.toml` is validated through the
  Schema 4 `parse_locale_file` round-trip; with the shipped anchors the loader/synthesis emits a
  usable `locale.en` table. For a multi-city region the legacy city-name/description anchors map the
  first declared city; further legacy city locale keys appear as `localeTodos`.
- The report (`schema: "simoder.convert.schema4-migrate.v1"`) lists `mapped`, `skipped`, `unmapped`
  (grouped by TGI) entries, written file digests, round-trip digests and observed anchors; it is
  also printed as text. Verified against the installed shipped 8 km SuperFlat package (ignored test
  `the_shipped_superflat_mod_migrates_with_anchor_parity`): template `OpenSCPHalfCoast`, city uid
  1026, city env `0xE11F2425`, region env `0x6BEC5DFF`, the consumed legacy city F0 payload digest
  (`city_f0_payload_sha256`, flat 5696) and the emitted 341-tile F0 instance-set digest.
- **Multi-city**: a legacy declaration with 2+ cities (`city[2]{box,environment,sideMeters,controlRtSide}:`)
  migrates each city to `regions/<region>/cities/<city>/` with its own `masks/` and
  `city.toml`. Per-city F0 is located by the city's **environment group** (`03E421F0:<cityEnv>:*`):
  a group with exactly one F0 entry is that city's height (the legacy per-city instance formula is
  not pinned; two or more distinct instances in one group are refused, never guessed). The city
  state is the EGB entry whose header environment equals the city environment; the region state is
  the 128² state in an environment no city claims. Metadata `map.cities[].uid` anchors are reported
  per city in declaration order; region extents = max city extent. Missing city F0/state fails
  closed naming the city and TGI group.
- 4/32 km extents follow the same T3 class ladder (mask resampling requires a power-of-two
  class/eco ratio).

## Untrusted input

Mod packages are treated as untrusted. A package index declares each resource's decoded size,
and decoding allocates that much up front, so every read is bounded by `ReadLimits`:

| Limit | Default | Over the limit |
| --- | --- | --- |
| `max_package_bytes` | 1 GiB on disk | Package refused |
| `max_entries` | 1 Mi index entries | Package refused |
| `max_package_decoded_bytes` | 4 GiB declared in total | Package refused |
| `max_resource_bytes` | 256 MiB declared per resource | Resource refused (`resource_too_large`); also applied to vanilla copies |

A package file is opened once and read through a bounded reader, so a file that grows after
its size check still cannot exceed `max_package_bytes`. Payloads are decoded one at a time, and duplicated TGIs keep only a digest per copy, so memory
stays near the largest single resource. Library callers can pass their own limits to
`inspect_with_limits`.

## Report output

The JSON report is never written inside a SimCity installation: a directory holding
`SimCity.exe` or `SimCity/SimCity.exe`, checked on the canonical path, so symlinks, junctions
and `..` are resolved first. An existing target that is a link into an install is refused too.
The report is written to a new temporary file in the same directory, created exclusively under
a random name so it can never be a pre-existing link, and renamed into place, so a link at the
target path is replaced, never written through.

## Classification

Each mod resource is compared with the resource of the same `TYPE:GROUP:INSTANCE` in the vanilla
reference, after RefPack decompression.

| Class | Rule | Conversion target |
| --- | --- | --- |
| `float_delta` | PROP (`0x00B1B104`) on both sides; the only differences are scalar floats that already exist in vanilla. | Schema 2 `simoder.authoring` float patches. No binary payload. |
| `prop_delta` | PROP on both sides with any other difference: non-float value, changed type or shape, added or removed property. | Schema 3 `replace`. |
| `replaced` | Non-PROP resource whose bytes differ, or a PROP that either side fails to parse. | Schema 3 `replace`. |
| `new` | TGI absent from the vanilla reference. | Schema 3 `add`. |
| `identical` | Byte-identical to vanilla. | Dropped. |
| `equivalent` | PROP with the same typed values in a different order or encoding. | Dropped. |
| `blank` | The stored payload is entirely zero bytes and either fails to decode or is longer than 4 bytes (seen in a real mod whose tool wrote index entries but no data). Exactly 4 zero bytes is a valid empty property list and is compared normally. | Dropped, so the vanilla resource stays in effect. |
| refused | Package-info header TGI (`0x00B1B104:0x40404000:*`), an unreadable resource or package, or anything over a read limit. | Not exported. |

Unchanged game data is never re-exported, which is why `identical` and `equivalent` resources are
dropped rather than copied.

## Duplicate TGIs inside one package

When one package lists the same TGI more than once, retail SimCity uses the **first index
entry**. The converter does the same: it classifies only that entry and records the others as
`shadowed_copies`. When a shadowed copy has different bytes, `shadowed_copies_differ` is set.
The output is still correct, since it matches what the game loads, but such packages deserve a
manual look: some reuse one TGI for genuinely different models, and the shadowed ones never
appear in game, with or without conversion.

The rule was checked in game on 2026-12-12 (retail `SimCity.exe` 10.3.6.0, SHA-256
`4e5f136a…6d35`), not taken from documentation. A test package in `SimCityData` held two copies
of the full-screen region-preview PNGs (`0x2F7D0004:0x00000000:*`), one red and one blue, in four
layouts:

| First index entry | Payload stored first | Larger payload | Shown in game |
|---|---|---|---|
| A | A | A | A |
| A | **B** | A | A |
| A | A | **B** | A |
| B | B | B | B |

Neither payload position nor size changes the result: index order decides. This matches
`dbpf`'s first-match lookup. OpenSC5's lookup, which keeps the last match, does not match retail.

## Conversion targets

Each mod gets one overall target:

| Target | Meaning |
| --- | --- |
| `authoring_patches` | Only `float_delta` resources. |
| `raw_resources` | Only `prop_delta`, `replaced` or `new` resources. |
| `split` | Both kinds. |
| `no_changes` | Everything was dropped. |
| `refused` | At least one refusal. |

Floats are compared by bit pattern, so `NaN` equals itself and `0.0` differs from `-0.0`.

## Order and conflicts

Legacy mods load in alphabetical file-name order, so mods are processed in case-insensitive
file-name order and get a 1-based `load_order`. Any TGI changed by more than one mod is listed
under `conflicts` with the mods in that order and whether their bytes agree.

Which copy the game keeps when packages collide is **not verified yet**. The report records the
order without claiming a winner.

A retail install keeps older content versions of its script packages side by side
(`SimCityUserData\EcoGame\SimCity-Scripts_<version>.package` and similar). For vanilla packages
named `<Family>_<version>.package`, only the highest version of each family per directory is
used; the CLI prints how many older ones it skipped. This assumes the highest version is the one
the game loads.

When several remaining vanilla packages carry the same TGI, the first in vanilla file-name order
is the reference. `vanilla_copies` and `vanilla_copies_differ` show when that choice matters.

## Report contents

The JSON report holds TGIs, payload sizes, SHA-256 digests, property hashes, property type names
and the old and new scalar float values. It never contains resource payloads.

## Host-side MCP: `region_validate`

`crates/simoder-authoring-mcp` is a small host-side stdio MCP server (JSON-RPC 2.0: `initialize`,
`tools/list`, `tools/call`). Its single tool, `region_validate`, takes `{ "path": "<mod
directory>" }` and returns the same `simoder.convert.schema4-inspect.v1` report as `inspect --json`
(rule ids, locations, messages, lexical region order) plus a top-level `valid` boolean. It calls
`inspect_schema4_mods` from this crate, so it uses the same validator (`load_region_mod`) and
needs no game session or Simoder runtime.

```powershell
cargo run -p simoder-authoring-mcp --offline
# {"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"region_validate","arguments":{"path":"C:\\mods\\example"}}}
```

The tool is read-only and bounded (max path 4096 bytes, max request line 1 MiB, symlink/reparse
roots rejected). Findings are a successful tool call with `valid: false`; `isError: true` is only
for unreadable/invalid paths or protocol errors. Tests: `crates/simoder-authoring-mcp/tests/
mcp_protocol.rs` (handshake/`tools/list`/`tools/call`, validator+inspect parity on the shared
fixtures, path errors, bounded lines, read-only tree snapshot).

## Not covered yet

- Writing Schema 2 / Schema 3 mods (`export`); Schema 4 mod authoring/export beyond the migrated
  tree; automatic mapping of unpinned legacy locale hash keys (`localeTodos` are reported, never
  guessed) and extra-city locale entries for multi-city regions; per-city legacy F0 instance
  formula (migration uses the environment-group rule).
- Property names: properties are reported by hash.
- Whether converted Schema 3 resources behave in game like the original package.
- Schema 4 allocation preview (slot/environment assignment) in `inspect` — see the Schema 4 section.
