#![forbid(unsafe_code)]

//! Host-only CLI (`simoder-convert`) that classifies legacy `.package` mods for conversion to Simoder mods.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use simoder_convert::{VanillaIndex, collect_packages, inspect, keep_newest_versions};

const USAGE: &str = "\
Usage:
  simoder-convert inspect --vanilla <file-or-dir>... --mods <file-or-dir>... [--json <report.json>]

Compares every resource of every mod .package with the same TGI in the vanilla packages
and prints how each mod would convert. Inputs are only read. --vanilla and --mods may be
repeated; directories are searched recursively for *.package. Of vanilla packages named
<Family>_<version>.package, only the newest version of each family is used. Mods are taken
in alphabetical file-name order, the legacy load order.";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("inspect") => run_inspect(&args[1..]),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => usage_error("expected a subcommand"),
    }
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("error: {message}\n\n{USAGE}");
    ExitCode::from(2)
}

fn run_inspect(args: &[String]) -> ExitCode {
    let mut vanilla_inputs: Vec<PathBuf> = Vec::new();
    let mut mod_inputs: Vec<PathBuf> = Vec::new();
    let mut json_out: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        let Some(value) = args.get(i + 1) else {
            return usage_error(&format!("{} needs a value", args[i]));
        };
        match args[i].as_str() {
            "--vanilla" => vanilla_inputs.push(PathBuf::from(value)),
            "--mods" => mod_inputs.push(PathBuf::from(value)),
            "--json" => json_out = Some(PathBuf::from(value)),
            other => return usage_error(&format!("unknown option {other}")),
        }
        i += 2;
    }
    if vanilla_inputs.is_empty() || mod_inputs.is_empty() {
        return usage_error("both --vanilla and --mods are required");
    }
    if let Some(path) = &json_out
        && is_inside_game_install(path)
    {
        eprintln!(
            "error: refusing to write the report into a SimCity installation: {}",
            path.display()
        );
        return ExitCode::FAILURE;
    }

    let mut superseded = Vec::new();
    let result = collect_packages(&vanilla_inputs)
        .and_then(|found| {
            let (kept, older) = keep_newest_versions(found);
            superseded = older;
            VanillaIndex::open(kept)
        })
        .and_then(|vanilla| Ok((vanilla, collect_packages(&mod_inputs)?)));
    let (vanilla, mods) = match result {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    if !superseded.is_empty() {
        println!(
            "vanilla: skipped {} older versioned packages (newest version of each kept)",
            superseded.len()
        );
    }

    let report = inspect(&vanilla, &mods);

    println!(
        "vanilla: {} packages, {} resources; mods: {}",
        report.vanilla_packages,
        report.vanilla_resources,
        report.mods.len()
    );
    for m in &report.mods {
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

    if let Some(path) = json_out {
        let json = match serde_json::to_vec_pretty(&report) {
            Ok(j) => j,
            Err(e) => {
                eprintln!("error: cannot serialize report: {e}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(e) = fs::write(&path, json) {
            eprintln!("error: cannot write {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
        println!("report: {}", path.display());
    }
    ExitCode::SUCCESS
}

/// True when `path` or any ancestor directory holds `SimCity.exe`.
fn is_inside_game_install(path: &Path) -> bool {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map(|d| d.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    absolute.ancestors().skip(1).any(|dir| {
        dir.join("SimCity.exe").is_file() || dir.join("SimCity").join("SimCity.exe").is_file()
    })
}
