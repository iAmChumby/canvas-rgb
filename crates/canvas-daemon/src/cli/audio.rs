//! `canvas-rgb audio ...`

use super::*;
use canvas_proto::audio::{AudioEndpoint, AudioEndpointState, AudioFlow, AudioSource, AudioTestRequest};

/// `canvas-rgb audio ...`
#[derive(Debug, Subcommand)]
pub enum AudioCommand {
    /// List audio endpoints and the current audio source.
    List,
    /// Pick the audio source: `default`, or an endpoint id or name.
    Set {
        /// `default` to follow the Windows default output, or an endpoint id or name.
        target: String,
    },
    /// Run a live audio test lease.
    #[command(subcommand)]
    Test(AudioTestCommand),
}

/// `canvas-rgb audio test ...`
#[derive(Debug, Subcommand)]
pub enum AudioTestCommand {
    /// Start a live audio test lease. A lease lasts 3 seconds unless it is read.
    Start(AudioTestStartArgs),
    /// Read and renew a running audio test lease.
    Status {
        /// The lease id returned by `audio test start`.
        lease: String,
    },
    /// Stop a running audio test lease and release capture at once.
    Stop {
        /// The lease id returned by `audio test start`.
        lease: String,
    },
}

/// `canvas-rgb audio test start [--listen]`
#[derive(Debug, Args)]
pub struct AudioTestStartArgs {
    /// Open a picked input (microphone or line-in) for the test. Without this, only outputs are opened.
    #[arg(long)]
    pub listen: bool,
}

fn flow_text(flow: AudioFlow) -> &'static str {
    match flow {
        AudioFlow::Render => "render",
        AudioFlow::Capture => "capture",
    }
}

fn audio_test_path(lease: &str) -> String {
    format!("{}?lease={}", canvas_proto::api::routes::AUDIO_TEST, path_segment(lease))
}

/// `canvas-rgb audio list`.
pub fn audio_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::AUDIO_SOURCES, None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(audio_list_text(&answer))
    })
}

/// `canvas-rgb audio set default` or `canvas-rgb audio set <endpoint id or name>`.
pub fn audio_set(api: &dyn Api, target: &str, json: bool) -> Result<Output, CliError> {
    let source = if target.eq_ignore_ascii_case("default") {
        AudioSource::FollowDefault
    } else {
        let listed = api.call("GET", canvas_proto::api::routes::AUDIO_SOURCES, None)?;
        let endpoints: Vec<AudioEndpoint> = listed
            .get("endpoints")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| CliError::Other(format!("could not read the audio endpoints: {e}")))?
            .unwrap_or_default();

        let exact_id = endpoints.iter().find(|ep| ep.id == target);
        let picked = if let Some(ep) = exact_id {
            ep
        } else {
            let mut matches: Vec<&AudioEndpoint> = endpoints
                .iter()
                .filter(|ep| ep.name.eq_ignore_ascii_case(target))
                .collect();
            // A saved device that is away may share its name with one that is plugged in
            // (another port gives a new id): the name means the one that is there.
            if matches.iter().any(|ep| ep.state == AudioEndpointState::Active) {
                matches.retain(|ep| ep.state == AudioEndpointState::Active);
            }
            match matches.as_slice() {
                [] => {
                    return Err(CliError::Other(format!(
                        "no audio endpoint matches {target:?}; run `canvas-rgb audio list` to see them"
                    )));
                }
                [only] => *only,
                many => {
                    let list = many
                        .iter()
                        .map(|ep| format!("  {} ({}, {})", ep.name, flow_text(ep.flow), ep.id))
                        .collect::<Vec<_>>()
                        .join("\n");
                    return Err(CliError::Other(format!(
                        "multiple audio endpoints match {target:?}; pick one by id:\n{list}"
                    )));
                }
            }
        };
        AudioSource::Endpoint {
            id: picked.id.clone(),
            flow: picked.flow,
            name_hint: picked.name.clone(),
        }
    };

    let body = serde_json::to_string(&source).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PUT", canvas_proto::api::routes::AUDIO_SOURCE, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("{}\n", resolved_source_text(&answer)))
    })
}

/// `canvas-rgb audio test start [--listen]`.
pub fn audio_test_start(
    api: &dyn Api,
    args: &AudioTestStartArgs,
    json: bool,
) -> Result<Output, CliError> {
    let body = serde_json::to_string(&AudioTestRequest { listen: args.listen })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PUT", canvas_proto::api::routes::AUDIO_TEST, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        let lease = str_of(&answer, "lease_id");
        let secs = canvas_proto::consts::AUDIO_TEST_LEASE.as_secs();
        Output::Text(format!("lease {lease} (lasts {secs} s unless read)\n"))
    })
}

/// `canvas-rgb audio test status <lease>`.
pub fn audio_test_status(api: &dyn Api, lease: &str, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", &audio_test_path(lease), None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(audio_test_status_text(&answer))
    })
}

/// `canvas-rgb audio test stop <lease>`.
pub fn audio_test_stop(api: &dyn Api, lease: &str, json: bool) -> Result<Output, CliError> {
    let answer = api.call("DELETE", &audio_test_path(lease), None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("stopped {lease}\n"))
    })
}

