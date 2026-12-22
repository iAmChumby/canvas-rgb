//! Every API operation has a command (#831).
//!
//! The router is the list of operations. An operation added there without a row here fails, and so
//! does a row whose command does not exist.

use super::Cli;
use clap::CommandFactory;
use std::collections::BTreeSet;

const ROUTER: &str = include_str!("../api/mod.rs");

/// The operations with no command yet, by area. A pull request that adds commands removes its own
/// rows; the list only shrinks.
const GAPS: &[(&str, &str)] = &[
    // Fans
    ("PATCH", "FAN_HEADER"),
    ("PUT", "FAN_PROFILES"),
    ("DELETE", "FAN_PROFILES"),
    ("GET", "FAN_PROFILE"),
    ("PUT", "FAN_HOT"),
    ("PUT", "FAN_HEADER_AVAILABILITY"),
    // Devices and lights
    ("POST", "DEVICE_IDENTIFY"),
    ("PATCH", "DEVICE_ZONE"),
    ("GET", "WHITE_BALANCE"),
    ("PUT", "DEVICE_WHITE_BALANCE"),
    ("DELETE", "DEVICE_WHITE_BALANCE"),
    ("PATCH", "LIGHT"),
    ("DELETE", "LIGHT"),
    ("POST", "LIGHTS_FLASH"),
    // Effects
    ("GET", "EFFECT"),
    ("PUT", "EFFECT"),
    ("PATCH", "EFFECT_DEFAULTS"),
    ("PUT", "EFFECT_FAVORITE"),
    ("GET", "EFFECT_THUMBNAIL"),
    ("PUT", "EFFECT_PRESET"),
    ("POST", "EFFECT_PREVIEW"),
    ("GET", "EFFECT_DRAFT"),
    ("PUT", "EFFECT_DRAFT"),
    ("DELETE", "EFFECT_DRAFT"),
    // Scene groups and chains
    ("PATCH", "GROUP_PROPS"),
    ("PUT", "GROUP_BRIGHTNESS"),
    ("GET", "CHAINS"),
    ("POST", "CHAIN_SETUP"),
    ("DELETE", "CHAIN_SETUP"),
    ("POST", "CHAIN_SETUP_LIGHT"),
    ("POST", "CHAIN_SETUP_COMMIT"),
    ("POST", "CHAIN_SETUP_EMPTY"),
    // Stacks and patterns
    ("GET", "STACKS"),
    ("GET", "STACK"),
    ("PUT", "STACK"),
    ("DELETE", "STACK"),
    ("PUT", "STACK_PREVIEW"),
    ("DELETE", "STACK_PREVIEW"),
    ("GET", "PATTERNS"),
    ("GET", "PATTERN"),
    ("PUT", "PATTERN"),
    ("DELETE", "PATTERN"),
    // Displays, peripherals and audio
    ("GET", "DISPLAYS"),
    ("PUT", "DISPLAY"),
    ("DELETE", "DISPLAY"),
    ("PUT", "DISPLAY_VALUE"),
    ("PATCH", "PERIPHERAL"),
    ("GET", "PERIPHERAL_READ"),
    ("GET", "AUDIO_SOURCES"),
    ("PUT", "AUDIO_SOURCE"),
    ("PUT", "AUDIO_TEST"),
    ("GET", "AUDIO_TEST"),
    ("DELETE", "AUDIO_TEST"),
    // App and settings
    ("GET", "SETTINGS"),
    ("PUT", "SETTINGS"),
    ("GET", "ABOUT"),
    ("GET", "ABOUT_REPORT"),
    ("GET", "OUTPUT"),
    ("PUT", "SAFE_START"),
    ("POST", "FAULT_DISMISS"),
    ("DELETE", "FAULT_DISMISS"),
    ("POST", "DISMISS_ZONE_PANEL"),
    ("POST", "ONBOARDING_COMPLETE"),
    ("POST", "QUIT"),
    ("GET", "DIAG_BUNDLE"),
    ("POST", "DIAG_BUNDLE"),
    // Live previews
    ("GET", "PREVIEW"),
    ("GET", "PREVIEW_LIGHTS"),
    ("GET", "PREVIEW_GROUP"),
];

