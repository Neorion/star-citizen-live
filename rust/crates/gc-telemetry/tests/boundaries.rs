//! The licence's rules, checked on the source tree:
//!
//! - game actions: one file can reach the game's action service, one crate can
//!   press keys, and only the Cockpit's buttons may ask either;
//! - local only: telemetry reaches no server route, Fabric message, overlay
//!   group view, voice payload or dashboard field;
//! - the SDK pin in Cargo.toml matches the one the docs and code name.

use std::path::{Path, PathBuf};

fn rust_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if p.is_dir() {
            if name == "target" || name.starts_with('.') {
                continue;
            }
            rust_files(&p, out);
        } else if name.ends_with(".rs") {
            out.push(p);
        }
    }
}

/// The one file that may use the game's action service.
const ACTION_FILE: &str = "actions.rs";
/// Names that reach the game's action calls, anywhere in our code.
const ACTION_WORDS: &[&str] = &[
    "trigger_game_action",
    "TriggerGameAction",
    "list_triggerable_actions",
    "ListTriggerableActions",
    "TriggerableAction",
    "service_client",
    "GameTelemetryServiceClient",
    "ActionsReceiver",
    "ChannelReceiver",
];
/// The SDK's actions list and its live channel (which can call any RPC),
/// in files that use the SDK.
const RECEIVER_WORDS: &[&str] = &[
    "rx.actions",
    "rx.channel",
    ".actions.borrow",
    ".channel.borrow",
    ".actions.changed",
    ".channel.changed",
];

