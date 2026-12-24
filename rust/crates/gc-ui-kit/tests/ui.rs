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
        source: egui::MouseWheelSource::Wheel,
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
    assert_eq!(theme::bg(), egui::Color32::from_rgb(0x12, 0x13, 0x16));
    assert_eq!(theme::panel(), egui::Color32::from_rgb(0x10, 0x10, 0x14));
    assert_eq!(theme::controls(), egui::Color32::from_rgb(0x1e, 0x1f, 0x22));
    assert_eq!(theme::accent(), egui::Color32::from_rgb(0x2d, 0x81, 0xff));
    assert_eq!(theme::CONTROL_H, 34.0);
    assert_eq!(theme::radius(), egui::CornerRadius::same(3));
    assert_eq!(theme::line().a(), 38);
    assert!(theme::overlay_bg().a() < 255 && theme::overlay_bg().a() > 0);
}

#[test]
fn apply_and_overlay_variant_install_visuals() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).visuals.panel_fill,
        theme::bg()
    );
    theme::apply_overlay(&ctx);
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).visuals.window_fill,
        theme::overlay_bg()
    );
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).visuals.panel_fill,
        egui::Color32::TRANSPARENT
    );
}

// ----- Keyboard and screen readers (review finding 17, item 6) -----

/// Controls (anything that takes a click or keyboard focus) a screen
/// reader would announce with no name, or only with a symbol such as "+".
fn unnamed_controls(h: &Harness<'static, GalleryState>) -> Vec<String> {
    use egui::accesskit::{Action, Role};
    use egui_kittest::kittest::{by, NodeT};
    h.query_all(by().predicate(|n| {
        let d = n.data();
        let control = d.supports_action(Action::Click) || d.supports_action(Action::Focus);
        let skip = matches!(
            n.role(),
            // Static text (selectable, so it takes clicks) is not a control.
            Role::ScrollBar | Role::Window | Role::Pane | Role::Splitter | Role::Label
        );
        let named = |s: &str| s.chars().any(char::is_alphanumeric);
        let has_name = n.label().is_some_and(|l| named(&l)) || n.placeholder().is_some_and(named);
        control && !skip && !has_name && !n.is_hidden()
    }))
    .map(|n| format!("{:?} at {:?}", n.accesskit_node().role(), n.rect()))
    .collect()
}

/// Whether the frame painted the kit's focus ring around `r`.
fn focus_ring_around(h: &Harness<'static, GalleryState>, r: egui::Rect) -> bool {
    h.output().shapes.iter().any(|c| match &c.shape {
        egui::Shape::Rect(s) => {
            s.stroke.color == theme::accent_ink()
                && s.stroke.width >= 1.5
                && s.rect.expand(4.0).contains_rect(r)
                && r.expand(4.0).contains_rect(s.rect)
        }
        _ => false,
    })
}

#[test]
fn every_gallery_control_has_a_name() {
    let mut h = harness(30);
    assert_eq!(unnamed_controls(&h), Vec::<String>::new(), "overview");
    goto(&mut h, "Table");
    assert_eq!(unnamed_controls(&h), Vec::<String>::new(), "table");
}

#[test]
fn tabs_take_keyboard_focus_and_show_it() {
    let mut h = harness(10);
    h.get_by_label("Table").focus();
    h.run();
    let tab = h.get_by_label("Table");
    assert!(tab.is_focused());
    let r = tab.rect();
    assert!(focus_ring_around(&h, r), "no focus ring on the focused tab");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().page, Page::Table);
}

#[test]
fn table_rows_have_a_name_and_show_keyboard_focus() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::by;
    let mut h = harness(30);
    goto(&mut h, "Table");
    let target = h.state().contacts[3].handle.clone();
    let prefix = format!("{target}, ");
    let row = |h: &Harness<'static, GalleryState>| {
        let p = prefix.clone();
        let mut rows: Vec<_> = h
            .query_all(
                by().role(Role::Button)
                    .predicate(move |n| n.label().is_some_and(|l| l.starts_with(&p))),
            )
            .map(|n| (n.rect(), n.is_focused()))
            .collect();
        assert_eq!(rows.len(), 1, "one row named after its cells");
        rows.remove(0)
    };
    // Focus it the way a screen reader or Tab would, then press Enter.
    h.query_all(by().role(Role::Button).predicate({
        let p = prefix.clone();
        move |n| n.label().is_some_and(|l| l.starts_with(&p))
    }))
    .next()
    .unwrap()
    .focus();
    h.run();
    let (r, focused) = row(&h);
    assert!(focused);
    assert!(focus_ring_around(&h, r), "no focus ring on the focused row");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().table.selected, Some(3));
}

/// egui 0.37 gave text fields the button padding and the full control height (34 px here).
/// The theme keeps the compact fields the app was designed with: text height plus 2 px above
/// and below, 4 px at the sides, in the app and in the overlay.
#[test]
fn single_line_text_fields_keep_their_compact_size() {
    for variant in [theme::Variant::App, theme::Variant::Overlay] {
        let mut h = Harness::builder()
            .with_size(vec2(400.0, 200.0))
            .build_ui_state(
                move |ui, s: &mut (bool, String, egui::Rect, f32)| {
                    if !s.0 {
                        theme::apply_variant(ui.ctx(), variant);
                        s.0 = true;
                        return;
                    }
                    let l = ui.label("Handle");
                    let r = ui.add(egui::TextEdit::singleline(&mut s.1).desired_width(200.0));
                    s.2 = r.labelled_by(l.id).rect;
                    s.3 = ui.text_style_height(&egui::TextStyle::Body);
                },
                (false, "TestPilot".to_owned(), egui::Rect::NOTHING, 0.0),
            );
        h.run_steps(3);
        let (_, _, rect, row) = h.state().clone();
        assert!(
            (rect.height() - (row + 4.0)).abs() < 1.0,
            "{variant:?}: field is {} tall, text row {row}",
            rect.height()
        );
    }
}

/// Every profile draws every gallery page, egui's own widgets follow its colours, and switching
/// back to Clean restores the original look.
#[test]
fn every_profile_draws_the_gallery() {
    for profile in theme::Profile::ALL {
        theme::set_look(theme::Look::new(profile, theme::BRIDGE_ACCENTS[1].1));
        let mut h = harness(40);
        for page in [Page::Overview, Page::Table, Page::Log] {
            h.state_mut().page = page;
            h.run_steps(2);
        }
        let v = h.ctx.style_of(egui::Theme::Dark).visuals.clone();
        assert_eq!(v.window_fill, theme::panel(), "{profile:?}");
        assert_eq!(
            v.widgets.inactive.bg_stroke.color,
            theme::line(),
            "{profile:?}"
        );
        assert_eq!(
            v.widgets.inactive.corner_radius,
            theme::radius(),
            "{profile:?}"
        );
    }
    theme::set_look(theme::Look::default());
    assert_eq!(theme::ink(), egui::Color32::from_rgb(0xf2, 0xf1, 0xee));
}
