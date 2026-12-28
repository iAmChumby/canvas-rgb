//! `canvas-rgb-cli.exe`: the command line client.
//!
//! It is installed as `canvas-rgb.cmd` on PATH, because the tray owns the name
//! `canvas-rgb.exe`.

use canvas_daemon::cli::{self, Cli, CliError, Command, DiagCommand, EffectsCommand};
use clap::Parser;
use std::io::IsTerminal as _;
use std::process::ExitCode;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // With --json a failed scene create, edit or delete prints one document on stdout
            // for every kind of failure; any other command prints the API's error body, whole.
            // stderr still gets the line.
            if cli.json {
                if let Some(document) = canvas_daemon::cli::failure_document(&cli.command, &e) {
                    print_json(&cli, &document);
                } else if let Some(body) = e.json_body() {
                    print_json(&cli, body);
                }
            }
            let text = e.stderr_text();
            if std::io::stderr().is_terminal() {
                eprintln!("{}", canvas_proto::text::for_terminal(&text));
            } else {
                eprintln!("{text}");
            }
            ExitCode::from(e.exit_code() as u8)
        }
    }
}

/// Runs the command. An area's `run_<area>` answers what to print; the two commands that need
/// no daemon run here.
fn run(cli: &Cli) -> Result<(), CliError> {
    let mut api = cli::LazyClient::new(cli.api.as_deref());
    // `diag check` runs the checks itself when there is no answer, so it does not wait the usual
    // two minutes for a program that is stuck.
    if matches!(
        cli.command,
        Command::Diag(DiagCommand::Check { .. }) | Command::Hardware
    ) {
        api = api.with_limit(std::time::Duration::from_secs(15));
    }
    let json = cli.json;
    let output = match &cli.command {
        Command::Effects(EffectsCommand::Check(args)) => return effects_check(cli, args),
        Command::Diag(DiagCommand::DumpFrames(args)) => return diag_dump_frames(cli, args),
        Command::Status => cli::status(&api, json)?,
        Command::Devices(command) => cli::run_devices(&api, command, json)?,
        Command::Hardware => cli::hardware(&api, json)?,
        Command::Lights(command) => cli::run_lights(&api, command, json)?,
        Command::Effects(command) => cli::run_effects(&api, command, json)?,
        Command::Scenes(command) => cli::run_scenes(&api, command, json)?,
        Command::Chains(command) => cli::run_chains(&api, command, json)?,
        Command::Stacks(command) => cli::run_stacks(&api, command, json)?,
        Command::Patterns(command) => cli::run_patterns(&api, command, json)?,
        Command::Output(command) => cli::run_output(&api, command, json)?,
        Command::Fans(command) => cli::run_fans(&api, command, json)?,
        Command::Displays(command) => cli::run_displays(&api, command, json)?,
        Command::Peripherals(command) => cli::run_peripherals(&api, command, json)?,
        Command::Audio(command) => cli::run_audio(&api, command, json)?,
        Command::Preview(command) => cli::run_previews(&api, command, json)?,
        Command::Diag(command) => cli::run_diag(&api, command, json)?,
        Command::Config(command) => cli::run_config(&api, command, json)?,
        Command::Update(args) => cli::update(&api, args, json)?,
        // No daemon is asked: this is the way back when it does not start.
        Command::Rollback(args) => cli::rollback(&cli::RollbackEnv::real()?, args, json)?,
        Command::Settings(command) => cli::run_settings(&api, command, json)?,
        Command::About(args) => cli::about(&api, args, json)?,
        Command::SafeStart(args) => cli::safe_start(&api, args.switch.is_on(), json)?,
        Command::Faults(command) => cli::run_faults(&api, command, json)?,
        Command::Setup(command) => cli::run_setup(&api, command, json)?,
        Command::Quit => cli::quit(&api, json)?,
    };
    print_output(cli, output);
    Ok(())
}

/// Writes text to stdout, treating a closed pipe as a clean end instead of panicking.
///
/// A window gets [`canvas_proto::text::for_terminal`]; a file or another program gets the text as
/// it is.
fn write_stdout(text: &str) {
    use std::io::Write;
    let shown = std::io::stdout().is_terminal().then(|| canvas_proto::text::for_terminal(text));
    let text = shown.as_deref().unwrap_or(text);
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            let _ = writeln!(std::io::stderr(), "could not write to stdout: {e}");
        }
    }
}

