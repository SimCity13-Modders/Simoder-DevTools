#![forbid(unsafe_code)]

//! Host-only CLI (`simoder-convert`) that classifies legacy `.package` mods for conversion to Simoder mods.

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use simoder_convert::{
    InspectReport, ModReport, PackageSource, SourceError, VanillaIndex, collect_packages,
    format_migrate_report, format_schema4_report, inspect, inspect_schema4_mods,
    is_inside_game_install, keep_newest_versions, migrate_legacy_region_mod, write_report_file,
};
use simoder_mods::schema4::{ModRoute, detect_mod_route};

const USAGE: &str = "\
Usage:
  simoder-convert inspect --vanilla <file-or-dir>... --mods <file-or-dir>... [--json <report.json>]
  simoder-convert inspect --mods <schema-4-mod-dir>... [--json <report.json>]
  simoder-convert migrate --mod <legacy-region-mod-dir> --out <schema-4-mod-dir> [--json <report.json>]

Legacy conversion inspection: compares every resource of every mod .package with the same TGI in
the vanilla packages and prints how each mod would convert. Inputs are only read. --vanilla must
point at the game's own, unmodified packages: a modified install makes every comparison relative
to that modification. --vanilla and --mods may be repeated; directories are searched recursively
for *.package. Of vanilla packages named <Family>_<version>.package, only the newest version of
each family is used. Mods are taken in alphabetical file-name order, the legacy load order.

Schema 4 mod inspection: a --mods entry that is a Schema 4 mod folder (mod.toml with
schemaVersion = 4) is validated with the same validator crate the runtime loader runs
(simoder-mods::schema4::load_region_mod) and is reported per region with the validator's stable
RuleId, location and message, plus each city's extents, raster class, deposits, rasters and the
dictionary roles it uses. No --vanilla reference is needed for Schema 4 mods. The process exits 1
when any region is rejected or a mod has a mod-level refusal (0 when everything is valid).

--mods entries may be repeated. Legacy .package inputs and Schema 4 mod folders cannot be mixed
in one invocation: run inspect twice. A directory holding legacy region.toon / schema-2/3
manifests but no .package is inspected as Schema 4 and reports the migration rule id
(legacy-schema). The report is never written inside a SimCity installation.

