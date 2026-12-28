//! Creates a first saved profile on an 8BitDo Ultimate 2 that has none (#1172), through the same
//! function the app calls. For a checked run on a real pad without a second background service.
//!
//! `pad_first_profile`                              only reads: says whether a profile can be created
//! `pad_first_profile --create FILE --i-mean-it`    saves the old image to FILE, writes, compares
//!
//! Turn the pad's reads off in the app first (`canvas-rgb peripherals access <id> --reads off`), so
//! that two programs do not talk to it at once. To go back: `ring_s3 --restore-from FILE --i-mean-it`.

use canvas_adapters::eightbitdo_ultimate2::{EightBitDoUltimate2, PeripheralAdapter};

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let create = args.windows(2).find(|w| w[0] == "--create").map(|w| std::path::PathBuf::from(&w[1]));
    if args.iter().any(|a| a == "--create") && (create.is_none() || !args.iter().any(|a| a == "--i-mean-it")) {
        eprintln!("--create needs a file for the copy, and --i-mean-it: it writes the controller. Nothing was sent.");
        return std::process::ExitCode::FAILURE;
    }
    if create.as_ref().is_some_and(|p| p.exists()) {
        eprintln!("that file exists already; name a new one. Nothing was sent.");
        return std::process::ExitCode::FAILURE;
    }
    let mut pad = EightBitDoUltimate2::new();
    let outcome = run(&mut pad, create.as_deref()).await;
    let _ = pad.disconnect().await;
    match outcome {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

async fn run(pad: &mut EightBitDoUltimate2, create: Option<&std::path::Path>) -> Result<(), String> {
    if pad.discover().await.map_err(|e| e.to_string())?.is_empty() {
        return Err("no controller is connected".into());
    }
    pad.connect().await.map_err(|e| e.to_string())?;
    let id = pad.device_id();
    println!("connection: {:?}", pad.connection());
    // Only this run may write, and only when it was asked to: a dry run stops after the read.
    pad.set_writes_enabled(true);
    let nowhere = std::path::Path::new("unused");
    let mode = pad.create_profile(&id, create.unwrap_or(nowhere), create.is_none()).await.map_err(|e| e.to_string())?;
    pad.set_writes_enabled(false);
    match create {
        None => println!("a profile can be created for the controller's mode ({mode}). Nothing was written."),
        Some(copy) => println!(
            "a profile for {mode} is written and reads back the same. The old image is in {}.",
            copy.display()
        ),
    }
    Ok(())
}
