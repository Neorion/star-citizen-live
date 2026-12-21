//! Wiring smoke test: the real gc-core (and gc-server) on a copy of a golden
//! fixture log in a temp folder, sidecar disabled, driving the real shell.

use egui::vec2;
use egui_kittest::Harness;
use gc_app::runtime::{Runtime, RuntimeConfig, SidecarMode, Waker};
use gc_app::settings::AppSettings;
use gc_app::{HostCmd, Shell, ShellParts, SidecarPhase};
use gc_bridge::SidecarConfig;
use gc_core::{CoreConfig, Tuning};
use gc_screen::{Prefs, Registry};
use gc_server::ServerConfig;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const WAIT: Duration = Duration::from_secs(20);

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../golden/fixtures/{name}.log"))
}

fn http_get(url: &str, path: &str) -> (u16, String) {
    let authority = url.strip_prefix("http://").unwrap();
    let mut s = TcpStream::connect(authority).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (status, out)
}

fn run_until(h: &mut Harness<'_, Shell>, what: &str, f: impl Fn(&Shell) -> bool) {
    let start = Instant::now();
    loop {
        h.run();
        if f(h.state()) {
            return;
        }
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn real_core_live_event_reaches_the_shell() {
    let tmp = tempfile::tempdir().unwrap();
    let live_dir = tmp.path().join("StarCitizen").join("LIVE");
    fs::create_dir_all(live_dir.join("logbackups")).unwrap();
    let live = live_dir.join("Game.log");
    fs::copy(fixture("sample-missions"), &live).unwrap();
    let data = tmp.path().join("data");

    let settings = AppSettings::default();
    let cfg = RuntimeConfig {
        data_dir: data.clone(),
        core: CoreConfig {
            data_dir: data.join("engine"),
            log_path: Some(live.clone()),
            utc_offset_minutes: Some(0),
            backfill: false,
            ..Default::default()
        },
        tuning: Some(Tuning {
            poll_interval: Duration::from_millis(50),
            flush_interval: Duration::from_millis(50),
            scan_install_roots: false,
            ..Tuning::default()
        }),
        server: Some(ServerConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            port_fallback: false,
            ..Default::default()
        }),
        feeds: None,
        sidecar: SidecarMode::Disabled("test".into()),
        settings: settings.clone(),
    };
    let (rt, started) = Runtime::start(cfg, Waker::none()).unwrap();
    let overlay = started.overlay.clone();
    assert!(started.remote.is_offline(), "no sidecar: offline remote");
    assert_eq!(started.sidecar, SidecarPhase::Disabled("test".into()));
    let url = rt.server_url().expect("server started");

    let shell = Shell::new(ShellParts {
        registry: Registry::default(),
        local: started.local,
        remote: started.remote,
        prefs: Prefs::default(),
        settings,
        data_dir: data.clone(),
        events: started.events,
        host: started.host,
        sidecar: started.sidecar,
        overlay: Some(started.overlay),
    });
    let mut h = Harness::builder()
        .with_size(vec2(1000.0, 700.0))
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);

    run_until(&mut h, "log open", |s| s.log_status().1);
    run_until(&mut h, "seeded counts", |s| s.counts().missions > 0);
    assert!(!h.state().gates().sidecar_up);

    let extra = fs::read_to_string(fixture("sample-combat")).unwrap();
    OpenOptions::new()
        .append(true)
        .open(&live)
        .unwrap()
        .write_all(extra.as_bytes())
        .unwrap();
    run_until(&mut h, "live event", |s| s.live_seen() > 0);
    assert!(h.state().last_live_kind().is_some());

    // A live kill of the signed-in player (login seen only in the seeded
    // part of the log) lands under Deaths on the overlay, not Kills.
    let killed = "<2026-06-17T09:00:00.000Z> [Notice] <Actor Death> CActor::Kill: \
        'TestPilot' [456789012345] in zone 'OOC_Stanton_3a_Lyria' killed by 'Outlaw-Joe' \
        [223456789012] using 'BEHR_Pistol_S1_123456789012' [Class BEHR_Pistol_S1] with damage \
        type 'Bullet' from direction x: 0.1, y: 0.2, z: 0.3 [Team_ActorTech][Actor]\n";
    OpenOptions::new()
        .append(true)
        .open(&live)
        .unwrap()
        .write_all(killed.as_bytes())
        .unwrap();
    run_until(&mut h, "overlay death", |_| {
        overlay
            .lock()
            .model
            .deaths
            .iter()
            .any(|d| d.ends_with("Killed by Outlaw-Joe"))
    });
    assert_eq!(overlay.lock().model.player.as_deref(), Some("TestPilot"));

    // The local web server answers from the same core.
    let (status, body) = http_get(&url, "/services/star-citizen");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("StarCitizen"));

    // A pref change is saved to the data folder.
    h.state_mut()
        .prefs_mut()
        .set("homeLogScope", serde_json::json!("all"));
    h.run();

    let t0 = Instant::now();
    rt.shutdown();
    assert!(
        t0.elapsed() < Duration::from_secs(3),
        "shutdown took {:?}",
        t0.elapsed()
    );
    let prefs = gc_app::settings::load_prefs(&data);
    assert_eq!(prefs.get("homeLogScope"), Some(&serde_json::json!("all")));
    assert!(prefs.contains_key("snapshotsDir"));
}