/// The command that does each operation: the method, the route's name in
/// `canvas_proto::api::routes` (or its path, when it has none) and the command's words.
const COMMANDS: &[(&str, &str, &str)] = &[
    ("GET", "STATUS", "status"),
    ("GET", "ABOUT", "about"),
    ("GET", "ABOUT_REPORT", "about"),
    ("PUT", "SAFE_START", "safe-start"),
    ("GET", "OUTPUT", "output status"),
    ("PATCH", "OUTPUT", "output pause"),
    ("GET", "DEVICES", "devices list"),
    ("PATCH", "DEVICE_ZONE", "devices zone"),
    ("POST", "DEVICE_IDENTIFY", "devices identify"),
    ("GET", "WHITE_BALANCE", "devices white-balance list"),
    ("PUT", "DEVICE_WHITE_BALANCE", "devices white-balance set"),
    ("DELETE", "DEVICE_WHITE_BALANCE", "devices white-balance clear"),
    ("GET", "EFFECTS", "effects list"),
    ("GET", "EFFECT", "effects show"),
    ("PUT", "EFFECT", "effects edit"),
    ("DELETE", "EFFECT", "effects delete"),
    ("POST", "EFFECTS_IMPORT", "effects import"),
    ("POST", "EFFECT_PRESETS", "effects preset save"),
    ("PUT", "EFFECT_PRESET", "effects preset replace"),
    ("DELETE", "EFFECT_PRESET", "effects preset delete"),
    ("POST", "EFFECT_ACTIVATE", "effects activate"),
    ("PATCH", "EFFECT_DEFAULTS", "effects defaults"),
    ("GET", "EFFECT_THUMBNAIL", "effects thumbnail"),
    ("PUT", "EFFECT_FAVORITE", "effects favorite"),
    ("GET", "EFFECT_SOURCE", "effects source"),
    ("POST", "EFFECT_PREVIEW", "effects preview"),
    ("GET", "EFFECT_DRAFT", "effects draft show"),
    ("PUT", "EFFECT_DRAFT", "effects draft set"),
    ("DELETE", "EFFECT_DRAFT", "effects draft clear"),
    ("GET", "SCENES", "scenes list"),
    ("POST", "SCENES", "scenes create"),
    ("PUT", "SCENES", "scenes order"),
    ("PUT", "SCENE_ACTIVE", "scenes set"),
    ("PUT", "SCENE", "scenes edit"),
    ("DELETE", "SCENE", "scenes delete"),
    ("PATCH", "GROUP_PROPS", "scenes group props"),
    ("PUT", "GROUP_BRIGHTNESS", "scenes group brightness"),
    ("POST", "GROUP_MOVE", "scenes group move"),
    ("GET", "LIGHTS", "lights list"),
    ("PATCH", "LIGHT", "lights edit"),
    ("DELETE", "LIGHT", "lights delete"),
    ("POST", "LIGHTS_FLASH", "lights flash"),
    ("GET", "CHAINS", "chains list"),
    ("POST", "CHAIN_SETUP", "chains setup start"),
    ("DELETE", "CHAIN_SETUP", "chains setup cancel"),
    ("POST", "CHAIN_SETUP_LIGHT", "chains setup light"),
    ("POST", "CHAIN_SETUP_COMMIT", "chains setup commit"),
    ("POST", "CHAIN_SETUP_EMPTY", "chains setup empty"),
    ("GET", "STACKS", "stacks list"),
    ("GET", "STACK", "stacks show"),
    ("PUT", "STACK", "stacks save"),
    ("DELETE", "STACK", "stacks delete"),
    ("PUT", "STACK_PREVIEW", "stacks preview start"),
    ("DELETE", "STACK_PREVIEW", "stacks preview stop"),
    ("GET", "PATTERNS", "patterns list"),
    ("GET", "PATTERN", "patterns show"),
    ("PUT", "PATTERN", "patterns save"),
    ("DELETE", "PATTERN", "patterns delete"),
    ("GET", "DISPLAYS", "displays list"),
    ("PUT", "DISPLAY", "displays set"),
    ("DELETE", "DISPLAY", "displays delete"),
    ("PUT", "DISPLAY_VALUE", "displays value"),
    ("GET", "PERIPHERALS", "peripherals list"),
    ("GET", "PERIPHERAL", "peripherals show"),
    ("PATCH", "PERIPHERAL", "peripherals set"),
    ("PUT", "PERIPHERAL_ACCESS", "peripherals access"),
    ("GET", "PERIPHERAL_READ", "peripherals read"),
    ("GET", "FANS", "fans status"),
    ("PUT", "FAN_HOT", "fans hot"),
    ("PATCH", "FAN_HEADER", "fans set"),
    ("PUT", "FAN_HEADER_AVAILABILITY", "fans availability"),
    ("GET", "FAN_PROFILE", "fans profile"),
    ("PATCH", "FAN_PROFILE", "fans profile"),
    ("PUT", "FAN_PROFILES", "fans profile-save"),
    ("DELETE", "FAN_PROFILES", "fans profile-delete"),
    ("GET", "SETTINGS", "settings show"),
    ("PUT", "SETTINGS", "settings set"),
    ("GET", "AUDIO_SOURCES", "audio list"),
    ("PUT", "AUDIO_SOURCE", "audio set"),
    ("PUT", "AUDIO_TEST", "audio test start"),
    ("GET", "AUDIO_TEST", "audio test status"),
    ("DELETE", "AUDIO_TEST", "audio test stop"),
    ("POST", "DISMISS_ZONE_PANEL", "setup dismiss-zone-panel"),
    ("POST", "FAULT_DISMISS", "faults dismiss"),
    ("DELETE", "FAULT_DISMISS", "faults restore"),
    ("POST", "ONBOARDING_COMPLETE", "setup complete"),
    ("GET", "CONFIG_EXPORT", "config export"),
    ("POST", "CONFIG_IMPORT", "config import"),
    ("POST", "QUIT", "quit"),
    ("POST", "UPDATE_INSTALL", "update"),
    ("GET", "DIAG_READBACK", "diag readback"),
    ("GET", "DIAG_BUNDLE", "diag bundle"),
    ("POST", "DIAG_BUNDLE", "diag bundle"),
    ("POST", "/api/v1/diag/fail-sensor", "diag fail-sensor"),
    ("GET", "PREVIEW", "preview effect"),
    ("GET", "PREVIEW_LIGHTS", "preview lights"),
    ("GET", "PREVIEW_GROUP", "preview group"),
];