fn resolved_source_text(resolved: &serde_json::Value) -> String {
    let requested = resolved.get("requested").unwrap_or(&serde_json::Value::Null);
    let kind = requested.get("kind").and_then(|v| v.as_str()).unwrap_or("?");
    let name = resolved.get("name").and_then(|v| v.as_str());
    let flow = resolved.get("flow").and_then(|v| v.as_str());
    let mut text = if kind == "follow_default" {
        match (name, flow) {
            (Some(n), Some(f)) => format!("default -> {n} ({f})"),
            (Some(n), None) => format!("default -> {n}"),
            _ => "default (no endpoint)".to_string(),
        }
    } else {
        let id = resolved
            .get("endpoint_id")
            .or_else(|| requested.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("?");
        match (name, flow) {
            (Some(n), Some(f)) => format!("{n} ({f}, {id})"),
            (Some(n), None) => format!("{n} ({id})"),
            _ => id.to_string(),
        }
    };
    if let Some(fallback) = resolved.get("fallback").filter(|v| !v.is_null()) {
        match fallback.get("reason").and_then(|v| v.as_str()) {
            Some("picked_missing") => text.push_str(" [fallback: picked endpoint not connected]"),
            Some("open_failed") => {
                let msg = str_of(fallback, "message");
                text.push_str(&format!(" [fallback: {msg}]"));
            }
            _ => {}
        }
    }
    text
}

/// The text `audio list` prints.
pub fn audio_list_text(answer: &serde_json::Value) -> String {
    let mut text = format!(
        "current  {}\n",
        resolved_source_text(answer.get("current").unwrap_or(&serde_json::Value::Null))
    );
    let endpoints = answer
        .get("endpoints")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if endpoints.is_empty() {
        text.push_str("no audio endpoints\n");
        return text;
    }
    // As wide as the longest name, so a long one does not push its id out of the column.
    let width = endpoints.iter().map(|ep| str_of(ep, "name").chars().count()).max().unwrap_or(0).max(4);
    text.push_str(&format!(
        "\n{:<8} {:<14} {:<8} {:<width$} ID\n",
        "FLOW", "STATE", "DEFAULT", "NAME"
    ));
    for ep in &endpoints {
        let flow = str_of(ep, "flow");
        let state = match ep.get("state").and_then(|v| v.as_str()) {
            Some("active") => "active",
            Some("not_connected") => "not connected",
            _ => "?",
        };
        let default = if ep.get("is_default").and_then(|v| v.as_bool()).unwrap_or(false) {
            "yes"
        } else {
            "-"
        };
        let name = str_of(ep, "name");
        let id = str_of(ep, "id");
        text.push_str(&format!("{flow:<8} {state:<14} {default:<8} {name:<width$} {id}\n"));
    }
    text
}

/// The text `audio test status` prints.
pub fn audio_test_status_text(answer: &serde_json::Value) -> String {
    let mut text = String::new();
    let status = str_of(answer, "status");
    text.push_str(&format!("status   {status}\n"));
    text.push_str(&format!(
        "source   {}\n",
        resolved_source_text(answer.get("source").unwrap_or(&serde_json::Value::Null))
    ));
    if let (Some(rate), Some(channels)) = (
        answer.get("sample_rate").and_then(|v| v.as_u64()),
        answer.get("channels").and_then(|v| v.as_u64()),
    ) {
        let bits = answer
            .get("bits_per_sample")
            .and_then(|v| v.as_u64())
            .map(|b| format!(", {b}-bit"))
            .unwrap_or_default();
        text.push_str(&format!("format   {rate} Hz, {channels} ch{bits}\n"));
    }
    let peak = answer.get("peak").and_then(|v| v.as_f64());
    let peak_db = answer.get("peak_db").and_then(|v| v.as_f64());
    match (peak, peak_db) {
        (Some(p), Some(db)) => text.push_str(&format!("peak     {p:.3} ({db:.1} dBFS)\n")),
        (Some(p), None) => text.push_str(&format!("peak     {p:.3}\n")),
        _ => {}
    }
    let packets = answer.get("packets").and_then(|v| v.as_u64()).unwrap_or(0);
    let silent = answer.get("silent_packets").and_then(|v| v.as_u64()).unwrap_or(0);
    text.push_str(&format!("packets  {packets} ({silent} silent)\n"));
    text
}

/// Runs one `canvas-rgb audio` command.
pub fn run_audio(api: &dyn Api, command: &AudioCommand, json: bool) -> Result<Output, CliError> {
    match command {
        AudioCommand::List => audio_list(api, json),
        AudioCommand::Set { target } => audio_set(api, target, json),
        AudioCommand::Test(AudioTestCommand::Start(args)) => audio_test_start(api, args, json),
        AudioCommand::Test(AudioTestCommand::Status { lease }) => audio_test_status(api, lease, json),
        AudioCommand::Test(AudioTestCommand::Stop { lease }) => audio_test_stop(api, lease, json),
    }
}
