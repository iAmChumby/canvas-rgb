//! Effect properties on the command line: `--<prop> <value>` and `--prop key=value`.

use super::*;

/// Parses a finite number for CLI property flags: JSON cannot carry `NaN` or infinity (#927).
fn parse_finite_number(raw: &str) -> Result<f64, String> {
    raw.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{raw:?} is not a number"))
}

/// Parses a `--color #ff0000` style property value against a property kind.
///
/// The kinds are: color, number, bool, choice, hue and angle.
pub fn parse_prop_value(kind: &canvas_proto::props::PropKind, raw: &str) -> Result<canvas_proto::props::PropValue, String> {
    use canvas_proto::props::{PropKind, PropValue};
    match kind {
        PropKind::Color { .. } => raw
            .parse::<canvas_proto::Rgb8>()
            .map(PropValue::Color)
            .map_err(|e| e.to_string()),
        PropKind::Number { min, max, .. } => {
            let value = parse_finite_number(raw)?;
            if value < *min || value > *max {
                return Err(format!("{value} is outside {min}..={max}"));
            }
            Ok(PropValue::Number(value))
        }
        PropKind::Bool { .. } => match raw.to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Ok(PropValue::Bool(true)),
            "false" | "no" | "off" | "0" => Ok(PropValue::Bool(false)),
            _ => Err(format!("{raw:?} is not a boolean")),
        },
        PropKind::Choice { options, .. } => {
            let match_ = options.iter().find(|o| o.eq_ignore_ascii_case(raw));
            match match_ {
                Some(o) => Ok(PropValue::Choice(o.clone())),
                None => Err(format!("{raw:?} is not one of {options:?}")),
            }
        }
        PropKind::Hue { .. } => {
            let value = parse_finite_number(raw)?;
            if !(0.0..=360.0).contains(&value) {
                return Err(format!("a hue must be 0..=360, got {value}"));
            }
            Ok(PropValue::Hue(value))
        }
        PropKind::Angle { .. } => {
            let value = parse_finite_number(raw)?;
            if !(0.0..=360.0).contains(&value) {
                return Err(format!("an angle must be 0..=360, got {value}"));
            }
            Ok(PropValue::Angle(value))
        }
    }
}

/// Parses a `--prop key=value` pair.
pub fn parse_prop_pair(pair: &str) -> Result<(String, String), String> {
    let (key, value) = pair
        .split_once('=')
        .ok_or_else(|| format!("{pair:?} is not a key=value pair"))?;
    Ok((key.trim().to_string(), value.trim().to_string()))
}

/// Parses the `--prop key=value` arguments of `effects check` and `effects preset save` (#377).
///
/// Each argument is split at its first `=`, so a value may hold more of them. An argument with
/// no `=`, one with no key, and a key given twice are refused with one plain sentence each; a
/// repeated key would otherwise win silently by its place.
pub fn parse_prop_args(args: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut pairs: Vec<(String, String)> = Vec::with_capacity(args.len());
    for arg in args {
        let (key, value) = parse_prop_pair(arg)?;
        if key.is_empty() {
            return Err(format!("{arg:?} has no property name before the ="));
        }
        if pairs.iter().any(|(seen, _)| *seen == key) {
            return Err(format!("--prop {key} is given twice; give each property once"));
        }
        pairs.push((key, value));
    }
    Ok(pairs)
}

/// Turns parsed `--prop` pairs into typed properties, each checked against the kind `kind_of`
/// finds for its key. A key the effect does not have, and a value of the wrong kind or outside
/// its range, are refused; a schema `kind_of` cannot read is its own sentence, not "not a
/// property of this effect".
pub(super) fn typed_props(
    pairs: &[(String, String)],
    kind_of: impl Fn(&str) -> Result<Option<canvas_proto::props::PropKind>, String>,
) -> Result<canvas_proto::props::Props, String> {
    let mut props = canvas_proto::props::Props::new();
    for (key, raw) in pairs {
        let Some(kind) = kind_of(key)? else {
            return Err(format!("{key} is not a property of this effect"));
        };
        let value = parse_prop_value(&kind, raw).map_err(|e| format!("--prop {key}: {e}"))?;
        props.insert(key.clone(), value);
    }
    Ok(props)
}

/// The kind of the property `key` in an effect's schema as the daemon's JSON carries it:
/// `Ok(None)` when the effect has no such key, and an error when the key's kind cannot be read,
/// so a schema this CLI does not understand is never reported as a missing property.
pub(super) fn json_prop_kind(
    properties: &[serde_json::Value],
    key: &str,
) -> Result<Option<canvas_proto::props::PropKind>, String> {
    let Some(found) = properties
        .iter()
        .find(|property| property.get("key").and_then(|v| v.as_str()) == Some(key))
    else {
        return Ok(None);
    };
    let Some(kind) = found.get("kind") else {
        return Err(format!("the daemon's schema for {key} carries no kind, so --prop {key} cannot be checked"));
    };
    serde_json::from_value(kind.clone()).map(Some).map_err(|e| {
        format!("the daemon's schema for {key} carries a kind this command cannot read: {e}")
    })
}

/// Parses the `--<prop> <value>` pairs the CLI takes after `effects activate`.
///
/// A property given twice is refused with the same sentence as [`parse_prop_args`]: the second
/// value would otherwise win silently by its place (#913).
pub fn parse_activate_props(args: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let Some(key) = arg.strip_prefix("--") else {
            return Err(format!("{arg:?} is not a --property"));
        };
        if key.is_empty() {
            return Err("an empty property name".to_string());
        }
        let Some(value) = args.get(index + 1) else {
            return Err(format!("--{key} needs a value"));
        };
        if map.contains_key(key) {
            return Err(format!("--{key} is given twice; give each property once"));
        }
        map.insert(key.to_string(), value.clone());
        index += 2;
    }
    Ok(map)
}

/// A property value, as the CLI shows it.
pub(super) fn prop_value_text(value: &serde_json::Value) -> String {
    match serde_json::from_value::<canvas_proto::props::PropValue>(value.clone()) {
        Ok(canvas_proto::props::PropValue::Color(color)) => color.to_hex(),
        Ok(canvas_proto::props::PropValue::Number(number)) => format!("{number}"),
        Ok(canvas_proto::props::PropValue::Bool(on)) => {
            if on { "on" } else { "off" }.to_string()
        }
        Ok(canvas_proto::props::PropValue::Choice(choice)) => choice,
        Ok(canvas_proto::props::PropValue::Hue(hue)) => format!("{hue}"),
        Ok(canvas_proto::props::PropValue::Angle(angle)) => format!("{angle}"),
        Err(_) => value.to_string(),
    }
}

/// A property's kind, as one line: its type and what it takes.
pub(super) fn prop_kind_summary(kind: &serde_json::Value) -> String {
    match kind.get("type").and_then(|v| v.as_str()) {
        Some("number") => {
            let min = kind.get("min").and_then(|v| v.as_f64()).unwrap_or_default();
            let max = kind.get("max").and_then(|v| v.as_f64()).unwrap_or_default();
            format!("number {min}..{max}")
        }
        Some("choice") => {
            let options: Vec<&str> = kind
                .get("options")
                .and_then(|v| v.as_array())
                .map(|list| list.iter().filter_map(|o| o.as_str()).collect())
                .unwrap_or_default();
            format!("choice {}", options.join("|"))
        }
        Some("bool") => "bool".to_string(),
        Some("color") => "color".to_string(),
        Some("hue") => "hue".to_string(),
        Some("angle") => "angle".to_string(),
        _ => "?".to_string(),
    }
}
