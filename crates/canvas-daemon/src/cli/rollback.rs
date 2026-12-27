//! `canvas-rgb rollback`: back to the version before the last update (#1108). No daemon is asked.

use super::*;

use canvas_client::rollback::{self, Runner, Settings, Source};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// Which settings the earlier version should start with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SettingsChoice {
    /// The settings from before the update.
    Before,
    /// The settings as they are now.
    Keep,
}

/// `canvas-rgb rollback [--settings before|keep] [--dry-run]`
#[derive(Debug, Args)]
pub struct RollbackArgs {
    /// Which settings the earlier version starts with. Without it nothing is started.
    #[arg(long, value_enum)]
    pub settings: Option<SettingsChoice>,
    /// Say what would happen and download nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// Where this PC keeps things, and who is asking.
pub struct RollbackEnv {
    /// The person's settings folder.
    pub home: PathBuf,
    /// The running version.
    pub current: String,
    /// Run as administrator: Setup would then start with no permission prompt, and leave the
    /// tray elevated.
    pub elevated: bool,
}

impl RollbackEnv {
    pub fn real() -> Result<Self, CliError> {
        Ok(Self {
            home: crate::paths::home(),
            current: crate::version(),
            elevated: crate::elevated::ElevatedError::check().is_err(),
        })
    }
}

/// What a script can rely on, as `--help` says it.
pub(super) const ROLLBACK_FOR_SCRIPTS: &str = "For scripts: --dry-run --json is reliable. Exit code 1 means \
     going back did not start or did not finish, and the message says why. When Setup closes this command, \
     as it does when going back works, the exit code is -1, whether it works or not: when Setup has ended, \
     read the version with canvas-rgb --version.";

const NONE: &str = "There is no earlier version to go back to on this PC.";
const NO_COPY: &str = "There is no settings copy from before the update. Use --settings keep.";

/// Runs the command with the real effects.
pub fn rollback(env: &RollbackEnv, args: &RollbackArgs, json: bool) -> Result<Output, CliError> {
    rollback_with(env, args, json, &Source::production(), &Runner::real())
}

pub(crate) fn rollback_with(
    env: &RollbackEnv,
    args: &RollbackArgs,
    json: bool,
    source: &Source,
    runner: &Runner<'_>,
) -> Result<Output, CliError> {
    let found = rollback::available_from(&env.home, &env.current, &source.floor);
    let document = serde_json::json!({
        "available": found.is_some(),
        "version": found.as_ref().map(|r| r.version.as_str()),
        "from": env.current,
        "settings_copy": found.as_ref().is_some_and(|r| r.settings_copy),
    });
    let answer = |text: String, document: serde_json::Value| {
        Ok(if json { Output::Json(document) } else { Output::Text(format!("{text}\n")) })
    };
    let Some(found) = found else {
        return if args.dry_run { answer(NONE.into(), document) } else { Err(CliError::Other(NONE.into())) };
    };
    let old = &found.version;
    let what = if found.settings_copy {
        format!(
            "canvas-rgb can go back to {old} from {}. Run it again with --settings before (your settings \
             from before the update) or --settings keep (your settings now). Both copies are kept.",
            env.current
        )
    } else {
        format!(
            "canvas-rgb can go back to {old} from {}. There is no settings copy from before the update, \
             so run it again with --settings keep (your settings now).",
            env.current
        )
    };
    if args.settings == Some(SettingsChoice::Before) && !found.settings_copy {
        return Err(CliError::Other(NO_COPY.into()));
    }
    if args.dry_run {
        return match args.settings {
            None => answer(what, document),
            Some(choice) => {
                let with = match choice {
                    SettingsChoice::Before => "your settings from before the update",
                    SettingsChoice::Keep => "your settings as they are now",
                };
                answer(
                    format!(
                        "Would download canvas-rgb {old} and go back to it from {} with {with}. Windows would \
                         ask for permission.",
                        env.current
                    ),
                    document,
                )
            }
        };
    }
    let Some(choice) = args.settings else {
        return Err(CliError::Choose { message: what, body: document });
    };
    if env.elevated {
        return Err(CliError::Other(
            "Run this from a window that is not run as administrator. Windows asks for permission by itself.".into(),
        ));
    }
    let settings = match choice {
        SettingsChoice::Before => Settings::Before,
        SettingsChoice::Keep => Settings::Keep,
    };
    // With --json, stdout stays one document.
    let say = |line: String| {
        if json {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    };
    say(format!("Downloading canvas-rgb {old}."));
    let installer = rollback::fetch_from(source, &found, &mut |_, _| {}, &AtomicBool::new(false))
        .map_err(|e| CliError::Other(e.to_string()))?;
    // Said once Setup runs, and before it ends this program.
    let takes_over = format!(
        "Setup takes over now. Once Windows has your permission it closes this command, and canvas-rgb \
         {old} opens when it is done."
    );
    rollback::start_with(installer, settings, runner, &mut || say(takes_over.clone()))
        .map_err(|e| CliError::Other(e.to_string()))?;
    answer("Setup was started.".into(), document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas_client::release::DownloadPolicy;
    use std::cell::Cell;
    use std::io::{Read, Write};

    /// The updater's test release: `payload.bin`, signed as 0.1.1 with the test key.
    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src-tauri/tests/fixtures/update/");

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{FIXTURES}{name}")).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    /// A release server on this PC, and how many requests it has had.
    fn release_server() -> (Source, std::sync::Arc<std::sync::atomic::AtomicU32>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counted = hits.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut request = [0u8; 4096];
                let read = stream.read(&mut request).unwrap_or(0);
                let signature = String::from_utf8_lossy(&request[..read]).contains(".exe.sig ");
                let body = fixture(if signature { "payload.bin.sig" } else { "payload.bin" });
                let head = format!("HTTP/1.1 200 X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
            }
        });
        let source = Source {
            base: format!("http://127.0.0.1:{port}"),
            pubkey: String::from_utf8(fixture("test.key.pub")).unwrap().trim().into(),
            policy: DownloadPolicy { https_only: false, hosts: vec!["127.0.0.1".into()] },
            floor: "0.1.0".into(),
        };
        (source, hits)
    }

    struct Pc(PathBuf);

    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Pc {
        fn env(&self) -> RollbackEnv {
            RollbackEnv { home: self.0.clone(), current: "0.2.0".into(), elevated: false }
        }
    }

    /// 0.1.1 ran and then 0.2.0, with the copy the background service itself makes, or with none.
    fn pc(with_copy: bool) -> Pc {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let pc = Pc(std::env::temp_dir().join(format!("canvas-rgb-cli-rollback-{}-{n}", std::process::id())));
        std::fs::create_dir_all(&pc.0).unwrap();
        std::fs::write(pc.0.join("config.toml"), "settings").unwrap();
        crate::version_backup::on_start(&pc.0, "0.1.1").unwrap();
        crate::version_backup::on_start(&pc.0, "0.2.0").unwrap();
        if !with_copy {
            std::fs::remove_file(pc.0.join("version-backups").join("latest-0.1.1")).unwrap();
        }
        pc
    }

    struct Call {
        answer: Result<Output, CliError>,
        launched: bool,
        requests: u32,
    }

    fn call(env: &RollbackEnv, words: &[&str], code: u32) -> Call {
        let mut line = vec!["canvas-rgb", "rollback"];
        line.extend_from_slice(words);
        let cli = Cli::try_parse_from(line).expect("the command parses");
        let Command::Rollback(args) = &cli.command else { panic!("not rollback") };
        let (source, hits) = release_server();
        let launched = Cell::new(false);
        let answer = rollback_with(
            env,
            args,
            false,
            &source,
            &Runner {
                launch: &|_| {
                    launched.set(true);
                    Ok(None)
                },
                wait: &|_| Some(code),
                setup_running: &|| false,
                app_dir: env.home.join("app"),
            },
        );
        Call { answer, launched: launched.get(), requests: hits.load(std::sync::atomic::Ordering::SeqCst) }
    }

    #[test]
    fn without_settings_it_says_what_it_would_do_exits_2_and_downloads_nothing() {
        let pc = pc(true);
        let called = call(&pc.env(), &[], 0);
        let error = called.answer.expect_err("a choice is needed");
        assert_eq!(error.exit_code(), 2);
        assert_eq!(
            error.to_string(),
            "canvas-rgb can go back to 0.1.1 from 0.2.0. Run it again with --settings before (your settings \
             from before the update) or --settings keep (your settings now). Both copies are kept."
        );
        assert!(!called.launched && called.requests == 0);
    }

    #[test]
    fn a_dry_run_downloads_nothing_and_writes_no_request() {
        let pc = pc(true);
        for words in [&["--dry-run"][..], &["--dry-run", "--settings", "before"]] {
            let called = call(&pc.env(), words, 0);
            assert!(called.answer.is_ok() && !called.launched && called.requests == 0);
        }
        assert!(!pc.0.join("restore-request.json").exists());
    }

    #[test]
    fn going_back_asks_the_old_version_for_the_copy_the_background_service_made() {
        let pc = pc(true);
        std::fs::write(pc.0.join("config.toml"), "newer settings").unwrap();
        let called = call(&pc.env(), &["--settings", "before"], 0);
        assert!(called.answer.is_ok() && called.launched && called.requests == 2);
        // The old version's first start.
        crate::version_backup::on_start(&pc.0, "0.1.1").unwrap();
        assert_eq!(std::fs::read_to_string(pc.0.join("config.toml")).unwrap(), "settings");
    }

    #[test]
    fn a_setup_that_stops_early_says_that_its_own_message_says_why() {
        let pc = pc(true);
        let called = call(&pc.env(), &["--settings", "keep"], 7);
        assert_eq!(
            called.answer.unwrap_err().to_string(),
            "Setup stopped before changing anything. Its own message says why."
        );
    }

    #[test]
    fn before_without_a_copy_and_nothing_to_go_back_to_are_refused() {
        let pc = pc(false);
        let called = call(&pc.env(), &["--settings", "before"], 0);
        assert!(called.answer.unwrap_err().to_string().contains("no settings copy") && !called.launched);
        let env = RollbackEnv { current: "0.1.1".into(), ..pc.env() };
        std::fs::write(pc.0.join("version-backups").join("last-version"), "0.1.1").unwrap();
        let called = call(&env, &["--settings", "keep"], 0);
        assert_eq!(called.answer.unwrap_err().to_string(), NONE);
        assert!(!called.launched);
    }

    #[test]
    fn the_help_says_what_a_script_can_rely_on() {
        let help = Cli::try_parse_from(["canvas-rgb", "rollback", "--help"]).expect_err("help").to_string();
        let words = help.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(words.contains("canvas-rgb --version") && words.contains("--dry-run --json is reliable"), "{help}");
        assert!(words.contains("the exit code is -1"), "{help}");
    }

    #[test]
    fn a_window_run_as_administrator_starts_nothing() {
        let pc = pc(true);
        let env = RollbackEnv { elevated: true, ..pc.env() };
        let called = call(&env, &["--settings", "keep"], 0);
        assert!(called.answer.unwrap_err().to_string().contains("not run as administrator"));
        assert!(!called.launched && called.requests == 0);
    }
}
