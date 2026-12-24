#![forbid(unsafe_code)]

//! Pinned legacy locale-table mapping and `locale/en.toml` rendering.

use super::*;

/// Pinned legacy locale hashes (`fnv1` of the authored `<slug>_<role>` keys) → canonical Schema 4
/// key role. Only these four hashes are pinned; any other hash is reported as a TODO, never guessed.
pub(super) const PINNED_LOCALE_ANCHORS: [(&str, &str); 4] = [
    ("384614f4", "region-name"),
    ("2d9fdcc1", "region-description"),
    ("944da9f3", "city-name"),
    ("ffed1a1c", "city-description"),
];

/// Canonical Schema 4 locale key for a pinned role and the migrated names.
pub(super) fn canonical_locale_key(role: &str, region: &str, city: &str) -> String {
    match role {
        "region-name" => format!("region.{region}.name"),
        "region-description" => format!("region.{region}.description"),
        "city-name" => format!("city.{city}.name"),
        "city-description" => format!("city.{city}.description"),
        other => format!("unpinned.{other}"),
    }
}

/// Parse the legacy merged locale table (`0A98EAF0:02FABF01:*`, BOM + JSON string map) into
/// canonical `en` locale keys plus TODOs for unmappable hash keys.
///
/// Values are taken verbatim from the package for the four pinned key hashes; unknown hashes are
/// never guessed into keys (the authored key strings are not stored in the package) — they are
/// returned as [`LocaleTodo`] entries for the author. A malformed/absent table records a TODO and
/// no locale file is emitted.
pub(super) fn plan_locale(
    packages: &[LegacyPackage],
    region: &str,
    city: &str,
) -> (
    Option<MigratedLocale>,
    Vec<LocaleTodo>,
    Option<Tgi>,
    Option<String>,
) {
    // Prefer the pinned shipped table instance; otherwise the first 0A98EAF0:02FABF01 entry.
    let mut found: Option<(Tgi, &[u8])> = None;
    for package in packages {
        for (tgi, payload) in package.entries.iter() {
            if tgi.type_id == METADATA_TYPE && tgi.group == LOCALE_TABLE_GROUP {
                if tgi.instance == PINNED_LOCALE_TABLE_INSTANCE {
                    found = Some((*tgi, payload.as_slice()));
                    break;
                }
                if found.is_none() {
                    found = Some((*tgi, payload.as_slice()));
                }
            }
        }
        if found.is_some_and(|(tgi, _)| tgi.instance == PINNED_LOCALE_TABLE_INSTANCE) {
            break;
        }
    }
    let Some((tgi, payload)) = found else {
        return (None, Vec::new(), None, None);
    };
    let text = std::str::from_utf8(payload)
        .ok()
        .map(|text| text.trim_start_matches('\u{feff}').trim());
    let parsed: BTreeMap<String, String> = match text {
        Some(text) => match serde_json::from_str(text) {
            Ok(map) => map,
            Err(error) => {
                return (
                    None,
                    vec![LocaleTodo {
                        hash: "(unparsed)".to_string(),
                        value: String::new(),
                        note: format!(
                            "legacy locale table {} is not a flat JSON string map: {error}; no \
                             locale file emitted",
                            tgi.label()
                        ),
                    }],
                    Some(tgi),
                    Some(format!(
                        "legacy locale table {} could not be parsed; no locale file emitted",
                        tgi.label()
                    )),
                );
            }
        },
        None => {
            return (
                None,
                vec![LocaleTodo {
                    hash: "(unparsed)".to_string(),
                    value: String::new(),
                    note: format!(
                        "legacy locale table {} is not UTF-8; no locale file emitted",
                        tgi.label()
                    ),
                }],
                Some(tgi),
                Some(format!(
                    "legacy locale table {} is not UTF-8; no locale file emitted",
                    tgi.label()
                )),
            );
        }
    };
    let mut keys: BTreeMap<String, String> = BTreeMap::new();
    let mut todos: Vec<LocaleTodo> = Vec::new();
    for (raw_hash, value) in parsed {
        let normalized = raw_hash
            .trim()
            .trim_start_matches("0x")
            .trim_start_matches("0X")
            .to_ascii_lowercase();
        match PINNED_LOCALE_ANCHORS
            .iter()
            .find(|(hash, _)| *hash == normalized)
        {
            Some((_, role)) => {
                if value.trim().is_empty() {
                    todos.push(LocaleTodo {
                        hash: format!("0x{normalized}"),
                        value: value.clone(),
                        note: format!(
                            "pinned locale role '{role}' has an empty value; canonical key omitted"
                        ),
                    });
                } else {
                    keys.insert(canonical_locale_key(role, region, city), value);
                }
            }
            None => todos.push(LocaleTodo {
                hash: format!("0x{normalized}"),
                value,
                note:
                    "legacy locale key hash cannot be reversed; map this value to a canonical key \
                       in locale/en.toml (never guessed or emitted)"
                        .to_string(),
            }),
        }
    }
    todos.sort_by(|a, b| a.hash.cmp(&b.hash));
    if keys.is_empty() {
        return (
            None,
            todos,
            Some(tgi),
            Some(format!(
                "legacy locale table {} has no pinned hash key; no locale file emitted \
                 (see localeTodos)",
                tgi.label()
            )),
        );
    }
    let rendered = render_locale_toml(&keys);
    // Round-trip through the validator crate's locale parser before emitting.
    match simoder_mods::schema4::parse_locale_file(&rendered, "locale/en.toml") {
        Ok(roundtrip) if roundtrip == keys => {}
        Ok(roundtrip) => {
            return (
                None,
                todos,
                Some(tgi),
                Some(format!(
                    "locale/en.toml round-trip mismatch ({} keys vs {}); no locale file emitted",
                    roundtrip.len(),
                    keys.len()
                )),
            );
        }
        Err(error) => {
            return (
                None,
                todos,
                Some(tgi),
                Some(format!(
                    "locale/en.toml failed the Schema 4 locale parser ({error}); no locale file emitted"
                )),
            );
        }
    }
    (
        Some(MigratedLocale {
            tag: LOCALE_TAG.to_string(),
            file: format!("locale/{LOCALE_TAG}.toml"),
            keys,
        }),
        todos,
        Some(tgi),
        None,
    )
}

/// Render a flat locale key → text map as TOML with quoted keys (`"region.x.name" = "..."`).
pub(super) fn render_locale_toml(keys: &BTreeMap<String, String>) -> String {
    let mut text = String::new();
    for (key, value) in keys {
        let quoted_key = key.replace('\\', "\\\\").replace('"', "\\\"");
        let quoted_value = {
            let mut table = toml::Table::new();
            table.insert("v".to_string(), toml::Value::String(value.clone()));
            let rendered = toml::to_string(&table).unwrap_or_else(|_| format!("v = \"{value}\"\n"));
            rendered.trim_start_matches("v = ").trim_end().to_string()
        };
        text.push_str(&format!("\"{quoted_key}\" = {quoted_value}\n"));
    }
    text
}