/// The operations of the router's source: each `.route(<name>, <handlers>)`, with one entry per
/// method its handlers name.
fn router_operations(source: &str) -> BTreeSet<(String, String)> {
    let mut found = BTreeSet::new();
    for part in source.split(".route(").skip(1) {
        // The call's own text: up to the bracket that closes `.route(`.
        let mut depth = 1;
        let end = part
            .char_indices()
            .find(|(_, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map(|(at, _)| at)
            .expect("a .route( call closes");
        let (route, handlers) = part[..end].split_once(',').expect("a route and its handlers");
        let route = route.trim().trim_matches('"').trim_start_matches("routes::").to_string();
        let mut methods = 0;
        for method in ["get", "post", "put", "patch", "delete"] {
            // `get(` as a whole word: `.layer(DefaultBodyLimit::max(..))` names no method.
            let named = handlers.match_indices(&format!("{method}(")).any(|(at, _)| {
                !handlers[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            });
            if named {
                methods += 1;
                found.insert((method.to_uppercase(), route.clone()));
            }
        }
        assert!(methods > 0, "no method read for {route}: {handlers}");
    }
    found
}

/// True when the command line has a command at these words.
fn command_exists(words: &str) -> bool {
    let mut command = Cli::command();
    for word in words.split(' ') {
        let Some(next) = command.find_subcommand(word).cloned() else { return false };
        command = next;
    }
    // A group alone does nothing: `effects` is no command, `effects list` is one.
    !command.is_subcommand_required_set()
}

#[test]
fn every_operation_of_the_router_names_its_command() {
    let router = router_operations(ROUTER);
    let named: BTreeSet<(String, String)> =
        COMMANDS.iter().map(|(method, route, _)| (method.to_string(), route.to_string())).collect();
    assert_eq!(named.len(), COMMANDS.len(), "an operation has two rows in COMMANDS");
    let missing: Vec<_> = router.difference(&named).collect();
    let gone: Vec<_> = named.difference(&router).collect();
    assert!(missing.is_empty(), "operations with no row in COMMANDS; give each one a command: {missing:?}");
    assert!(gone.is_empty(), "rows in COMMANDS for operations the router does not have: {gone:?}");
}

#[test]
fn every_operation_has_its_command_or_is_a_known_gap() {
    for (method, route) in GAPS {
        assert!(
            COMMANDS.iter().any(|(m, r, _)| m == method && r == route),
            "{method} {route} is a gap for an operation COMMANDS does not have"
        );
    }
    let missing: Vec<_> = COMMANDS
        .iter()
        .filter(|(method, route, _)| !GAPS.contains(&(*method, *route)))
        .filter(|(_, _, words)| !command_exists(words))
        .collect();
    assert!(missing.is_empty(), "the command line lacks these commands: {missing:?}");
}

/// The reader itself: several methods on one route, a call over several lines and a route with a
/// layer behind it.
#[test]
fn the_router_reader_finds_each_method_of_a_route() {
    let source = r#"
        .route(routes::ONE, get(a::one))
        .route(
            routes::TWO,
            put(a::two).delete(a::gone).layer(DefaultBodyLimit::max(widget(9))),
        )
        .route("/api/v1/three", post(a::three));
    "#;
    let found = router_operations(source);
    let expected = [("DELETE", "TWO"), ("GET", "ONE"), ("POST", "/api/v1/three"), ("PUT", "TWO")];
    assert_eq!(found, expected.map(|(m, r)| (m.to_string(), r.to_string())).into());
}