/// Prints a value as JSON or as a table.
fn print_json(_cli: &Cli, value: &serde_json::Value) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => write_stdout(&format!("{}\n", cli::printable_json(&text))),
        Err(e) => eprintln!("could not format the answer: {e}"),
    }
}

/// Prints what a command answered: the JSON document with `--json`, the text otherwise.
fn print_output(cli: &Cli, output: cli::Output) {
    match output {
        cli::Output::Json(value) => print_json(cli, &value),
        // `effects source` sent to a file or another program is that file, byte for byte.
        cli::Output::Text(text)
            if matches!(cli.command, Command::Effects(EffectsCommand::Source(_))) && !std::io::stdout().is_terminal() =>
        {
            write_stdout(&text)
        }
        cli::Output::Text(text) => write_stdout(&cli::printable(&text)),
    }
}

/// `canvas-rgb effects check <file> [--png <path>] [--prop k=v]... [--strict]`.
///
/// No daemon is involved: the file is parsed and rendered here.
fn effects_check(cli: &Cli, args: &canvas_daemon::cli::CheckArgs) -> Result<(), CliError> {
    use std::fmt::Write as _;

    let report = canvas_daemon::cli::check_effect_with(&args.file, args.png.as_deref(), &args.props)
        .map_err(CliError::Other)?;
    // The library tile, scored against the quality bar. A script that already failed has no
    // tile worth scoring.
    let tile = if report.errors.is_empty() {
        Some(canvas_daemon::cli::check_tile(&args.file, args.preview.as_deref()).map_err(CliError::Other)?)
    } else {
        None
    };

    let mut problems: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    if !report.errors.is_empty() {
        problems.push("the script reported an error while the frames were rendered".to_string());
    } else if report.black {
        problems.push("the picture stays fully black".to_string());
    }
    if args.strict {
        // The same facts as the default shows, and those of the full standard are problems.
        if !report.moves {
            problems.push(canvas_daemon::thumbnail::NO_MOVEMENT.to_string());
        }
        if report.flat {
            problems.push(canvas_daemon::thumbnail::FLAT_COLOUR.to_string());
        }
    } else {
        if !report.black && !report.moves {
            notes.push("The picture does not move: every frame is the same.".to_string());
        }
        if !report.black && report.flat {
            notes.push("The picture is one solid color.".to_string());
        }
    }
    match &tile {
        Some(tile) => {
            // The tile's warnings and errors are among its problems.
            let shown = if args.strict { &tile.problems } else { &tile.errors };
            problems.extend(shown.iter().map(|p| format!("tile: {p}")));
            if !args.strict {
                notes.extend(tile.warnings.iter().cloned());
            }
            // The loader's warnings are the tile's too; the static scanner's and the flashing one
            // are only the report's (#1182).
            notes.extend(report.warnings.iter().filter(|w| !tile.warnings.contains(w)).cloned());
            notes.extend(tile.notes.iter().cloned());
        }
        // With no tile, nothing else would say what was ignored.
        None if args.strict => problems.extend(report.warnings.iter().cloned()),
        None => notes.extend(report.warnings.iter().cloned()),
    }

    let report_json = serde_json::json!({
        "name": report.name,
        "description": report.description,
        "properties": report.properties.iter().map(|p| serde_json::json!({
            "key": p.key,
            "type": p.kind,
            "default": p.default,
        })).collect::<Vec<_>>(),
        "frames": report.frames,
        "mean_frame_ms": report.mean_frame_ms,
        "max_frame_ms": report.max_frame_ms,
        "moves": report.moves,
        "flat": report.flat,
        "black": report.black,
        "png": report.png,
        "tile": tile.as_ref().map(|t| serde_json::json!({
            "lit_first": t.score.lit_first,
            "lit_last": t.score.lit_last,
            "lit_avg": t.score.lit_avg,
            "rows_lit": t.score.rows_lit,
            "cols_lit": t.score.cols_lit,
            "seam": t.score.seam,
            "step": t.score.step,
            "max_step": t.score.max_step,
            "bar": {
                "lit_avg": canvas_daemon::thumbnail::BAR_LIT_AVG,
                "lit_lightness": canvas_daemon::thumbnail::LIT_LIGHTNESS,
                "seam": canvas_daemon::thumbnail::BAR_SEAM,
                "line_share": canvas_daemon::thumbnail::BAR_LINE_SHARE,
            },
            "dark_on_purpose": t.recipe.as_ref().and_then(|r| r.dark_on_purpose.clone()),
            "problems": t.problems,
            "errors": t.errors,
            "notes": t.notes,
            "gif": t.gif,
            "sheet": t.sheet,
        })),
        "errors": report.errors,
        "warnings": report.warnings,
        "diagnostics": report.diagnostics,
        "problems": problems,
        "notes": notes,
    });

    if !cli.json {
        let mut text = String::new();
        let _ = writeln!(text, "name        {}", cli::printable_line(&report.name));
        if !report.description.is_empty() {
            let _ = writeln!(text, "description {}", cli::printable_line(&report.description));
        }
        if report.properties.is_empty() {
            let _ = writeln!(text, "properties  none");
        } else {
            let _ = writeln!(text, "properties");
            for property in &report.properties {
                let _ = writeln!(
                    text,
                    "  {:<12} {:<8} {}",
                    cli::printable_line(&property.key), property.kind, cli::printable_line(&property.default.to_string())
                );
            }
        }
        let _ = writeln!(
            text,
            "frames      {} rendered, {:.3} ms mean, {:.3} ms max",
            report.frames, report.mean_frame_ms, report.max_frame_ms
        );
        let _ = writeln!(
            text,
            "picture     {}, {}",
            if report.moves {
                "changes over time"
            } else {
                "the same in every frame"
            },
            if report.flat {
                "one flat color"
            } else {
                "not one flat color"
            }
        );
        if let Some(png) = &report.png {
            let _ = writeln!(text, "png         {png}");
        }
        if report.synthetic_audio {
            let _ = writeln!(
                text,
                "sound       checked with a made-up moving sound (no audio device opened)"
            );
        }
        if let Some(tile) = &tile {
            if args.strict {
                let s = &tile.score;
                let _ = writeln!(
                    text,
                    "tile        {:.0} % lit on average ({:.0} % first frame, {:.0} % last), {} of {} rows and {} of {} columns lit at some point over the loop",
                    s.lit_avg * 100.0,
                    s.lit_first * 100.0,
                    s.lit_last * 100.0,
                    s.rows_lit,
                    canvas_daemon::thumbnail::HEIGHT,
                    s.cols_lit,
                    canvas_daemon::thumbnail::WIDTH
                );
                let _ = writeln!(
                    text,
                    "tile seam   {:.1} % where the loop restarts, {:.1} % for a normal step, {:.1} % for the biggest step, {} rows of black at the top or the bottom of a frame",
                    s.seam * 100.0,
                    s.step * 100.0,
                    s.max_step * 100.0,
                    s.band_rows
                );
                let _ = writeln!(
                    text,
                    "tile bar    {:.0} % lit on average (a pixel is lit when its lightness is at least {:.0} of 100), every row and column {:.0} % lit at some point over the loop, seam under {:.0} %, no step over {:.0} %, at most {} rows of black at the top or the bottom of a frame",
                    canvas_daemon::thumbnail::BAR_LIT_AVG * 100.0,
                    canvas_daemon::thumbnail::LIT_LIGHTNESS,
                    canvas_daemon::thumbnail::BAR_LINE_SHARE * 100.0,
                    canvas_daemon::thumbnail::BAR_SEAM * 100.0,
                    canvas_daemon::thumbnail::BAR_MAX_STEP * 100.0,
                    canvas_daemon::thumbnail::BAR_BAND_ROWS
                );
                if let Some(reason) = tile.recipe.as_ref().and_then(|r| r.loop_jump_on_purpose.as_deref()) {
                    let _ = writeln!(text, "tile jump   on purpose: {}", cli::printable_line(reason));
                }
                if let Some(reason) = tile.recipe.as_ref().and_then(|r| r.dark_on_purpose.as_deref()) {
                    let _ = writeln!(text, "tile dark   on purpose: {}", cli::printable_line(reason));
                }
            }
            if let Some(gif) = &tile.gif {
                let _ = writeln!(text, "tile gif    {gif}");
            }
            if let Some(sheet) = &tile.sheet {
                let _ = writeln!(text, "tile sheet  {sheet}");
            }
        }
        for error in &report.errors {
            let _ = writeln!(text, "script      {error}");
        }
        for problem in &problems {
            let _ = writeln!(text, "problem     {}", cli::printable_line(problem));
        }
        for note in &notes {
            let _ = writeln!(text, "note        {}", cli::printable_line(note));
        }
        write_stdout(&cli::printable(&text));
    }

    if problems.is_empty() {
        if cli.json {
            print_json(cli, &report_json);
        }
        Ok(())
    } else {
        // On --json, `main` prints `report_json` once through `failure_document`.
        Err(CliError::Refused {
            message: "the effect is likely broken".to_string(),
            body: report_json,
        })
    }
}