migrate: converts one legacy region mod (region.toon + assets/*.package) into an editable Schema 4
source tree at --out (which must be absent or empty): mod.toml, region.toml, city.toml,
terrain.png (region F0 mip0 field; city F0 derives from it at each city position), non-zero deposit masks (city EGB
state maps, eco→class nearest replication), and UI images when present. The emitted tree is
validated with the same single validator as `inspect`; the legacy locale table, state EGBs and
ED/route/control/normal data are re-synthesized/authored outside this slice and listed as
skipped/unmapped in the report. The JSON migration report lists mapped/skipped/unmapped entries,
written file digests and round-trip anchors.";

/// Parsed `inspect` arguments.
struct InspectArgs {
    vanilla: Vec<PathBuf>,
    mods: Vec<PathBuf>,
    json: Option<PathBuf>,
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("inspect") => match parse_inspect_args(&args[1..]) {
            Ok(parsed) => run_inspect(&parsed),
            Err(message) => usage_error(&message),
        },
        Some("migrate") => match parse_migrate_args(&args[1..]) {
            Ok(parsed) => run_migrate(&parsed),
            Err(message) => usage_error(&message),
        },
        Some("-h" | "--help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => usage_error("expected a subcommand"),
    }
}

/// Print a usage error.
///
/// Returns exit code 2.
fn usage_error(message: &str) -> ExitCode {
    eprintln!("error: {message}\n\n{USAGE}");
    ExitCode::from(2)
}

/// Print a runtime error.
///
/// Returns exit code 1.
fn failure(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("error: {message}");
    ExitCode::FAILURE
}

/// Parse `inspect` options.
///
/// Returns the options, or a usage message.
fn parse_inspect_args(args: &[String]) -> Result<InspectArgs, String> {
    let mut parsed = InspectArgs {
        vanilla: Vec::new(),
        mods: Vec::new(),
        json: None,
    };
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(format!("{} needs a value", pair[0]));
        };
        let value = PathBuf::from(value);
        match flag.as_str() {
            "--vanilla" => parsed.vanilla.push(value),
            "--mods" => parsed.mods.push(value),
            "--json" => parsed.json = Some(value),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if parsed.mods.is_empty() {
        return Err("--mods is required".to_owned());
    }
    Ok(parsed)
}

/// Run `inspect`: load inputs, print the summary, write the JSON report.
///
/// Returns process exit code.
fn run_inspect(args: &InspectArgs) -> ExitCode {
    // Check the report path before the slow part, so a bad path fails fast.
    if let Some(path) = &args.json {
        match is_inside_game_install(path) {
            Ok(false) => {}
            Ok(true) => {
                return failure(format!(
                    "refusing to write the report into a SimCity installation: {}",
                    path.display()
                ));
            }
            Err(e) => return failure(e),
        }
    }
    // Route each --mods entry: Schema 4 mod folders go to the single validator crate, legacy
    // .package files/folders keep the existing conversion inspection.
    let mut legacy_mods: Vec<PathBuf> = Vec::new();
    let mut schema4_mods: Vec<PathBuf> = Vec::new();
    for entry in &args.mods {
        if is_schema4_mod_folder(entry) {
            schema4_mods.push(entry.clone());
        } else {
            legacy_mods.push(entry.clone());
        }
    }
    if schema4_mods.is_empty() && legacy_mods.is_empty() {
        return usage_error("--mods is required");
    }
    if !schema4_mods.is_empty() && !legacy_mods.is_empty() {
        return usage_error(
            "legacy .package inputs and Schema 4 mod folders cannot be mixed in one invocation; \
             run inspect separately for each kind",
        );
    }
    if !schema4_mods.is_empty() {
        return run_schema4_inspect(args, &schema4_mods);
    }
    if args.vanilla.is_empty() {
        return usage_error("--vanilla is required for legacy .package inputs");
    }
    let (vanilla, mods, superseded) = match load_inputs(&args.vanilla, &legacy_mods) {
        Ok(v) => v,
        Err(e) => return failure(e),
    };
    if superseded > 0 {
        println!(
            "vanilla: skipped {superseded} older versioned packages (newest version of each kept)"
        );
    }
    let report = inspect(&vanilla, &mods);
    print_summary(&report);
    match &args.json {
        Some(path) => match write_json(&report, path) {
            Ok(()) => {
                println!("report: {}", path.display());
                ExitCode::SUCCESS
            }
            Err(e) => failure(e),
        },
        None => ExitCode::SUCCESS,
    }
}

/// Parsed `migrate` arguments.
struct MigrateArgs {
    mod_dir: PathBuf,
    out: PathBuf,
    json: Option<PathBuf>,
}

/// Parse `migrate` options.
///
/// Returns the options, or a usage message.
fn parse_migrate_args(args: &[String]) -> Result<MigrateArgs, String> {
    let mut mod_dir: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut json: Option<PathBuf> = None;
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(format!("{} needs a value", pair[0]));
        };
        let value = PathBuf::from(value);
        match flag.as_str() {
            "--mod" => mod_dir = Some(value),
            "--out" => out = Some(value),
            "--json" => json = Some(value),
            other => return Err(format!("unknown option {other}")),
        }
    }
    let Some(mod_dir) = mod_dir else {
        return Err("--mod is required".to_owned());
    };
    let Some(out) = out else {
        return Err("--out is required".to_owned());
    };
    Ok(MigrateArgs { mod_dir, out, json })
}

/// Run `migrate`: convert one legacy region mod into an editable Schema 4 tree and report.
///
/// Returns process exit code 1 on any migration failure (fail-closed; the report is only written
/// for a tree that passed the single validator).
fn run_migrate(args: &MigrateArgs) -> ExitCode {
    if let Some(path) = &args.json {
        match is_inside_game_install(path) {
            Ok(false) => {}
            Ok(true) => {
                return failure(format!(
                    "refusing to write the report into a SimCity installation: {}",
                    path.display()
                ));
            }
            Err(e) => return failure(e),
        }
    }
    let report = match migrate_legacy_region_mod(&args.mod_dir, &args.out) {
        Ok(report) => report,
        Err(e) => return failure(format!("migration failed: {e}")),
    };
    print!("{}", format_migrate_report(&report));
    if let Some(path) = &args.json {
        let json = match serde_json::to_vec_pretty(&report) {
            Ok(json) => json,
            Err(e) => return failure(format!("cannot serialize migration report: {e}")),
        };
        if let Err(e) = write_report_file(path, &json) {
            return failure(e.to_string());
        }
        println!("report: {}", path.display());
    }
    ExitCode::SUCCESS
}

/// Collect and open the vanilla reference and the mod packages.
///
/// Returns the vanilla index, the mods in load order, and how many older vanilla versions were skipped.
fn load_inputs(
    vanilla_paths: &[PathBuf],
    mod_paths: &[PathBuf],
) -> Result<(VanillaIndex, Vec<PackageSource>, usize), SourceError> {
    let (kept, superseded) = keep_newest_versions(collect_packages(vanilla_paths)?);
    let vanilla = VanillaIndex::open(kept)?;
    let mods = collect_packages(mod_paths)?;
    Ok((vanilla, mods, superseded.len()))
}

/// Whether a `--mods` entry is a Schema 4 mod folder that the validator crate should inspect.
///
/// * A Schema 4 mod folder (`mod.toml` declaring `schemaVersion = 4`, valid or malformed) is
///   inspected by the validator.
/// * A directory that contains legacy `*.package` files is left to the legacy conversion path.
/// * A directory holding a legacy `region.toon` or schema-2/3 `mod.toml` (but no `.package`) is
///   sent to the Schema 4 inspector so it reports the migration rule id instead of failing as
///   "no packages".
/// * A file (a `.package`) is always legacy.
fn is_schema4_mod_folder(entry: &Path) -> bool {
    if !entry.is_dir() {
        return false;
    }
    if detect_mod_route(entry) == ModRoute::Schema4 {
        return true;
    }
    if contains_package(entry) {
        return false;
    }
    entry.join("mod.toml").is_file() || entry.join("region.toon").is_file()
}

/// Whether `dir` contains a legacy `*.package` file anywhere below it (symlinks not followed).
fn contains_package(dir: &Path) -> bool {
    let Ok(walker) = walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
    else {
        return false;
    };
    walker.iter().any(|entry| {
        entry.file_type().is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("package"))
    })
}

/// Run Schema 4 inspection and print the text report (+ optional JSON report).
///
/// Returns exit code 1 when any region is rejected or a mod has a mod-level refusal.
fn run_schema4_inspect(args: &InspectArgs, mods: &[PathBuf]) -> ExitCode {
    let report = inspect_schema4_mods(mods);
    print!("{}", format_schema4_report(&report));
    if let Some(path) = &args.json {
        let json = match serde_json::to_vec_pretty(&report) {
            Ok(json) => json,
            Err(e) => return failure(format!("cannot serialize report: {e}")),
        };
        if let Err(e) = write_report_file(path, &json) {
            return failure(e.to_string());
        }
        println!("report: {}", path.display());
    }
    if report.is_valid() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// Print the per-mod summary, conflicts and totals.
fn print_summary(report: &InspectReport) {
    println!(
        "vanilla: {} packages, {} resources; mods: {}",
        report.vanilla_packages,
        report.vanilla_resources,
        report.mods.len()
    );
    for m in &report.mods {
        print_mod(m);
    }
    println!(
        "conflicts: {} TGIs touched by more than one mod",
        report.conflicts.len()
    );
    let totals: Vec<String> = report
        .totals
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    println!("totals: {}", totals.join(" "));
}

/// Print one mod's line, plus refusal and review notes.
fn print_mod(m: &ModReport) {
    let counts: Vec<String> = m.counts.iter().map(|(k, v)| format!("{k}={v}")).collect();
    println!(
        "{:>4}  {:<18}  {}  [{}]",
        m.load_order,
        m.target.name(),
        m.name,
        counts.join(" ")
    );
    if let Some(reason) = &m.refused {
        println!("      refused: {reason:?}");
    }
    let differing = m
        .resources
        .iter()
        .filter(|r| r.shadowed_copies_differ)
        .count();
    if differing > 0 {
        println!(
            "      review: {differing} TGI(s) have later, differing copies the game never loads"
        );
    }
}

/// Serialize the report and write it outside any SimCity installation.
///
/// Returns error text on failure.
fn write_json(report: &InspectReport, path: &std::path::Path) -> Result<(), String> {
    let json =
        serde_json::to_vec_pretty(report).map_err(|e| format!("cannot serialize report: {e}"))?;
    write_report_file(path, &json).map_err(|e| e.to_string())
}
