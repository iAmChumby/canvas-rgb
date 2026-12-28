//! One-file Stack Pack (`.canvas-stack.json`) format for sharing a stack with its user HTML effects.
//!
//! Deliberately omits `DeviceId` (which can contain a device serial or USB location), `rev`,
//! file paths, device names, and arbitrary `extra` fields so an export carries nothing personal
//! and an import cannot smuggle unrelated state.

use crate::device::DeviceKind;
use crate::props::Props;
use crate::stack::{BlendMode, MaskSource};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use ts_rs::TS;

/// The `format` field of every Stack Pack file.
pub const STACK_PACK_FORMAT: &str = "canvas-rgb-stack";
/// The `format_version` this build reads and writes.
pub const STACK_PACK_VERSION: u32 = 1;
/// The largest raw Stack Pack JSON file accepted, in bytes (4 MiB).
pub const STACK_PACK_MAX_BYTES: usize = 4 * 1024 * 1024;
/// The HTTP body limit for `POST /api/v1/stacks/import` (pack + request wrapper).
pub const STACK_PACK_BODY_LIMIT: usize = STACK_PACK_MAX_BYTES + 4096;
/// The most bundled HTML effects one Stack Pack may carry (8 layers × effect + mask).
pub const STACK_PACK_MAX_EFFECTS: usize = 16;
/// The deepest JSON nesting allowed when reading a Stack Pack.
pub const STACK_PACK_MAX_JSON_DEPTH: usize = 32;
/// The file extension used when saving a Stack Pack.
pub const STACK_PACK_EXTENSION: &str = ".canvas-stack.json";

/// One exported Stack Pack file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct StackPack {
    /// Always [`STACK_PACK_FORMAT`].
    pub format: String,
    /// Always [`STACK_PACK_VERSION`] for this build.
    pub format_version: u32,
    /// UTC timestamp when the pack was exported (no local offset or timezone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exported_at: Option<String>,
    /// The version of canvas-rgb that exported the pack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub app_version: Option<String>,
    /// The stack definition (no `rev`, no `DeviceId`, no `extra`).
    pub stack: PackedStack,
    /// User `html:` effects referenced by layers or masks (never built-in or stock effects).
    #[serde(default)]
    pub effects: Vec<PackedEffect>,
    /// User presets for bundled user effects only, keyed by `html:<stem>`.
    #[serde(default)]
    pub presets: BTreeMap<String, Vec<PackedPreset>>,
}

/// A stack inside a [`StackPack`], stripped of `rev` and unknown fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PackedStack {
    /// `stack:` + the stack's name.
    pub id: String,
    /// Bottom first: `layers[0]` is painted first.
    #[serde(default)]
    pub layers: Vec<PackedLayer>,
}

impl PackedStack {
    /// The stack's name without the `stack:` prefix.
    pub fn name(&self) -> &str {
        self.id.strip_prefix(crate::stack::STACK_ID_PREFIX).unwrap_or(&self.id)
    }
}

/// A layer inside a [`PackedStack`], stripped of unknown fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PackedLayer {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub effect: String,
    #[serde(default)]
    pub props: Props,
    #[serde(default)]
    pub area: PackedLayerArea,
    #[serde(default)]
    pub blend: BlendMode,
    #[serde(default = "full_opacity")]
    pub opacity: u8,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mask: Option<PackedMask>,
}

/// A layer mask inside a [`PackedLayer`], stripped of unknown fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PackedMask {
    pub effect: String,
    #[serde(default)]
    pub props: Props,
    #[serde(default)]
    pub source: MaskSource,
    #[serde(default)]
    pub invert: bool,
    #[serde(default = "full_opacity")]
    pub amount: u8,
}