const FAKE_SIDECAR: &str = include_str!("../../gc-bridge/tests/support/fake_sidecar.js");

fn fake_records(dir: &std::path::Path, event: &str) -> usize {
    fs::read_to_string(dir.join("fake-record.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains(&format!("\"event\":\"{event}\"")))
        .count()
}

#[test]
fn fake_sidecar_gates_unlock_ingest_proxy_and_stop() {
    let Ok(node) = gc_bridge::locate_node(&SidecarConfig::new("unused")) else {
        eprintln!("skipping: Node.js not found");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    fs::create_dir_all(app.join("scripts")).unwrap();
    fs::write(app.join("scripts/node.js"), FAKE_SIDECAR).unwrap();
    let live_dir = tmp.path().join("LIVE");
    fs::create_dir_all(&live_dir).unwrap();
    let live = live_dir.join("Game.log");
    fs::copy(fixture("sample-missions"), &live).unwrap();
    let data = tmp.path().join("data");
    let sidecar_dir = data.join("sidecar");

    let mut sc = SidecarConfig::new(&sidecar_dir);
    sc.node = Some(node);
    sc.app_dir = Some(app);
    sc.fabric_enabled = false;
    sc.start_timeout = Duration::from_secs(20);
    sc.stop_timeout = Duration::from_millis(1500);
    sc.ingest_interval = Duration::from_millis(50);
    let settings = AppSettings::default();
    let cfg = RuntimeConfig {
        data_dir: data.clone(),
        core: CoreConfig {
            data_dir: data.join("engine"),
            log_path: Some(live.clone()),
            utc_offset_minutes: Some(0),
            ..Default::default()
        },
        tuning: Some(Tuning {
            poll_interval: Duration::from_millis(50),
            flush_interval: Duration::from_millis(50),
            scan_install_roots: false,
            ..Tuning::default()
        }),
        server: Some(ServerConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            port_fallback: false,
            ..Default::default()
        }),
        feeds: None,
        sidecar: SidecarMode::Auto(Box::new(sc)),
        settings: settings.clone(),
    };
    let (rt, started) = Runtime::start(cfg, Waker::none()).unwrap();
    assert_eq!(started.sidecar, SidecarPhase::Starting);
    assert!(!started.remote.is_offline());
    let remote = started.remote.clone();
    let host = started.host.clone();
    let url = rt.server_url().unwrap();
    let shell = Shell::new(ShellParts {
        registry: Registry::default(),
        local: started.local,
        remote: started.remote,
        prefs: Prefs::default(),
        settings,
        data_dir: data.clone(),
        events: started.events,
        host: started.host,
        sidecar: started.sidecar,
        overlay: Some(started.overlay),
    });
    let mut h = Harness::builder()
        .with_size(vec2(1000.0, 700.0))
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    run_until(&mut h, "sidecar up", |s| s.gates().sidecar_up);

    // It started with the saved history, and hears who is playing even
    // though the login line was logged before it was up.
    let first = |event: &str| {
        fs::read_to_string(sidecar_dir.join("fake-record.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .find(|v| v["event"] == event)
    };
    assert_eq!(first("start").unwrap()["history"], true);
    let start = Instant::now();
    while first("ingest").is_none() {
        assert!(
            start.elapsed() < WAIT,
            "no session context reached the sidecar"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // Offline Mode reaches the sidecar, both ways.
    assert_eq!(fake_records(&sidecar_dir, "offline"), 0);
    for (n, on) in [(1, true), (2, false)] {
        host.send(HostCmd::SetOffline(on)).unwrap();
        let start = Instant::now();
        while fake_records(&sidecar_dir, "offline") < n {
            assert!(start.elapsed() < WAIT, "offline {on} never arrived");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let ingests = fake_records(&sidecar_dir, "ingest");

    // Screens reach the sidecar through the Remote (token added).
    let mut p = remote.get("/services/star-citizen/sidecar/health");
    let health = p.wait(WAIT).cloned().unwrap().unwrap();
    assert_eq!(health["ok"], true);
    // The web server proxies the dashboard's routes to it too, but not
    // routes the dashboard does not use (review finding 4).
    let (status, body) = http_get(&url, "/settings");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"fake\""), "{body}");
    let (status, body) = http_get(&url, "/services/star-citizen/sidecar/health");
    assert_eq!(status, 404, "{body}");

    // Unlock: the key goes to the sidecar, the pubkey into the gates.
    host.send(HostCmd::Unlock {
        xprv: Zeroizing::new("xprv-test-0001".to_string()),
        account: Some(2),
        network: Some("testnet".into()),
        nickname: Some("TestPilot".into()),
    })
    .unwrap();
    run_until(&mut h, "identity", |s| s.gates().signed_in());
    let id = h.state().gates().identity.clone().unwrap();
    assert_eq!(id.pubkey, "pub-of-xprv-test-0001");
    assert_eq!(id.nickname.as_deref(), Some("TestPilot"));
    // Passport v2: the account and network reach the sidecar's unlock.
    let unlock = fs::read_to_string(sidecar_dir.join("fake-record.jsonl"))
        .unwrap()
        .lines()
        .find(|l| l.contains("\"event\":\"unlock\""))
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .unwrap();
    assert_eq!(unlock["account"], 2);
    assert_eq!(unlock["network"], "testnet");

    // Live lines are forwarded to the sidecar.
    let extra = fs::read_to_string(fixture("sample-combat")).unwrap();
    OpenOptions::new()
        .append(true)
        .open(&live)
        .unwrap()
        .write_all(extra.as_bytes())
        .unwrap();
    run_until(&mut h, "live event", |s| s.live_seen() > 0);
    let start = Instant::now();
    while fake_records(&sidecar_dir, "ingest") <= ingests {
        assert!(start.elapsed() < WAIT, "no ingest reached the sidecar");
        std::thread::sleep(Duration::from_millis(50));
    }

    host.send(HostCmd::Lock).unwrap();
    run_until(&mut h, "locked", |s| !s.gates().signed_in());

    let t0 = Instant::now();
    rt.shutdown();
    assert!(
        t0.elapsed() < Duration::from_secs(3),
        "shutdown took {:?}",
        t0.elapsed()
    );
    assert_eq!(fake_records(&sidecar_dir, "shutdown"), 1);
}

#[test]
fn unlock_without_a_sidecar_fails_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let cfg = RuntimeConfig {
        data_dir: data.clone(),
        core: CoreConfig {
            data_dir: data.join("engine"),
            log_path: Some(tmp.path().join("missing").join("Game.log")),
            ..Default::default()
        },
        tuning: Some(Tuning {
            scan_install_roots: false,
            ..Tuning::default()
        }),
        server: None,
        feeds: None,
        sidecar: SidecarMode::Disabled("off".into()),
        settings: AppSettings::default(),
    };
    let (rt, started) = Runtime::start(cfg, Waker::none()).unwrap();
    started
        .host
        .send(HostCmd::Unlock {
            xprv: Zeroizing::new("xprv-test-0002".to_string()),
            account: None,
            network: None,
            nickname: None,
        })
        .unwrap();
    let start = Instant::now();
    loop {
        match started.events.recv_timeout(WAIT) {
            Ok(gc_app::AppEvent::UnlockFailed(_)) => break,
            Ok(_) => {}
            Err(e) => panic!("no unlock answer: {e}"),
        }
        assert!(start.elapsed() < WAIT);
    }
    rt.shutdown();
}

#[test]
fn install_without_a_ready_update_does_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let cfg = RuntimeConfig {
        data_dir: data.clone(),
        core: CoreConfig {
            data_dir: data.join("engine"),
            log_path: Some(tmp.path().join("missing").join("Game.log")),
            ..Default::default()
        },
        tuning: Some(Tuning {
            scan_install_roots: false,
            ..Tuning::default()
        }),
        server: None,
        feeds: None,
        sidecar: SidecarMode::Disabled("off".into()),
        settings: AppSettings::default(),
    };
    let (rt, started) = Runtime::start(cfg, Waker::none()).unwrap();
    started.host.send(HostCmd::InstallUpdate).unwrap();
    let start = Instant::now();
    loop {
        match started.events.recv_timeout(WAIT) {
            Ok(gc_app::AppEvent::Update(gc_update::Status::Failed(m))) => {
                assert!(m.contains("no update is ready"), "{m}");
                break;
            }
            Ok(gc_app::AppEvent::UpdateInstalling) => panic!("nothing was ready"),
            Ok(_) => {}
            Err(e) => panic!("no install answer: {e}"),
        }
        assert!(start.elapsed() < WAIT);
    }
    assert_eq!(rt.take_pending_install(), None);
    // Updates are off by default: the updater never touched the network
    // or the data folder.
    assert!(!data.join(gc_update::UPDATES_DIR).exists());
    rt.shutdown();
}

/// Panics on its first batch, like a module bug on an odd log line.
struct Boom;

impl gc_core::LineObserver for Boom {
    fn name(&self) -> &str {
        "boom"
    }
    fn on_lines(&mut self, _b: &gc_core::ObservedBatch<'_>) {
        panic!("boom: unexpected line");
    }
}

#[test]
fn a_module_that_panics_is_reported_to_the_window() {
    let tmp = tempfile::tempdir().unwrap();
    let live_dir = tmp.path().join("StarCitizen").join("LIVE");
    fs::create_dir_all(live_dir.join("logbackups")).unwrap();
    let live = live_dir.join("Game.log");
    fs::copy(fixture("sample-missions"), &live).unwrap();
    let data = tmp.path().join("data");
    let mut observers = gc_core::Observers::default();
    observers.add(Boom);
    let cfg = RuntimeConfig {
        data_dir: data.clone(),
        core: CoreConfig {
            data_dir: data.join("engine"),
            log_path: Some(live),
            utc_offset_minutes: Some(0),
            backfill: false,
            observers,
            ..Default::default()
        },
        tuning: Some(Tuning {
            poll_interval: Duration::from_millis(50),
            flush_interval: Duration::from_millis(50),
            scan_install_roots: false,
            ..Tuning::default()
        }),
        server: None,
        feeds: None,
        sidecar: SidecarMode::Disabled("off".into()),
        settings: AppSettings::default(),
    };
    let (rt, started) = Runtime::start(cfg, Waker::none()).unwrap();
    let start = Instant::now();
    let text = loop {
        let left = WAIT.saturating_sub(start.elapsed());
        match started.events.recv_timeout(left) {
            Ok(gc_app::AppEvent::Toast(t)) => break t.text,
            Ok(_) => {}
            Err(e) => panic!("no report of the switched-off module: {e}"),
        }
    };
    assert!(text.contains("boom"), "{text}");
    assert!(text.contains("switched off"), "{text}");
    rt.shutdown();
}

/// Review finding 12: the saved request reaches the core at the next
/// start, and the outcome comes back to the window.
#[test]
fn an_asked_electron_import_reaches_the_core_and_its_outcome_the_window() {
    let tmp = tempfile::tempdir().unwrap();
    let stores = tmp
        .path()
        .join("electron")
        .join("stores")
        .join("gooncitizen");
    fs::create_dir_all(&stores).unwrap();
    fs::write(stores.join("history.json"), "{}").unwrap();
    let data = tmp.path().join("data");

    let plain = RuntimeConfig::for_app(&data, &AppSettings::default());
    assert_eq!(plain.core.electron_history, None, "never without the yes");
    let asked = AppSettings {
        electron_import: Some(stores.to_string_lossy().into_owned()),
        ..AppSettings::default()
    };
    let done = AppSettings {
        electron_imported: true,
        ..asked.clone()
    };
    assert_eq!(
        RuntimeConfig::for_app(&data, &done).core.electron_history,
        None,
        "once"
    );
    let mut cfg = RuntimeConfig::for_app(&data, &asked);
    assert_eq!(cfg.core.electron_history.as_deref(), Some(stores.as_path()));
    cfg.core.log_path = Some(tmp.path().join("no-such").join("Game.log"));
    cfg.core.backfill = false;
    cfg.core.corpus_dirs.clear();
    cfg.tuning = Some(Tuning {
        scan_install_roots: false,
        ..Tuning::default()
    });
    cfg.server = None;
    cfg.feeds = None;
    cfg.sidecar = SidecarMode::Disabled("off".into());
    let (rt, started) = Runtime::start(cfg, Waker::none()).unwrap();
    let start = Instant::now();
    let got = loop {
        let left = WAIT.saturating_sub(start.elapsed());
        match started.events.recv_timeout(left) {
            Ok(gc_app::AppEvent::ElectronImport(r)) => break r,
            Ok(_) => {}
            Err(e) => panic!("no import outcome: {e}"),
        }
    };
    assert_eq!(got, gc_core::ElectronImport::Imported { rows: 0 });
    rt.shutdown();
}

#[test]
fn the_electron_history_is_found_under_its_stores_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("GoonCitizen");
    let b = tmp.path().join("@rsi").join("star-citizen");
    let dirs = [a.clone(), b.clone()];
    assert_eq!(gc_app::settings::electron_history_in(&dirs), None);
    let stores = b.join("stores").join("gooncitizen");
    fs::create_dir_all(&stores).unwrap();
    assert_eq!(
        gc_app::settings::electron_history_in(&dirs),
        None,
        "a folder without history.json is not offered"
    );
    fs::write(stores.join("history.json"), "{}").unwrap();
    assert_eq!(gc_app::settings::electron_history_in(&dirs), Some(stores));
}

/// eframe 0.37 made copy and paste an opt-in `clipboard` feature. We build eframe without its
/// default features, so the app would silently lose copy and paste (copy invitation, copy
/// address, pasting a log path) unless the manifest asks for it.
#[test]
fn eframe_is_built_with_the_clipboard() {
    let manifest =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let eframe = manifest
        .lines()
        .find(|l| l.trim_start().starts_with("eframe ="))
        .expect("gc-app depends on eframe");
    assert!(
        eframe.contains("\"clipboard\""),
        "eframe needs the clipboard feature: {eframe}"
    );
}