#[test]
fn only_the_actions_file_can_reach_the_games_action_service() {
    let mut files = Vec::new();
    rust_files(&rust_dir().join("crates"), &mut files);
    let me = Path::new(file!()).file_name().unwrap().to_owned();
    let mut hits = Vec::new();
    for f in &files {
        if f.file_name() == Some(&me)
            || f.ends_with(Path::new("gc-telemetry/src").join(ACTION_FILE))
            // Its tests play the game's side.
            || f.ends_with("gc-telemetry/tests/mock.rs")
        {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        let uses_sdk = text.contains("sc_telemetry");
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let receivers = if uses_sdk { RECEIVER_WORDS } else { &[] };
            for w in ACTION_WORDS.iter().chain(receivers) {
                if code.contains(w) {
                    hits.push(format!("{}:{}: {}", f.display(), n + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "game-action code found:\n{}",
        hits.join("\n")
    );
}

/// Words that start an action, and the only files (besides the ones that
/// define them) that may hold them.
#[test]
fn only_the_cockpit_buttons_can_start_an_action() {
    let crates = rust_dir().join("crates");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    let rules: &[(&str, &[&str])] = &[
        (
            "press_action(",
            &[
                "gc-telemetry/src/reader.rs",
                "gc-telemetry/tests/mock.rs",
                "gc-app/src/telemetry_view.rs",
                "gc-app/src/cockpit_actions.rs",
            ],
        ),
        ("gc_gamekeys", &["gc-app/src/cockpit_actions.rs"]),
        ("SendInput", &["gc-gamekeys/src/win.rs"]),
        ("keybd_event", &[]),
        ("PostMessageW", &[]),
        ("SetCursorPos", &[]),
        ("mouse_event", &[]),
    ];
    let me = Path::new(file!()).file_name().unwrap().to_owned();
    let mut hits = Vec::new();
    for f in &files {
        if f.file_name() == Some(&me) {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        for (word, allowed) in rules {
            let used = text
                .lines()
                .any(|l| l.split("//").next().unwrap_or("").contains(word));
            if used && !allowed.iter().any(|a| f.ends_with(a)) {
                hits.push(format!("{}: {word}", f.display()));
            }
        }
    }
    assert!(hits.is_empty(), "action code outside its place: {hits:#?}");
    // And within that file, only a click starts one.
    let buttons = std::fs::read_to_string(crates.join("gc-app/src/cockpit_actions.rs")).unwrap();
    let code = buttons.split("#[cfg(test)]").next().unwrap();
    assert_eq!(code.matches("self.start(").count(), 1);
    assert_eq!(
        code.matches("clicked()").count(),
        1 + code.matches("small_button(").count()
    );
    let mut keys_users = Vec::new();
    for e in std::fs::read_dir(&crates).unwrap() {
        let dir = e.unwrap().path();
        let toml = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default();
        if toml.contains("gc-gamekeys = ") {
            keys_users.push(dir.file_name().unwrap().to_string_lossy().to_string());
        }
    }
    assert_eq!(keys_users, ["gc-app"]);
}

/// Crates that carry data off the PC or to other players.
const SHARING_CRATES: &[&str] = &[
    "gc-server",
    "gc-bridge",
    "gc-overlay",
    "gc-voice",
    "gc-voice-rtc",
    "gc-screens-social",
    "gc-core",
    "gc-model",
];

#[test]
fn only_the_app_depends_on_the_reader() {
    let crates = rust_dir().join("crates");
    let mut dependents = Vec::new();
    for e in std::fs::read_dir(&crates).unwrap() {
        let dir = e.unwrap().path();
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        if name == "gc-telemetry" {
            continue;
        }
        let Ok(toml) = std::fs::read_to_string(dir.join("Cargo.toml")) else {
            continue;
        };
        if toml.contains("gc-telemetry") {
            dependents.push(name);
        }
    }
    assert_eq!(dependents, vec!["gc-app".to_string()]);
    for c in SHARING_CRATES {
        assert!(
            !dependents.iter().any(|d| d == c),
            "{c} depends on gc-telemetry"
        );
    }
}

#[test]
fn the_app_keeps_telemetry_out_of_what_it_shares() {
    // Inside gc-app, only the settings view, the Cockpit tab, the alert
    // cards, the shell and main.rs may touch the reader; the server feeds, overlay view, voice and runtime
    // (which feed the dashboard, Fabric and other players) may not.
    let src = rust_dir().join("crates/gc-app/src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let allowed = [
        "telemetry_view.rs",
        "cockpit.rs",
        "cockpit_foot.rs",
        "cockpit_alerts.rs",
        "cockpit_actions.rs",
        "moment_links.rs",
        "shell.rs",
        "main.rs",
        "settings.rs",
    ];
    let mut hits = Vec::new();
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        if allowed.contains(&name.as_str()) {
            continue;
        }
        // lib.rs may declare the module, and nothing more.
        let text = std::fs::read_to_string(f)
            .unwrap()
            .replace("pub mod telemetry_view;", "");
        if text.contains("gc_telemetry") || text.contains("telemetry_view") {
            hits.push(f.display().to_string());
        }
    }
    assert!(hits.is_empty(), "telemetry used in: {hits:?}");

    // The On Foot page is on the list as a part of the Cockpit tab: private
    // to it, and it only draws.
    let tab = std::fs::read_to_string(src.join("cockpit.rs")).unwrap();
    assert!(tab.lines().any(|l| l == "mod cockpit_foot;"));
    let page = std::fs::read_to_string(src.join("cockpit_foot.rs")).unwrap();
    let page = page.split("#[cfg(test)]").next().unwrap();
    for word in ["gc_screen", "std::fs", "std::net", "serde_json", "Remote"] {
        assert!(!page.contains(word), "the On Foot page uses {word}");
    }
    // Its drawing kit is private to the tab too, and knows no telemetry.
    assert!(tab.lines().any(|l| l == "mod cockpit_look;"));
}

/// The event log is kept in memory only: nothing writes or sends it.
#[test]
fn the_event_log_stays_in_memory() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/events.rs");
    let text = std::fs::read_to_string(src).unwrap();
    let code = text.split("#[cfg(test)]").next().unwrap();
    for word in ["std::fs", "std::net", "serde", "File", "Serialize"] {
        assert!(!code.contains(word), "the event log uses {word}");
    }
}

/// Made-up readings are for pictures and tests. The app itself never shows
/// them as if the game had sent them.
#[test]
fn the_app_never_makes_up_readings() {
    let mut files = Vec::new();
    rust_files(&rust_dir().join("crates"), &mut files);
    let mut hits = Vec::new();
    for f in &files {
        let path = f.to_string_lossy().replace('\\', "/");
        if path.contains("/tests/") || path.contains("/examples/") {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        let code = text.split("#[cfg(test)]").next().unwrap();
        if code.contains("TelemetryHub::fixed(") || code.contains("Self::fixed(") {
            hits.push(path);
        }
    }
    assert!(hits.is_empty(), "made-up readings in: {hits:?}");
}

/// What the reader feeds on this PC: the saved ship places, the minutes of
/// server health, the Cargo position and the overlay's tracked contract.
const FED_WORDS: &[&str] = &[
    "ShipsHandle",
    "gc_travel::ships",
    "ships.json",
    "server_health",
    "HealthSample",
    ".position()",
    "TrackedContract",
];

#[test]
fn what_telemetry_feeds_is_not_served_or_shared() {
    let crates = rust_dir().join("crates");
    let mut files = Vec::new();
    for c in SHARING_CRATES {
        // The overlay draws the tracked contract; its group view must not.
        if *c != "gc-overlay" {
            rust_files(&crates.join(c), &mut files);
        }
    }
    files.push(crates.join("gc-overlay/src/group.rs"));
    let app = crates.join("gc-app/src");
    for f in ["server_feeds.rs", "runtime.rs"] {
        let f = app.join(f);
        assert!(f.exists(), "{} moved", f.display());
        files.push(f);
    }
    let mut hits = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        for w in FED_WORDS {
            if text.contains(w) {
                hits.push(format!("{}: {w}", f.display()));
            }
        }
    }
    assert!(hits.is_empty(), "telemetry-fed data in: {hits:#?}");
}

#[test]
fn the_sdk_pin_is_the_same_everywhere() {
    let toml =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let revs: Vec<&str> = toml
        .lines()
        .filter_map(|l| l.split("rev = \"").nth(1))
        .map(|r| r.split('"').next().unwrap())
        .collect();
    assert_eq!(revs.len(), 3, "client, proto and mock are pinned");
    for r in &revs {
        assert_eq!(*r, gc_telemetry::SDK_PIN);
    }
    let pickup = std::fs::read_to_string(rust_dir().join("PICKUP.md")).unwrap();
    assert!(
        pickup.contains(gc_telemetry::SDK_PIN) && pickup.contains(gc_telemetry::SDK_RELEASE),
        "PICKUP.md names the SDK pin and release"
    );
    let notes =
        std::fs::read_to_string(rust_dir().join("third_party/starcitizen-sdk/README.md")).unwrap();
    assert!(notes.contains(gc_telemetry::SDK_PIN));
    // The licence files are the SDK's own.
    assert!(gc_telemetry::SDK_LICENSE.starts_with("Star Citizen Developer Terms and Licence"));
    assert!(gc_telemetry::SDK_NOTICE.starts_with("Star Citizen SDK"));
}

#[test]
fn the_release_page_text_matches_the_app() {
    let doc = std::fs::read_to_string(rust_dir().join("docs/game-telemetry.md")).unwrap();
    for (head, body) in gc_telemetry::EXPLANATION {
        assert!(
            doc.contains(&format!("## {head}")),
            "missing heading {head}"
        );
        assert!(
            doc.contains(body),
            "docs/game-telemetry.md differs under {head}"
        );
    }
    assert!(doc.contains(gc_telemetry::INDEPENDENCE));
}