/// Where a packed layer is drawn, without any `DeviceId` (which can carry a serial or location).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
pub enum PackedLayerArea {
    /// The whole canvas.
    #[default]
    Canvas,
    /// Targeted a device of this kind (no serial, location, id or device name).
    Device {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        device_kind: Option<DeviceKind>,
    },
    /// Targeted a zone on a device of this kind (no serial, location, id or device name).
    Zone {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        device_kind: Option<DeviceKind>,
        zone: u32,
    },
    /// A rectangle in logical canvas coordinates (320 × 200).
    Rect { x: f32, y: f32, width: f32, height: f32 },
}

/// One bundled user HTML effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PackedEffect {
    pub file_name: String,
    pub html: String,
}

/// A preset inside a [`StackPack`], stripped of unknown fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PackedPreset {
    pub name: String,
    #[serde(default)]
    pub props: Props,
}

/// Request body for `POST /api/v1/stacks/import` (and `?dry_run=true`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct StackPackImportRequest {
    pub pack: StackPack,
    /// Save the stack under this name instead of the pack's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rename_to: Option<String>,
    /// Explicitly replace an existing stack of the same name (off by default).
    #[serde(default)]
    pub replace_stack: bool,
    /// Explicit per-effect renames: original `file_name` -> new name or `.html` file name.
    #[serde(default)]
    pub rename_effects: BTreeMap<String, String>,
    /// Explicitly overwrite differing installed user effect files (off by default).
    #[serde(default)]
    pub replace_effects: bool,
    /// Remap device/zone areas that have no matching device on this PC to whole canvas.
    #[serde(default)]
    pub remap_missing_areas: bool,
}

/// One bundled effect whose name or title clashes with an installed, built-in, or stock effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StackPackEffectClash {
    pub file_name: String,
    pub title: String,
    pub reason: String,
    pub suggested_name: String,
    /// False when the clash is with a built-in or shipped stock effect (must rename).
    pub can_replace: bool,
}

/// One preset from the file that the import adds. The person's own presets stay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StackPackPresetAdd {
    /// The effect's file name after the import.
    pub file_name: String,
    /// The preset's name in the stack file.
    pub name: String,
    /// The name it comes in under: another one when the person has that name with other values.
    pub saved_as: String,
}

/// One layer targeting a device or zone that does not exist on this PC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StackPackMissingArea {
    pub layer_id: String,
    pub layer_name: String,
    pub area_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub device_kind: Option<DeviceKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub zone: Option<u32>,
}

/// Response from `POST /api/v1/stacks/import` (both preview `?dry_run=true` and actual import).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StackPackImportResponse {
    pub stack_id: String,
    pub stack_name: String,
    pub layer_count: u32,
    pub saved: bool,
    #[serde(default)]
    pub stack_clash: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub suggested_stack_name: Option<String>,
    #[serde(default)]
    pub imported_effects: Vec<String>,
    #[serde(default)]
    pub reused_effects: Vec<String>,
    /// The files of the person's that the import writes over (only with `replace_effects`).
    #[serde(default)]
    pub replaced_effects: Vec<String>,
    /// The presets that come in from the file.
    #[serde(default)]
    pub added_presets: Vec<StackPackPresetAdd>,
    #[serde(default)]
    pub renamed_effects: BTreeMap<String, String>,
    #[serde(default)]
    pub effect_clashes: Vec<StackPackEffectClash>,
    #[serde(default)]
    pub missing_areas: Vec<StackPackMissingArea>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

fn full_opacity() -> u8 {
    100
}

fn default_true() -> bool {
    true
}

/// Parses raw UTF-8 JSON bytes and rejects:
/// - invalid UTF-8, invalid JSON, or trailing bytes
/// - nesting deeper than `max_depth`
/// - duplicate keys in any JSON object (exact string equality)
///
/// `serde_json` alone silently keeps the last value of duplicate object keys and allows deep
/// nesting; this single-pass parser checks both before deserializing any typed struct.
pub fn validate_json_bytes(bytes: &[u8], max_depth: usize) -> Result<serde_json::Value, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "the file is not valid UTF-8".to_string())?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut parser = StrictJsonParser {
        bytes: text.as_bytes(),
        pos: 0,
        depth: 0,
        max_depth,
    };
    parser.skip_ws();
    let value = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err("unexpected data after the end of the JSON document".to_string());
    }
    Ok(value)
}

