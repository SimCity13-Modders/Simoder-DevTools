//! Per-resource comparison against vanilla.

use std::collections::BTreeSet;

use sc_properties::{Kind, PropType, Property, PropertyFile, Value};
use serde::Serialize;

use crate::PROP_TYPE_ID;

/// One property-level difference between a mod PROP and its vanilla PROP.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum PropertyChange {
    /// Scalar float on both sides with a different value.
    Float {
        /// Property hash.
        hash: u32,
        /// Vanilla value.
        vanilla: f32,
        /// Mod value.
        modded: f32,
    },
    /// Any other changed property: different type, shape, or a non-float value.
    Other {
        /// Property hash.
        hash: u32,
        /// Vanilla element type name.
        vanilla_type: &'static str,
        /// Mod element type name.
        mod_type: &'static str,
        /// `scalar`, `array` or `empty` on the vanilla side.
        vanilla_shape: &'static str,
        /// `scalar`, `array` or `empty` on the mod side.
        mod_shape: &'static str,
    },
    /// Property present only in the mod.
    Added {
        /// Property hash.
        hash: u32,
        /// Element type name.
        prop_type: &'static str,
    },
    /// Property present only in vanilla.
    Removed {
        /// Property hash.
        hash: u32,
        /// Element type name.
        prop_type: &'static str,
    },
}

impl PropertyChange {
    fn is_float(&self) -> bool {
        matches!(self, Self::Float { .. })
    }
}

/// Conversion class of one mod resource.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "class", rename_all = "snake_case")]
pub enum ResourceClass {
    /// Byte-identical to vanilla. Dropped.
    Identical,
    /// A PROP with the same properties as vanilla in a different encoding or order. Dropped.
    Equivalent,
    /// A PROP whose only differences are existing scalar floats: Schema 2 patches.
    FloatDelta {
        /// Changed floats, sorted by hash.
        changes: Vec<PropertyChange>,
    },
    /// A PROP with any other difference: Schema 3 `replace`.
    PropDelta {
        /// All property differences, sorted by hash.
        changes: Vec<PropertyChange>,
    },
    /// A differing non-PROP resource, or a PROP either side of which does not parse: Schema 3 `replace`.
    Replaced {
        /// Set when the resource is typed PROP but could not be parsed.
        #[serde(skip_serializing_if = "Option::is_none")]
        prop_parse_error: Option<String>,
    },
    /// TGI absent from the vanilla reference: Schema 3 `add`.
    New,
    /// The stored payload is entirely zero bytes and either undecodable or longer than an empty
    /// property list: there is no content to convert. Dropped, so the vanilla resource (if any)
    /// stays in effect.
    Blank {
        /// Stored (possibly compressed) length from the index.
        stored_len: u64,
        /// Decompressed length the index declares.
        declared_len: u32,
    },
}

impl ResourceClass {
    /// Whether the resource is dropped because it carries no change.
    pub fn is_dropped(&self) -> bool {
        matches!(
            self,
            Self::Identical | Self::Equivalent | Self::Blank { .. }
        )
    }

    /// Short machine name, matching the serialized `class` tag.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Identical => "identical",
            Self::Equivalent => "equivalent",
            Self::FloatDelta { .. } => "float_delta",
            Self::PropDelta { .. } => "prop_delta",
            Self::Replaced { .. } => "replaced",
            Self::New => "new",
            Self::Blank { .. } => "blank",
        }
    }
}

/// Classify one mod resource of DBPF type `type_id` against its vanilla payload, if any.
pub fn classify_resource(type_id: u32, modded: &[u8], vanilla: Option<&[u8]>) -> ResourceClass {
    let Some(vanilla) = vanilla else {
        return ResourceClass::New;
    };
    if modded == vanilla {
        return ResourceClass::Identical;
    }
    if type_id != PROP_TYPE_ID {
        return ResourceClass::Replaced {
            prop_parse_error: None,
        };
    }
    let (mod_file, vanilla_file) = match (PropertyFile::parse(modded), PropertyFile::parse(vanilla))
    {
        (Ok(m), Ok(v)) => (m, v),
        (Err(e), _) => {
            return ResourceClass::Replaced {
                prop_parse_error: Some(format!("mod: {e}")),
            };
        }
        (_, Err(e)) => {
            return ResourceClass::Replaced {
                prop_parse_error: Some(format!("vanilla: {e}")),
            };
        }
    };
    let changes = diff_properties(&vanilla_file, &mod_file);
    if changes.is_empty() {
        ResourceClass::Equivalent
    } else if changes.iter().all(PropertyChange::is_float) {
        ResourceClass::FloatDelta { changes }
    } else {
        ResourceClass::PropDelta { changes }
    }
}

/// Property-level differences, sorted by hash.
fn diff_properties(vanilla: &PropertyFile, modded: &PropertyFile) -> Vec<PropertyChange> {
    let hashes: BTreeSet<u32> = vanilla
        .values
        .iter()
        .chain(modded.values.iter())
        .map(|p| p.hash)
        .collect();
    let mut changes = Vec::new();
    for hash in hashes {
        match (vanilla.get(hash), modded.get(hash)) {
            (Some(v), Some(m)) => {
                if same_property(v, m) {
                    continue;
                }
                changes.push(match (v.prop_type, &v.kind, &m.kind) {
                    (
                        PropType::Float,
                        Kind::Scalar(Value::Float(a)),
                        Kind::Scalar(Value::Float(b)),
                    ) if m.prop_type == PropType::Float => PropertyChange::Float {
                        hash,
                        vanilla: *a,
                        modded: *b,
                    },
                    _ => PropertyChange::Other {
                        hash,
                        vanilla_type: v.prop_type.name(),
                        mod_type: m.prop_type.name(),
                        vanilla_shape: shape(&v.kind),
                        mod_shape: shape(&m.kind),
                    },
                });
            }
            (None, Some(m)) => changes.push(PropertyChange::Added {
                hash,
                prop_type: m.prop_type.name(),
            }),
            (Some(v), None) => changes.push(PropertyChange::Removed {
                hash,
                prop_type: v.prop_type.name(),
            }),
            (None, None) => {}
        }
    }
    changes
}

/// Value equality that treats floats by bit pattern, so `NaN == NaN` and `0.0 != -0.0`.
///
/// Encoding flags are ignored: only the type and the decoded value matter to the game.
fn same_property(a: &Property, b: &Property) -> bool {
    if a.prop_type != b.prop_type {
        return false;
    }
    match (&a.kind, &b.kind) {
        (Kind::Scalar(x), Kind::Scalar(y)) => same_value(x, y),
        (Kind::Array(xs), Kind::Array(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| same_value(x, y))
        }
        (Kind::Empty, Kind::Empty) => true,
        _ => false,
    }
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(x), Value::Float(y)) => x.to_bits() == y.to_bits(),
        _ => a == b,
    }
}

fn shape(kind: &Kind) -> &'static str {
    match kind {
        Kind::Scalar(_) => "scalar",
        Kind::Array(_) => "array",
        Kind::Empty => "empty",
    }
}
