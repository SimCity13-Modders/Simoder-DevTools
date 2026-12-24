#![forbid(unsafe_code)]

//! Output-directory guards, file writes and the human-readable migration report.

use super::*;

/// Migration output directory state.
pub(super) fn prepare_output(out_dir: &Path) -> Result<(), MigrateError> {
    if crate::output::is_inside_game_install(out_dir)
        .map_err(|error| MigrateError::InvalidInput(error.to_string()))?
    {
        return Err(MigrateError::InvalidInput(format!(
            "refusing to write a migrated tree inside a SimCity installation: {}",
            out_dir.display()
        )));
    }
    if out_dir.exists() {
        if !out_dir.is_dir() {
            return Err(MigrateError::InvalidInput(format!(
                "output path exists and is not a directory: {}",
                out_dir.display()
            )));
        }
        let non_empty = fs::read_dir(out_dir)
            .map_err(|source| MigrateError::Io {
                path: out_dir.to_path_buf(),
                source,
            })?
            .next()
            .is_some();
        if non_empty {
            return Err(MigrateError::InvalidInput(format!(
                "output directory must be absent or empty: {}",
                out_dir.display()
            )));
        }
    }
    fs::create_dir_all(out_dir).map_err(|source| MigrateError::Io {
        path: out_dir.to_path_buf(),
        source,
    })
}

pub(super) fn write_file(
    out_dir: &Path,
    relative: &str,
    bytes: &[u8],
) -> Result<MigratedFile, MigrateError> {
    let path = out_dir.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| MigrateError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    fs::write(&path, bytes).map_err(|source| MigrateError::Io {
        path: path.clone(),
        source,
    })?;
    Ok(MigratedFile {
        path: relative.to_string(),
        bytes: bytes.len() as u64,
        sha256: sha256_hex(bytes),
    })
}

/// Render a migration report as human-readable text for the CLI.
pub fn format_migrate_report(report: &MigrateReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "schema4 migrate: {} → {}\n",
        report.source_mod, report.output
    ));
    out.push_str(&format!(
        "region '{}' ({} m, region env {}): {} cities, template '{}'\n",
        report.region,
        report.side_meters,
        report.region_environment,
        report.cities.len(),
        report.template_name
    ));
    for city in &report.cities {
        out.push_str(&format!(
            "  city '{}': {}x{} m, class {} px, legacy env {}, uid {}, F0 instance {}, deposits {:?}\n",
            city.name,
            city.width_meters,
            city.height_meters,
            city.raster_class,
            city.legacy_environment,
            city.city_uid,
            city.f0_instance,
            city.deposits
        ));
    }
    out.push_str(&format!(
        "packages: {}; mapped: {}; skipped: {}; unmapped: {}; files: {}\n",
        report.packages.len(),
        report.mapped.len(),
        report.skipped.len(),
        report.unmapped.len(),
        report.files.len()
    ));
    if let Some(locale) = &report.locale {
        out.push_str(&format!(
            "locale: {} ({} canonical keys, pinned anchors only)\n",
            locale.file,
            locale.keys.len()
        ));
        for (key, value) in &locale.keys {
            out.push_str(&format!("  {key} = {value:?}\n"));
        }
    } else {
        out.push_str("locale: none emitted\n");
    }
    for todo in &report.locale_todos {
        out.push_str(&format!(
            "  locale TODO {} = {:?} — {}\n",
            todo.hash, todo.value, todo.note
        ));
    }
    for file in &report.files {
        out.push_str(&format!(
            "  wrote {} ({} B, sha256 {})\n",
            file.path, file.bytes, file.sha256
        ));
    }
    if !report.skipped.is_empty() {
        out.push_str("skipped:\n");
        for entry in &report.skipped {
            out.push_str(&format!("  {} — {}\n", entry.tgi, entry.reason));
        }
    }
    if !report.unmapped.is_empty() {
        out.push_str("unmapped (not represented in Schema 4 v1):\n");
        for entry in &report.unmapped {
            out.push_str(&format!(
                "  {} × {} ({} B)\n",
                entry.tgi, entry.count, entry.bytes
            ));
        }
    }
    out
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex::encode(digest)
}
