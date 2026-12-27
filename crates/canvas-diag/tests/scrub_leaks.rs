//! End-to-end leak gate for the diagnostics zip (#1129).
//!
//! Plants fake personal values across config files, user logs, and fake machine service logs,
//! writes a real bundle through `Bundle::write`, and asserts that none of the planted values
//! survive while diagnostic controls and user-typed scene names do.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use canvas_diag::bundle::Bundle;
use canvas_diag::scrub::Scrubber;
use canvas_diag::service_logs::LogFs;

struct FakeServiceLogs {
    contents: Vec<u8>,
}

impl LogFs for FakeServiceLogs {
    fn exists(&self, _p: &Path) -> Result<bool, String> {
        Ok(true)
    }

    fn is_reparse(&self, _p: &Path) -> Result<bool, String> {
        Ok(false)
    }

    fn owner(&self, _p: &Path) -> Result<String, String> {
        Ok("S-1-5-18".to_string())
    }

    fn files(&self, _p: &Path) -> Result<Vec<PathBuf>, String> {
        Ok(vec![PathBuf::from("canvas-rgb-svc.log")])
    }

    fn open_checked(&self, _p: &Path) -> Result<Vec<u8>, String> {
        Ok(self.contents.clone())
    }
}

fn read_zip(path: &str) -> BTreeMap<String, String> {
    let bytes = std::fs::read(path).expect("zip exists");
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("valid zip");
    let mut entries = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).expect("zip entry");
        let mut text = String::new();
        entry.read_to_string(&mut text).expect("utf-8 entry");
        entries.insert(entry.name().expect("entry name").to_string(), text);
    }
    entries
}

fn temp_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "canvas-diag-scrub-leaks-{tag}-{}-{}",
        std::process::id(),
        canvas_diag::paths::timestamp()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp root");
    dir
}

