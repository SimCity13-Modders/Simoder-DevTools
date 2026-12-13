# Legacy `.package` mod conversion (`simoder-convert`)

`simoder-convert` is a host-only tool for turning legacy SimCity (2013) `.package` mods into
Simoder mods. This first stage is **read-only**: `inspect` classifies every mod and resource and
reports what each would become. It writes nothing except an optional JSON report.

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

## Not covered yet

- Writing Schema 2 / Schema 3 mods (`export`), and validating them with `simoder-mods`.
- Property names: properties are reported by hash.
- Whether converted Schema 3 resources behave in game like the original package.
