//! Headless screen tests (egui_kittest) for the Deaths and Shards tabs.
//! Data: the scrubbed golden death fixture; shard lines with TEST-NET
//! addresses and placeholder ids.

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_core::{LineObserver, ObservedBatch};
use gc_insights::deaths::store::Query;
use gc_insights::deaths::DeathsObserver;
use gc_insights::shards::ShardsObserver;
use gc_insights::{DeathsScreen, Installed, ShardsScreen};
use gc_model::{LogRole, ParsedLine};
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Action, PickKind, Remote, Screen, ShellEvent};
use std::path::PathBuf;
use std::sync::Arc;

struct St<S> {
    screen: S,
    env: TestEnv,
    themed: bool,
}

fn harness<S: Screen + 'static>(screen: S) -> Harness<'static, St<S>> {
    let env = TestEnv::new(FakeLocal::new(), Remote::offline());
    let mut h = Harness::builder()
        .with_size(vec2(1200.0, 1200.0))
        .build_ui_state(
            |ui, s: &mut St<S>| {
                if !s.themed {
                    // Fonts load on the next frame.
                    gc_ui_kit::theme::apply(ui.ctx());
                    s.themed = true;
                    return;
                }
                let mut cx = s.env.cx();
                s.screen.show(ui, &mut cx);
            },
            St {
                screen,
                env,
                themed: false,
            },
        );
    h.run();
    h
}

fn parsed(text: &str) -> Vec<ParsedLine> {
    text.lines().filter_map(gc_parse::parse_line).collect()
}

fn feed(obs: &mut dyn LineObserver, lines: &[ParsedLine]) {
    obs.on_lines(&ObservedBatch {
        source: "/logs/Game.log",
        role: LogRole::Live,
        live: true,
        lines,
        replay: false,
        end_of_file: false,
    });
}

fn with_one_death(tmp: &std::path::Path) -> Installed {
    let i = gc_insights::open(tmp);
    let text = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../golden/fixtures/death-fatal-collision-pilot.log"),
    )
    .unwrap();
    feed(
        &mut DeathsObserver::new(Arc::clone(&i.deaths)),
        &parsed(&text),
    );
    i
}

fn replays<S>(h: &Harness<'static, St<S>>, name: &str) -> usize {
    h.state()
        .env
        .actions
        .iter()
        .filter(|a| matches!(a, Action::Replay(n) if n == name))
        .count()
}

fn folder_pick<S>(h: &Harness<'static, St<S>>) -> u64 {
    h.state()
        .env
        .actions
        .iter()
        .rev()
        .find_map(|a| match a {
            Action::Pick {
                id,
                kind: PickKind::Folder,
            } => Some(*id),
            _ => None,
        })
        .expect("a folder pick")
}

#[test]
fn deaths_empty_store_asks_one_rescan_and_shows_the_empty_state() {
    let tmp = tempfile::tempdir().unwrap();
    let i = gc_insights::open(tmp.path());
    let mut h = harness(DeathsScreen::new(i.deaths));
    h.get_by_label("No deaths");
    assert_eq!(
        replays(&h, "deaths"),
        1,
        "a fresh store reads the saved logs once"
    );
    h.run();
    assert_eq!(replays(&h, "deaths"), 1, "only once");
    h.get_by_label("Rescan logs").click();
    h.run();
    assert_eq!(replays(&h, "deaths"), 2);
    h.get_by_label("Rescan started.");
}

#[test]
fn deaths_list_opens_detail_exports_and_removes() {
    let tmp = tempfile::tempdir().unwrap();
    let i = with_one_death(tmp.path());
    let (summary, at, confirmed) = {
        let sh = i.deaths.lock().unwrap();
        let row = sh.store.list(&Query::default()).1[0].clone();
        (row.summary, row.at, row.confirmed_at)
    };
    let shared = Arc::clone(&i.deaths);
    let mut h = harness(DeathsScreen::new(i.deaths));
    h.get_by_label("All (1)");
    // Times show in this machine's local time; the store keeps UTC.
    let offset = gc_core::local_utc_offset_minutes();
    let shown = gc_insights::time::local_text(at.as_deref(), offset);
    assert!(
        at.as_deref().is_some_and(|a| a.ends_with('Z')),
        "stored UTC"
    );
    h.get_by_label(&shown);
    h.get_by_label(&summary).click();
    h.run();
    h.get_by_label(&gc_insights::time::local_text(confirmed.as_deref(), offset));
    h.get_by_label("Timeline (local time)");
    h.get_by_label("Export Markdown").click();
    h.run();
    let id = folder_pick(&h);
    let out = tempfile::tempdir().unwrap();
    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id,
        paths: vec![out.path().to_string_lossy().to_string()],
    });
    h.run();
    let files: Vec<_> = std::fs::read_dir(out.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(files.len(), 1);
    assert!(files[0].starts_with("death-report-") && files[0].ends_with(".md"));
    let md = std::fs::read_to_string(out.path().join(&files[0])).unwrap();
    assert!(md.contains(&summary));
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Toast(_))));

    h.get_by_label("Remove").click();
    h.run();
    assert_eq!(shared.lock().unwrap().store.list(&Query::default()).0, 0);
    h.get_by_label("No deaths");
}

const SHARD_LINES: &str = "\
<2026-09-28T06:35:10.000Z> BackupNameAttachment=\" Build(12660092) 27 Sep 26 (16 21 45)\"  -- used by backup system
<2026-09-28T06:35:38.985Z> [Notice] <Join PU> address[203.0.113.10] port[64348] shard[pub_use1b_12660092_010] locationId[-5551234] [Team_GameServices][GIM][Matchmaking]
<2026-09-28T06:35:39.008Z> [Notice] <ContextEstablisher Model Change State> The Model is changing state. ViewName=\"Replicant 203.0.113.10:64348\" connection={3, 0} [Team_Network][Network][Replication]
";

#[test]
fn shards_toggle_rescan_and_csv_export() {
    if std::env::var("SC_SHARD_CAPTURE").is_ok() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let i = gc_insights::open(tmp.path());
    let shared = Arc::clone(&i.shards);
    let screen = ShardsScreen::new(Arc::clone(&i.shards));
    let mut gates = gc_screen::Gates::default();
    assert!(
        !screen.visible(&gates),
        "hidden while off and not in Advanced mode"
    );
    gates.advanced = true;
    assert!(screen.visible(&gates));

    let mut h = harness(screen);
    h.get_by_label("Capture is off");
    h.get_by_label("Capture shard data from Game.log").click();
    h.run();
    assert!(shared.lock().unwrap().enabled);

    feed(
        &mut ShardsObserver::new(Arc::clone(&i.shards)),
        &parsed(SHARD_LINES),
    );
    h.run();
    h.get_by_label("pub_use1b_12660092_010");

    h.get_by_label("Rescan logs").click();
    h.run();
    assert_eq!(replays(&h, "shards"), 1);

    h.get_by_label("Export CSV\u{2026}").click();
    h.run();
    let id = folder_pick(&h);
    let out = tempfile::tempdir().unwrap();
    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id,
        paths: vec![out.path().to_string_lossy().to_string()],
    });
    h.run();
    let entry = std::fs::read_dir(out.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let name = entry.file_name().to_string_lossy().to_string();
    assert!(
        name.starts_with("shard-capture-") && name.ends_with(".csv"),
        "{name}"
    );
    let csv = std::fs::read_to_string(entry.path()).unwrap();
    assert!(csv.starts_with("kind,at,shardId"));
    assert_eq!(csv.trim().lines().count(), 2, "header and one join");
}
