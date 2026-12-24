#![forbid(unsafe_code)]

//! Bounded reading and decoding of legacy region-mod packages and their metadata/state entries.

use super::*;

/// A parsed legacy package: ordered entries and their payloads.
pub(super) struct LegacyPackage {
    pub(super) path: String,
    pub(super) sha256: String,
    pub(super) entries: Vec<(Tgi, Vec<u8>)>,
}

impl LegacyPackage {
    pub(super) fn find(&self, type_id: u32, group: u32, instance: u32) -> Option<(Tgi, &[u8])> {
        let wanted = Tgi {
            type_id,
            group,
            instance,
        };
        self.entries
            .iter()
            .find(|(tgi, _)| *tgi == wanted)
            .map(|(tgi, payload)| (*tgi, payload.as_slice()))
    }

    pub(super) fn by_type(&self, type_id: u32) -> Vec<(Tgi, &[u8])> {
        self.entries
            .iter()
            .filter(|(tgi, _)| tgi.type_id == type_id)
            .map(|(tgi, payload)| (*tgi, payload.as_slice()))
            .collect()
    }
}

pub(super) fn read_legacy_package(
    mod_dir: &Path,
    relative: &str,
) -> Result<LegacyPackage, MigrateError> {
    let path = mod_dir.join(relative);
    let metadata = fs::metadata(&path).map_err(|source| MigrateError::Io {
        path: path.clone(),
        source,
    })?;
    if metadata.len() > MAX_PACKAGE_BYTES {
        return Err(MigrateError::InvalidInput(format!(
            "legacy package {} is {} bytes, limit is {MAX_PACKAGE_BYTES}",
            path.display(),
            metadata.len()
        )));
    }
    let bytes = fs::read(&path).map_err(|source| MigrateError::Io {
        path: path.clone(),
        source,
    })?;
    let package = MemoryPackage::parse_with_limits(
        &bytes,
        MemoryParseLimits {
            max_input_bytes: bytes.len(),
            max_entries: MAX_PACKAGE_ENTRIES,
        },
    )
    .map_err(|error| {
        MigrateError::InvalidInput(format!(
            "cannot parse legacy package {}: {error}",
            path.display()
        ))
    })?;
    let mut entries = Vec::with_capacity(package.entries().len());
    for entry in package.entries() {
        let payload = package.read(entry, MAX_RESOURCE_BYTES).map_err(|error| {
            MigrateError::InvalidInput(format!(
                "cannot read legacy entry {:08X}:{:08X}:{:08X} from {}: {error}",
                entry.id.type_id,
                entry.id.group,
                entry.id.instance,
                path.display()
            ))
        })?;
        entries.push((
            Tgi {
                type_id: entry.id.type_id,
                group: entry.id.group,
                instance: entry.id.instance,
            },
            payload,
        ));
    }
    Ok(LegacyPackage {
        path: relative.to_string(),
        sha256: sha256_hex(&bytes),
        entries,
    })
}

/// The state entry the migrator decoded (city or region).
pub(super) struct DecodedState {
    pub(super) tgi: Tgi,
    pub(super) environment: u32,
    pub(super) maps: Vec<simoder_mods::schema4::StateMap>,
}

pub(super) fn decode_state_entries(
    packages: &[LegacyPackage],
) -> (Vec<DecodedState>, Vec<(Tgi, String)>) {
    let mut decoded = Vec::new();
    let mut failures = Vec::new();
    for package in packages {
        for (tgi, payload) in package.by_type(STATE_TYPE) {
            match gunzip_state(payload) {
                Ok(raw) => match decode_state_prefix(&raw) {
                    Ok((header, maps, _offset)) => decoded.push(DecodedState {
                        tgi,
                        environment: header.environment,
                        maps,
                    }),
                    Err(error) => failures.push((tgi, format!("state prefix: {error}"))),
                },
                Err(error) => failures.push((tgi, format!("gzip: {error}"))),
            }
        }
    }
    (decoded, failures)
}

/// Best-effort template metadata: template display name and the city uids in metadata order.
pub(super) fn read_metadata(packages: &[LegacyPackage]) -> Option<(Tgi, String, Vec<u32>)> {
    for package in packages {
        for (tgi, payload) in package.entries.iter() {
            if tgi.type_id != METADATA_TYPE || tgi.instance != METADATA_INSTANCE {
                continue;
            }
            let Ok(json) = serde_json::from_slice::<serde_json::Value>(payload) else {
                continue;
            };
            let Some(name) = json.get("name").and_then(|value| value.as_str()) else {
                continue;
            };
            let uids = json
                .get("map")
                .and_then(|map| map.get("cities"))
                .and_then(|cities| cities.as_array())
                .map(|cities| {
                    cities
                        .iter()
                        .map(|city| {
                            city.get("uid")
                                .and_then(|uid| uid.as_str())
                                .and_then(|uid| uid.parse::<u32>().ok())
                                .unwrap_or(0)
                        })
                        .collect()
                })
                .unwrap_or_default();
            return Some((*tgi, name.to_string(), uids));
        }
    }
    None
}
