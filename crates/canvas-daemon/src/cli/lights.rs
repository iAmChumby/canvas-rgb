//! `canvas-rgb lights ...`

use super::*;

/// How a light's LEDs read the group's canvas: the CLI's words for
/// [`canvas_proto::scene::Arrangement`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ArrangementArg {
    /// One colour: the slot's centre.
    Single,
    /// A line, left to right at mid-height.
    Strip,
    /// A circle, from the top, clockwise.
    Ring,
    /// The zone's own matrix map fills the slot.
    Grid,
}

impl From<ArrangementArg> for canvas_proto::scene::Arrangement {
    fn from(value: ArrangementArg) -> Self {
        match value {
            ArrangementArg::Single => Self::Single,
            ArrangementArg::Strip => Self::Strip,
            ArrangementArg::Ring => Self::Ring,
            ArrangementArg::Grid => Self::Grid,
        }
    }
}

/// What a part is, as `--kind` spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum PartKindArg {
    Fan,
    Strip,
    Other,
}

impl From<PartKindArg> for canvas_proto::scene::ChainPartKind {
    fn from(kind: PartKindArg) -> Self {
        match kind {
            PartKindArg::Fan => Self::Fan,
            PartKindArg::Strip => Self::Strip,
            PartKindArg::Other => Self::Other,
        }
    }
}

/// The flags of `canvas-rgb lights edit <id> ...`.
#[derive(Debug, Args)]
pub struct LightEditArgs {
    /// The light's id.
    pub id: String,
    /// The light's new name.
    #[arg(long)]
    pub name: Option<String>,
    /// Clear the light's name, back to the device and zone name.
    #[arg(long)]
    pub clear_name: bool,
    /// What the part is. A fan reads the canvas as a ring, the others as a strip.
    #[arg(long, value_enum)]
    pub kind: Option<PartKindArg>,
    /// How the light's LEDs read the group's canvas. Wins over the shape `--kind` brings.
    #[arg(long, value_enum)]
    pub arrangement: Option<ArrangementArg>,
    /// Run the light backwards, or forwards again.
    #[arg(long, value_enum)]
    pub reversed: Option<Switch>,
    /// Which LED is first. 0 puts it back to the start of the run.
    #[arg(long)]
    pub first_led: Option<u32>,
}

/// `canvas-rgb lights ...`
#[derive(Debug, Subcommand)]
pub enum LightsCommand {
    /// List every light with its LED count and whether it is connected.
    List,
    /// Change a light: its name, what it is, its arrangement, direction or first LED.
    Edit(LightEditArgs),
    /// Remove a light the daemon does not drive, and name the groups it empties.
    Delete {
        /// The light's id.
        id: String,
    },
    /// Flash the named lights white, every other LED black, for about 4 seconds.
    Flash {
        /// The lights' ids, one or more.
        ids: Vec<String>,
        /// Stop flashing: put the normal scene back.
        #[arg(long)]
        stop: bool,
    },
}

/// `canvas-rgb lights list [--json]`: every light, its LED count and whether it is connected.
pub fn lights_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::LIGHTS, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(lights_list_text(&answer))
    })
}

/// The lights, one per line: the id, the owner's label, its LEDs and whether it is connected.
pub fn lights_list_text(answer: &serde_json::Value) -> String {
    let lights = answer.get("lights").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if lights.is_empty() {
        return "no lights\n".to_string();
    }
    let mut text = format!("{:<28} {:<28} {:<6} CONNECTED\n", "ID", "LABEL", "LEDS");
    for light in &lights {
        let id = light.get("light").and_then(|l| l.get("id")).and_then(|v| v.as_str()).unwrap_or("?");
        let label = str_of(light, "label");
        let leds = light.get("led_count").and_then(|v| v.as_u64()).unwrap_or(0);
        let connected = if light.get("connected").and_then(|v| v.as_bool()).unwrap_or(false) {
            "yes"
        } else {
            "no"
        };
        text.push_str(&format!("{id:<28} {label:<28} {leds:<6} {connected}\n"));
    }
    text
}

