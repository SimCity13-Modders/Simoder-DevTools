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
may be repeated. The vanilla packages are the user's own installation, read in place. The tool
refuses to write its report inside a SimCity installation.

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
| refused | Package-info header TGI (`0x00B1B104:0x40404000:*`), the same TGI twice in one package with different bytes, or an unreadable resource or package. | Not exported. |

Unchanged game data is never re-exported, which is why `identical` and `equivalent` resources are
dropped rather than copied.

When one package holds the same TGI more than once with identical bytes, the copies collapse
into one entry, recorded as `identical_duplicates`. Differing copies are refused, because which
one the game uses is not verified.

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