#[test]
fn diagnostics_zip_hides_planted_personal_data_and_keeps_controls() {
    let root = temp_root("gate");
    std::env::set_var(canvas_diag::paths::HOME_ENV, &root);

    let home = root.join("home");
    let logs = root.join("logs");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&logs).unwrap();

    // Planted values across every config file, user log, and fake service log.
    let profile_backslash = concat!("C:\\", "Users\\Alice");
    let profile_slash = concat!("C:/", "Users/alice");
    let profile_short = concat!("C:\\", "Users\\ALICE~1");
    let profile_json = concat!("C:\\\\", "Users\\\\Alice");
    let profile_url = "C%3A%5CUsers%5CAlice";

    // The API token sits beside config files and must never enter the zip.
    std::fs::write(home.join("api-token"), "TOP-SECRET-TOKEN-VALUE").unwrap();

    std::fs::write(
        home.join("config.toml"),
        format!(
            "brightness = 80\n# {profile_backslash}\\notes.txt {profile_short}\\a.txt {profile_url}\\b.txt\n# contact alice.fake@example.invalid on ALICE-PC\n"
        ),
    )
    .unwrap();

    std::fs::write(
        home.join("zones.json"),
        r#"{"schema_version":1,"sizes":{"openrgb:Alice-KB":{"0":10},"OPENRGB:UPPER-99":{"0":4},"openrgb:DE:AD:BE:EF:00:01":{"0":2}}}"#,
    )
    .unwrap();

    std::fs::write(
        home.join("lights.json"),
        r#"{"schema_version":1,"lights":[{"id":"openrgb:Alice-KB#z0","device_id":"openrgb:Alice-KB","zone_index":0,"arrangement":"strip"},{"id":"openrgb:DE:AD:BE:EF:00:01#z0","device_id":"openrgb:DE:AD:BE:EF:00:01","zone_index":0,"arrangement":"strip"}],"chains":[]}"#,
    )
    .unwrap();

    std::fs::write(
        home.join("scenes.json"),
        r#"{"schema_version":1,"active":"s1","scenes":[{"id":"s1","name":"Cozy Desk","rev":1,"groups":[{"id":"g1","name":"Warm Glow","members":["openrgb:Alice-KB#z0","openrgb:DE:AD:BE:EF:00:01#z0"],"plays":{"type":"effect","effect":"html:aurora-night","props":{}}}]}]}"#,
    )
    .unwrap();

    std::fs::write(
        home.join("peripherals.json"),
        r#"{"schema_version":1,"peripherals":{"attack-shark-x6:id.fake@example.invalid":{"reads":true,"writes":false}}}"#,
    )
    .unwrap();

    std::fs::write(
        logs.join("canvas-rgbd.log"),
        format!(
            "v0.25.1 listening on 127.0.0.1:9430\n\
             opened {profile_slash}/secret.html and \"{profile_json}\\\\file.json\"\n\
             outside D:\\PrivateWork\\notes.txt\n\
             allowed C:\\Program Files\\canvas-rgb\\openrgb\\OpenRGB.exe\n\
             peer 192.0.2.44 and 198.51.100.7 and 2001:db8::42\n\
             mac AA:BB:CC:DD:EE:FF and 10-20-30-40-50-60\n\
             users Alice Анна анна host ALICE-PC email alice.fake@example.invalid\n\
             devices openrgb:Alice-KB OPENRGB:UPPER-99 openrgb:DE:AD:BE:EF:00:01 attack-shark-x6:id.fake@example.invalid hid:USB\\VID_1234\\SERIAL-88\n\
             the audio capture opened Alice's AirPods ({{0.0.0.00000000}}.{{cafebabe-0001}}): 48000 Hz, 2 channels\n"
        ),
    )
    .unwrap();

    std::fs::write(
        logs.join("tray.log"),
        "owner S-1-5-21-111111-222222-333333-1001 vs S-1-5-18\n",
    )
    .unwrap();

    let service = FakeServiceLogs {
        contents: b"service saw openrgb:Alice-KB and 192.0.2.44 and Alice\n".to_vec(),
    };

    let scrubber = Scrubber::new(
        Some(profile_backslash.to_string()),
        Some("Alice".to_string()),
        Some("ALICE-PC".to_string()),
    );
    let non_ascii = Scrubber::new(None, Some("Анна".to_string()), None);
    // Bundle accepts one Scrubber; plant the primary Windows account above and also verify the
    // non-ASCII user name via a second pass on the same tree below.
    let bundle = Bundle::with_dirs(
        home.clone(),
        logs.clone(),
        PathBuf::from("machine/logs"),
        Box::new(service),
    );
    let written = bundle.write(&scrubber).expect("bundle writes");
    let entries = read_zip(written.path.as_deref().expect("zip path"));

    for expected_file in [
        "config/config.toml",
        "config/zones.json",
        "config/lights.json",
        "config/scenes.json",
        "config/peripherals.json",
        "logs/canvas-rgbd.log",
        "logs/tray.log",
        "service-logs/canvas-rgb-svc.log",
    ] {
        assert!(entries.contains_key(expected_file), "missing {expected_file}: {:?}", entries.keys());
    }
    assert!(!entries.keys().any(|k| k.contains("api-token")), "api-token in zip: {:?}", entries.keys());

    let joined: String = entries.values().map(String::as_str).collect::<Vec<_>>().join("\n");
    let lower = joined.to_lowercase();

    for forbidden in [
        "alice",
        "alice~1",
        "alice-pc",
        "alice.fake@example.invalid",
        "id.fake@example.invalid",
        "192.0.2.44",
        "198.51.100.7",
        "2001:db8::42",
        "aa:bb:cc:dd:ee:ff",
        "10-20-30-40-50-60",
        "de:ad:be:ef:00:01",
        "privatework",
        "s-1-5-21-111111-222222-333333-1001",
        "airpods",
        "cafebabe-0001",
        "alice-kb",
        "-kb",
        "upper-99",
        "serial-88",
        "vid_1234",
        "top-secret-token-value",
        "c%3a%5cusers%5calice",
        "<user>-kb",
    ] {
        assert!(
            !lower.contains(forbidden),
            "planted secret leaked ({forbidden}) in zip:\n{joined}"
        );
    }

    // Also verify the non-ASCII user name is scrubbed when it is the active account name.
    let cyrillic_bundle = Bundle::with_dirs(
        home,
        logs,
        PathBuf::from("machine/logs"),
        Box::new(FakeServiceLogs { contents: b"service saw \xd0\x90\xd0\xbd\xd0\xbd\xd0\xb0\n".to_vec() }),
    );
    let cyrillic_written = cyrillic_bundle.write(&non_ascii).expect("cyrillic bundle writes");
    let cyrillic_entries = read_zip(cyrillic_written.path.as_deref().expect("zip path"));
    let cyrillic_joined: String = cyrillic_entries.values().map(String::as_str).collect::<Vec<_>>().join("\n");
    assert!(
        !cyrillic_joined.to_lowercase().contains("анна"),
        "non-ASCII user name leaked:\n{cyrillic_joined}"
    );

    // Controls and user-typed scene names must survive.
    for keep in [
        "127.0.0.1:9430",
        "0.25.1",
        r"C:\Program Files\canvas-rgb\openrgb\OpenRGB.exe",
        "S-1-5-18",
        "48000 Hz",
        "Cozy Desk",
        "device-",
    ] {
        assert!(joined.contains(keep), "control value missing ({keep}) in zip:\n{joined}");
    }

    // Same device id gets the same alias number across config, logs, and service logs.
    let zones: serde_json::Value = serde_json::from_str(&entries["config/zones.json"]).unwrap();
    let lights: serde_json::Value = serde_json::from_str(&entries["config/lights.json"]).unwrap();
    let kb_alias = lights["lights"][0]["device_id"].as_str().expect("alias string");
    assert!(kb_alias.starts_with("device-"), "{kb_alias}");
    assert!(zones["sizes"][kb_alias].is_object(), "zones missing {kb_alias}: {zones}");
    assert!(
        entries["service-logs/canvas-rgb-svc.log"].contains(kb_alias),
        "service log missing {kb_alias}: {}",
        entries["service-logs/canvas-rgb-svc.log"]
    );

    let _ = std::fs::remove_dir_all(&root);
}
