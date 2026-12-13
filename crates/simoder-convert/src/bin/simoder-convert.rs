#![forbid(unsafe_code)]

//! Host-only CLI (`simoder-convert`) that classifies legacy `.package` mods for conversion to Simoder mods.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use simoder_convert::{
    InspectReport, ModReport, PackageSource, SourceError, VanillaIndex, collect_packages, inspect,
    is_inside_game_install, keep_newest_versions, write_report_file,
};

const USAGE: &str = "\
Usage:
  simoder-convert inspect --vanilla <file-or-dir>... --mods <file-or-dir>... [--json <report.json>]

Compares every resource of every mod .package with the same TGI in the vanilla packages
and prints how each mod would convert. Inputs are only read. --vanilla must point at the
game's own, unmodified packages: a modified install makes every comparison relative to that
modification. --vanilla and --mods may be repeated; directories are searched recursively for
*.package. Of vanilla packages named <Family>_<version>.package, only the newest version of
each family is used. Mods are taken in alphabetical file-name order, the legacy load order.
The report is never written inside a SimCity installation.";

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
    if parsed.vanilla.is_empty() || parsed.mods.is_empty() {
        return Err("both --vanilla and --mods are required".to_owned());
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
    let (vanilla, mods, superseded) = match load_inputs(args) {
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

/// Collect and open the vanilla reference and the mod packages.
///
/// Returns the vanilla index, the mods in load order, and how many older vanilla versions were skipped.
fn load_inputs(
    args: &InspectArgs,
) -> Result<(VanillaIndex, Vec<PackageSource>, usize), SourceError> {
    let (kept, superseded) = keep_newest_versions(collect_packages(&args.vanilla)?);
    let vanilla = VanillaIndex::open(kept)?;
    let mods = collect_packages(&args.mods)?;
    Ok((vanilla, mods, superseded.len()))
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