/// `canvas-rgb lights edit <id> [--name <n>|--clear-name] [--kind <k>] [--arrangement <a>]
/// [--reversed on|off] [--first-led <n>]`.
///
/// With no flag nothing would change, so the command refuses and sends nothing.
pub fn lights_edit(api: &dyn Api, args: &LightEditArgs, json: bool) -> Result<Output, CliError> {
    let LightEditArgs { id, name, clear_name, kind, arrangement, reversed, first_led } = args;
    if name.is_some() && *clear_name {
        return Err(CliError::Other(
            "give --name or --clear-name, not both".to_string(),
        ));
    }
    if name.is_none()
        && !clear_name
        && kind.is_none()
        && arrangement.is_none()
        && reversed.is_none()
        && first_led.is_none()
    {
        return Err(CliError::Other(
            "nothing to change: give --name, --clear-name, --kind, --arrangement, --reversed or --first-led"
                .to_string(),
        ));
    }
    let patch = canvas_proto::api::LightPatch {
        name: if *clear_name {
            Some(None)
        } else {
            name.clone().map(Some)
        },
        arrangement: (*arrangement).map(Into::into),
        reversed: reversed.map(Switch::is_on),
        kind: (*kind).map(Into::into),
        first_led: *first_led,
    };
    let body = serde_json::to_string(&patch).map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::LIGHT.replace("{id}", &path_segment(id));
    let answer = api.call("PATCH", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(lights_edit_text(&answer))
    })
}

/// The text `lights edit` prints: the light as the daemon now shows it.
pub fn lights_edit_text(answer: &serde_json::Value) -> String {
    let id = answer
        .get("light")
        .and_then(|l| l.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("?");
    let label = str_of(answer, "label");
    let leds = answer.get("led_count").and_then(|v| v.as_u64()).unwrap_or(0);
    let connected = if answer.get("connected").and_then(|v| v.as_bool()).unwrap_or(false) {
        "yes"
    } else {
        "no"
    };
    format!("{id}: {label} ({leds} LEDs, connected {connected})\n")
}

/// `canvas-rgb lights delete <id>`: removes the light and prints every group it empties.
pub fn lights_delete(api: &dyn Api, id: &str, json: bool) -> Result<Output, CliError> {
    let path = canvas_proto::api::routes::LIGHT.replace("{id}", &path_segment(id));
    let answer = api.call("DELETE", &path, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(lights_delete_text(&answer))
    })
}

/// The text `lights delete` prints: the light gone, and each group the delete left empty.
pub fn lights_delete_text(answer: &serde_json::Value) -> String {
    let id = str_of(answer, "id");
    let mut text = format!("{id} deleted\n");
    let groups = answer
        .get("emptied_groups")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for group in &groups {
        let name = str_of(group, "name");
        let scene_id = str_of(group, "scene_id");
        let group_id = str_of(group, "group_id");
        text.push_str(&format!("emptied group {name} ({scene_id}/{group_id})\n"));
    }
    text
}

/// `canvas-rgb lights flash <id>...`, or `lights flash --stop`.
pub fn lights_flash(api: &dyn Api, ids: &[String], stop: bool, json: bool) -> Result<Output, CliError> {
    if stop && !ids.is_empty() {
        return Err(CliError::Other("--stop takes no light ids".to_string()));
    }
    if !stop && ids.is_empty() {
        return Err(CliError::Other(
            "name at least one light to flash, or give --stop".to_string(),
        ));
    }
    let request = canvas_proto::api::FlashRequest { lights: ids.to_vec(), stop };
    let body = serde_json::to_string(&request).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("POST", canvas_proto::api::routes::LIGHTS_FLASH, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else if stop {
        Output::Text("flash stopped\n".to_string())
    } else {
        Output::Text(format!("flashing {} light(s): {}\n", ids.len(), ids.join(", ")))
    })
}

/// Runs one `canvas-rgb lights` command.
pub fn run_lights(api: &dyn Api, command: &LightsCommand, json: bool) -> Result<Output, CliError> {
    match command {
        LightsCommand::List => lights_list(api, json),
        LightsCommand::Edit(args) => lights_edit(api, args, json),
        LightsCommand::Delete { id } => lights_delete(api, id, json),
        LightsCommand::Flash { ids, stop } => lights_flash(api, ids, *stop, json),
    }
}