/// `canvas-rgb diag dump-frames ...`.
///
/// Renders locally, with no daemon involved.
fn diag_dump_frames(cli: &Cli, args: &canvas_daemon::cli::DumpFramesArgs) -> Result<(), CliError> {
    let out = std::path::PathBuf::from(&args.out);
    std::fs::create_dir_all(&out).map_err(|e| CliError::Other(format!("could not create {}: {e}", out.display())))?;

    let mut effect = canvas_effects::create(&args.effect)
        .ok_or_else(|| CliError::Other(format!("no effect with the id {}", args.effect)))?;

    // The props, through the shared parser: a repeated property is refused instead of
    // silently keeping the last value (#913).
    let pairs = canvas_daemon::cli::parse_prop_args(&args.props).map_err(CliError::Other)?;
    let mut props = canvas_proto::props::Props::new();
    let schema = effect.schema();
    for (key, value) in pairs {
        let property = schema
            .properties
            .iter()
            .find(|p| p.key == key)
            .ok_or_else(|| CliError::Other(format!("{key} is not a property of this effect")))?;
        let parsed = canvas_daemon::cli::parse_prop_value(&property.kind, &value)
            .map_err(|e| CliError::Other(format!("--prop {key}: {e}")))?;
        props.insert(key, parsed);
    }
    effect.init(&props);

    let mut canvas = canvas_proto::traits::Canvas::new(args.width, args.height);
    let step = 1.0 / args.fps.max(1) as f32;
    let mut time = 0.0f64;

    for frame_index in 0..args.frames {
        effect.update(step, &mut canvas, &canvas_proto::traits::Inputs { time, ..Default::default() });
        let mut rgb = Vec::with_capacity((args.width * args.height * 3) as usize);
        for pixel in &canvas.pixels {
            let c = canvas_proto::Rgb8::from_f32(*pixel);
            rgb.push(c.r);
            rgb.push(c.g);
            rgb.push(c.b);
        }
        let name = format!("frame_{frame_index:05}.rgb");
        std::fs::write(out.join(name), &rgb)
            .map_err(|e| CliError::Other(format!("could not write the frame: {e}")))?;
        time += step as f64;
    }

    let meta = serde_json::json!({
        "width": args.width,
        "height": args.height,
        "frames": args.frames,
        "fps": args.fps,
        "effect": args.effect,
    });
    std::fs::write(
        out.join("meta.json"),
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    )
    .map_err(|e| CliError::Other(format!("could not write meta.json: {e}")))?;

    if cli.json {
        print_json(
            cli,
            &serde_json::json!({
                "out": out.display().to_string(),
                "effect": args.effect,
                "frames": args.frames,
                "fps": args.fps,
                "width": args.width,
                "height": args.height,
            }),
        );
    } else {
        write_stdout(&format!("wrote {} frames to {}\n", args.frames, out.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #913 review (A-081): `diag dump-frames --prop` refuses a repeated property through
    /// the shared parser, instead of silently keeping the last value.
    #[test]
    fn dump_frames_refuses_a_repeated_prop() {
        let out = std::env::temp_dir().join(format!("canvas-rgb-dumpframes-{}", std::process::id()));
        let cli = Cli::try_parse_from([
            "canvas-rgb",
            "diag",
            "dump-frames",
            "--effect",
            "aurora",
            "--frames",
            "1",
            "--width",
            "1",
            "--height",
            "1",
            "--out",
            out.to_str().unwrap(),
            "--prop",
            "speed=1",
            "--prop",
            "speed=2",
        ])
        .unwrap();
        let Command::Diag(DiagCommand::DumpFrames(args)) = &cli.command else {
            panic!("expected dump-frames");
        };
        let error = diag_dump_frames(&cli, args).unwrap_err();
        assert!(error.to_string().contains("--prop speed is given twice"), "{error}");
        let _ = std::fs::remove_dir_all(&out);
    }
}