struct StrictJsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
    max_depth: usize,
}

impl<'a> StrictJsonParser<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<serde_json::Value, String> {
        self.skip_ws();
        let Some(b) = self.peek() else {
            return Err("the JSON document ended unexpectedly".to_string());
        };
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(serde_json::Value::String),
            b't' => self.parse_literal(b"true", serde_json::Value::Bool(true)),
            b'f' => self.parse_literal(b"false", serde_json::Value::Bool(false)),
            b'n' => self.parse_literal(b"null", serde_json::Value::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(format!("unexpected character {:?} in JSON", b as char)),
        }
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return Err(format!("JSON nesting exceeds the limit of {}", self.max_depth));
        }
        Ok(())
    }

    fn parse_object(&mut self) -> Result<serde_json::Value, String> {
        self.enter()?;
        self.pos += 1; // '{'
        let mut map = serde_json::Map::new();
        let mut seen = HashSet::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(serde_json::Value::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err("expected a JSON object key string".to_string());
            }
            let key = self.parse_string()?;
            if !seen.insert(key.clone()) {
                return Err(format!("duplicate JSON key {:?}", key));
            }
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err("expected ':' after JSON object key".to_string());
            }
            self.pos += 1;
            let value = self.parse_value()?;
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(serde_json::Value::Object(map));
                }
                _ => return Err("expected ',' or '}' in JSON object".to_string()),
            }
        }
    }

    fn parse_array(&mut self) -> Result<serde_json::Value, String> {
        self.enter()?;
        self.pos += 1; // '['
        let mut arr = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(serde_json::Value::Array(arr));
        }
        loop {
            arr.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(serde_json::Value::Array(arr));
                }
                _ => return Err("expected ',' or ']' in JSON array".to_string()),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        // Delegate escape decoding of a single JSON string token to serde_json after finding its end.
        let start = self.pos;
        self.pos += 1; // '"'
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'\\' {
                self.pos += 2;
                if self.pos > self.bytes.len() {
                    return Err("unterminated escape sequence in JSON string".to_string());
                }
                continue;
            }
            if b == b'"' {
                self.pos += 1;
                let slice = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| "invalid UTF-8 in JSON string".to_string())?;
                return serde_json::from_str::<String>(slice)
                    .map_err(|e| format!("invalid JSON string: {e}"));
            }
            self.pos += 1;
        }
        Err("unterminated JSON string".to_string())
    }

    fn parse_literal(&mut self, lit: &[u8], val: serde_json::Value) -> Result<serde_json::Value, String> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err("invalid JSON literal".to_string())
        }
    }

    fn parse_number(&mut self) -> Result<serde_json::Value, String> {
        let start = self.pos;
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "invalid JSON number".to_string())?;
        serde_json::from_str::<serde_json::Value>(slice)
            .map_err(|e| format!("invalid JSON number: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_json_rejects_duplicate_keys_and_deep_nesting() {
        assert!(validate_json_bytes(br#"{"a":1,"a":2}"#, 10).is_err());
        assert!(validate_json_bytes(br#"{"a":{"b":1,"b":2}}"#, 10).is_err());
        assert!(validate_json_bytes(br#"{"a":1}"#, 1).is_ok());
        assert!(validate_json_bytes(br#"{"a":{"b":1}}"#, 1).is_err());
        assert!(validate_json_bytes(br#"{"a":1} trailing"#, 10).is_err());
        assert!(validate_json_bytes(br#"{"a":"#, 10).is_err());
    }

    #[test]
    fn packed_layer_area_forbids_device_id() {
        let res = serde_json::from_str::<PackedLayerArea>(
            r#"{"kind":"device","device":"openrgb:SN123"}"#,
        );
        assert!(res.is_err());
    }
}
