//! Headless widget tests driven through the accessibility tree. No GPU is needed.

use egui::{vec2, Event, Modifiers, MouseWheelUnit};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_ui_kit::gallery::{self, GalleryState, Page};
use gc_ui_kit::theme::{self, Status};
use gc_ui_kit::widgets::SortDir;

fn harness(rows: usize) -> Harness<'static, GalleryState> {
    let mut h = Harness::builder()
        .with_size(vec2(900.0, 1100.0))
        .build_ui_state(
            |ui, s: &mut GalleryState| {
                // Fonts installed by `theme::apply` take effect on the next frame, so draw nothing yet.
                if !s.themed {
                    theme::apply(ui.ctx());
                    s.themed = true;
                    return;
                }
                gallery::show(ui, s)
            },
            GalleryState::new(rows),
        );
    h.run_steps(2);
    h
}

fn goto(h: &mut Harness<'static, GalleryState>, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

#[test]
fn primary_button_click_changes_state() {
    let mut h = harness(10);
    assert_eq!(h.state().primary_clicks, 0);
    h.get_by_label("Primary").click();
    h.run();
    h.get_by_label("Primary").click();
    h.run();
    assert_eq!(h.state().primary_clicks, 2);
    h.get_by_label("Primary clicks: 2");
}

#[test]
fn tabs_switch_pages() {
    let mut h = harness(10);
    assert_eq!(h.state().page, Page::Overview);
    goto(&mut h, "Table");
    assert_eq!(h.state().page, Page::Table);
    goto(&mut h, "Log");
    assert_eq!(h.state().page, Page::Log);
    goto(&mut h, "Overview");
    assert_eq!(h.state().page, Page::Overview);
}

#[test]
fn badges_cover_every_status() {
    let h = harness(10);
    for st in Status::ALL {
        h.get_by_label(st.label());
    }
}

#[test]
fn disabled_button_does_not_fire() {
    let mut h = harness(10);
    h.get_by_label("Disabled").click();
    h.run();
    assert_eq!(h.state().primary_clicks, 0);
}

#[test]
fn form_widgets_work() {
    let mut h = harness(10);
    assert!(h.state().notify);
    h.get_by_label("Desktop notifications").click();
    h.run();
    assert!(!h.state().notify);
}

#[test]
fn empty_state_action_pushes_toast_and_toast_dismisses() {
    let mut h = harness(10);
    h.get_by_label("Choose log folder").click();
    h.run_steps(3);
    h.get_by_label("No log folder selected");
    h.get_by_label("Dismiss").click();
    h.run_steps(3);
    assert!(h.state().toasts.is_empty());
    assert!(h.query_by_label("No log folder selected").is_none());
}

#[test]
fn table_sorts_through_header_clicks() {
    let mut h = harness(200);
    goto(&mut h, "Table");
    assert_eq!(h.state().table.sort, None);
    h.get_by_label("Kills").click();
    h.run();
    assert_eq!(h.state().table.sort, Some((2, SortDir::Ascending)));
    let first = h.state().table.row_at(0);
    let min = h.state().contacts.iter().map(|c| c.kills).min().unwrap();
    assert_eq!(h.state().contacts[first].kills, min);

    h.get_by_label("Kills").click();
    h.run();
    assert_eq!(h.state().table.sort, Some((2, SortDir::Descending)));
    let first = h.state().table.row_at(0);
    let max = h.state().contacts.iter().map(|c| c.kills).max().unwrap();
    assert_eq!(h.state().contacts[first].kills, max);

    h.get_by_label("Kills").click();
    h.run();
    assert_eq!(h.state().table.sort, None);
}

#[test]
fn table_sorts_by_text_column_and_shows_first_row() {
    let mut h = harness(200);
    goto(&mut h, "Table");
    h.get_by_label("Handle").click();
    h.run();
    let mut handles: Vec<_> = h
        .state()
        .contacts
        .iter()
        .map(|c| c.handle.clone())
        .collect();
    handles.sort();
    h.get_by_label(&handles[0]);
}

#[test]
fn table_virtualizes_rows() {
    let mut h = harness(20_000);
    goto(&mut h, "Table");
    let visible = h.query_all_by_label_contains("TestPilot").count();
    assert!(
        visible > 5 && visible < 80,
        "expected only the visible rows to be laid out, got {visible}"
    );
}

#[test]
fn table_row_click_selects() {
    let mut h = harness(50);
    goto(&mut h, "Table");
    let target = h.state().contacts[2].handle.clone();
    h.get_by_label(&target).click();
    h.run();
    assert_eq!(h.state().table.selected, Some(2));
    assert_eq!(h.state().last_clicked.as_deref(), Some(target.as_str()));
}

#[test]
fn log_view_sticks_to_bottom_and_follows_new_lines() {
    let mut h = harness(10);
    goto(&mut h, "Log");
    h.run_steps(3);
    assert!(
        h.state().log_state.at_bottom,
        "starts pinned to the newest line"
    );
    h.get_by_label_contains("event 199");
    assert!(
        h.query_by_label_contains("event 0:").is_none(),
        "old lines are virtualized away"
    );

    h.get_by_label("Add 100 lines").click();
    h.run_steps(4);
    assert!(h.state().log_state.at_bottom);
    h.get_by_label_contains("event 299");
    h.get_by_label("Add line").click();
    h.run_steps(4);
    h.get_by_label_contains("event 300");
}

#[test]
fn log_view_unsticks_on_scroll_up_and_jump_returns() {
    let mut h = harness(10);
    goto(&mut h, "Log");
    h.run_steps(3);
    h.hover_at(egui::pos2(300.0, 300.0));
    h.event(Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0.0, 400.0),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    });
    h.run_steps(3);
    assert!(
        !h.state().log_state.at_bottom,
        "scrolling up releases the pin"
    );
    h.get_by_label("Add line").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("event 200").is_none() || !h.state().log_state.at_bottom);
    h.get_by_label("Jump to latest").click();
    h.run_steps(5);
    assert!(h.state().log_state.at_bottom);
}

#[test]
fn theme_tokens_match_design() {
    assert_eq!(theme::BG, egui::Color32::from_rgb(0x12, 0x13, 0x16));
    assert_eq!(theme::PANEL, egui::Color32::from_rgb(0x10, 0x10, 0x14));
    assert_eq!(theme::CONTROLS, egui::Color32::from_rgb(0x1e, 0x1f, 0x22));
    assert_eq!(theme::ACCENT, egui::Color32::from_rgb(0x2d, 0x81, 0xff));
    assert_eq!(theme::CONTROL_H, 34.0);
    assert_eq!(theme::RADIUS, egui::CornerRadius::same(3));
    assert_eq!(theme::LINE.a(), 38);
    assert!(theme::OVERLAY_BG.a() < 255 && theme::OVERLAY_BG.a() > 0);
}

#[test]
fn apply_and_overlay_variant_install_visuals() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).visuals.panel_fill,
        theme::BG
    );
    theme::apply_overlay(&ctx);
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).visuals.window_fill,
        theme::OVERLAY_BG
    );
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).visuals.panel_fill,
        egui::Color32::TRANSPARENT
    );
}
