//! The Library tab (`Library.js`): a grid of periodic screen snapshots from
//! the folder in Prefs `snapshotsDir`, newest first, grouped by day.
//!
//! The index is read with `gc_capture::SnapshotStore` on a worker thread;
//! thumbnails are decoded on one more worker, only for cells on screen.
//! Hidden behind the `library` feature flag.

use crate::bg::Slot;
use crate::widgets::{fmt_bytes, sub};
use gc_capture::{SnapshotEntry, SnapshotStore, StoreStats};
use gc_screen::{Action, Cx, Gates, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, secondary_button, ButtonKind};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

pub const SNAPSHOTS_DIR_KEY: &str = "snapshotsDir";
const LIST_LIMIT: usize = 500;
const THUMB_W: u32 = 240;
const FULL_W: u32 = 1280;
const THUMB_CAP: usize = 240;
/// How long after asking the shell to delete the grid is read again.
const DELETE_RELOAD: Duration = Duration::from_secs(1);
/// How many times the grid is re-read waiting for it to empty.
const DELETE_CHECKS: u8 = 5;

type Listing = Result<(Vec<SnapshotEntry>, StoreStats), String>;

/// Read the index (worker thread). A folder that does not exist yet is an
/// empty library; it is not created here.
pub fn load_list(dir: &str) -> Listing {
    let p = PathBuf::from(dir);
    if !p.is_dir() {
        return Ok((Vec::new(), StoreStats { count: 0, bytes: 0 }));
    }
    let s = SnapshotStore::open(&p, 0).map_err(|e| e.to_string())?;
    Ok((s.list(LIST_LIMIT, None), s.stats()))
}

struct Req {
    key: String,
    path: PathBuf,
    max_w: u32,
}

type Decoded = (String, Option<egui::ColorImage>);

fn decode(path: &std::path::Path, max_w: u32) -> Option<egui::ColorImage> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).ok()?;
    let img = if img.width() > max_w {
        img.thumbnail(max_w, max_w * 4)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

enum Thumb {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

/// One decoder thread, started on first use; it ends with the screen.
struct Decoder {
    tx: Sender<Req>,
    rx: Receiver<Decoded>,
}

impl Decoder {
    fn start(ctx: &egui::Context) -> Option<Decoder> {
        let (tx, jobs) = mpsc::channel::<Req>();
        let (done, rx) = mpsc::channel::<Decoded>();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("gc-screen-thumbs".into())
            .spawn(move || {
                while let Ok(r) = jobs.recv() {
                    let img = decode(&r.path, r.max_w);
                    if done.send((r.key, img)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some(Decoder { tx, rx })
    }
}

pub struct LibraryScreen {
    list_job: Slot<Listing>,
    list: Option<Listing>,
    dir: Option<String>,
    last_frame: Option<Instant>,
    reload: bool,
    reload_at: Option<Instant>,
    decoder: Option<Decoder>,
    thumbs: HashMap<String, (Thumb, u64)>,
    frame_no: u64,
    confirm_delete: bool,
    /// Re-reads left while waiting for the shell's delete to show (0: none).
    delete_checks: u8,
    status: Option<String>,
    viewing: Option<String>,
}

impl Default for LibraryScreen {
    fn default() -> Self {
        LibraryScreen {
            list_job: Slot::default(),
            list: None,
            dir: None,
            last_frame: None,
            reload: true,
            reload_at: None,
            decoder: None,
            thumbs: HashMap::new(),
            frame_no: 0,
            confirm_delete: false,
            delete_checks: 0,
            status: None,
            viewing: None,
        }
    }
}

impl LibraryScreen {
    pub fn new() -> Self {
        Self::default()
    }

    fn entries(&self) -> &[SnapshotEntry] {
        match &self.list {
            Some(Ok((e, _))) => e,
            _ => &[],
        }
    }

    /// Texture for `key`, asking the decoder for it when missing.
    fn texture(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        path: PathBuf,
        max_w: u32,
    ) -> Option<egui::TextureHandle> {
        let frame = self.frame_no;
        if let Some((t, seen)) = self.thumbs.get_mut(key) {
            *seen = frame;
            return match t {
                Thumb::Ready(h) => Some(h.clone()),
                _ => None,
            };
        }
        if self.decoder.is_none() {
            self.decoder = Decoder::start(ctx);
        }
        if let Some(d) = &self.decoder {
            let _ = d.tx.send(Req {
                key: key.to_string(),
                path,
                max_w,
            });
            self.thumbs.insert(key.to_string(), (Thumb::Loading, frame));
        }
        None
    }

    fn collect_thumbs(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.decoder else { return };
        while let Ok((key, img)) = d.rx.try_recv() {
            let t = match img {
                Some(img) => Thumb::Ready(ctx.load_texture(
                    format!("gc-lib-{key}"),
                    img,
                    egui::TextureOptions::LINEAR,
                )),
                None => Thumb::Failed,
            };
            let frame = self.frame_no;
            self.thumbs.insert(key, (t, frame));
        }
        if self.thumbs.len() > THUMB_CAP {
            // Drop textures not drawn in the last few frames.
            let keep_after = self.frame_no.saturating_sub(2);
            self.thumbs
                .retain(|_, (t, seen)| *seen >= keep_after || matches!(t, Thumb::Loading));
        }
    }

    fn viewer(&mut self, ui: &mut egui::Ui, dir: &str) {
        let Some(id) = self.viewing.clone() else {
            return;
        };
        let entries = self.entries().to_vec();
        let Some(pos) = entries.iter().position(|e| e.id == id) else {
            self.viewing = None;
            return;
        };
        let e = &entries[pos];
        let ctx = ui.ctx().clone();
        let tex = self.texture(
            &ctx,
            &format!("full:{}", e.id),
            PathBuf::from(dir).join(&e.file),
            FULL_W,
        );
        gc_ui_kit::widgets::panel(ui, "Snapshot", |ui| {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(pos > 0, |ui| secondary_button(ui, "\u{2190} newer"))
                    .inner
                    .clicked()
                {
                    self.viewing = Some(entries[pos - 1].id.clone());
                }
                if secondary_button(ui, "Close").clicked() {
                    self.viewing = None;
                }
                if ui
                    .add_enabled_ui(pos + 1 < entries.len(), |ui| {
                        secondary_button(ui, "older \u{2192}")
                    })
                    .inner
                    .clicked()
                {
                    self.viewing = Some(entries[pos + 1].id.clone());
                }
                sub(
                    ui,
                    format!(
                        "{} \u{b7} {}\u{d7}{} \u{b7} {}",
                        e.ts.replace('T', " ").chars().take(19).collect::<String>(),
                        e.width,
                        e.height,
                        fmt_bytes(e.bytes)
                    ),
                );
            });
            match tex {
                Some(t) => {
                    let w = ui.available_width().min(t.resolution_vec2().x);
                    let h = w * t.resolution_vec2().y / t.resolution_vec2().x.max(1.0);
                    ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(w, h)));
                }
                None => {
                    sub(ui, "loading image\u{2026}");
                }
            }
        });
        ui.add_space(8.0);
    }
}

impl Screen for LibraryScreen {
    fn id(&self) -> &str {
        "library"
    }
    fn title(&self) -> &str {
        "Library"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }
    fn visible(&self, gates: &Gates) -> bool {
        gates.feature("library")
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        let ctx = ui.ctx().clone();
        self.frame_no += 1;
        // Coming back to the tab after a while counts as a refresh.
        if self
            .last_frame
            .is_some_and(|t| cx.now.duration_since(t) > Duration::from_secs(1))
        {
            self.reload = true;
        }
        self.last_frame = Some(cx.now);
        let dir = cx.prefs.str(SNAPSHOTS_DIR_KEY).map(str::to_string);
        if dir != self.dir {
            self.dir = dir.clone();
            self.list = None;
            self.thumbs.clear();
            self.reload = true;
        }
        if let Some(r) = self.list_job.poll() {
            if self.delete_checks > 0 {
                self.delete_checks -= 1;
                let emptied = matches!(&r, Ok((e, _)) if e.is_empty());
                if emptied {
                    self.delete_checks = 0;
                    self.status = Some("Deleted all snapshots".into());
                } else if self.delete_checks > 0 {
                    self.reload_at = Some(cx.now + DELETE_RELOAD);
                    ctx.request_repaint_after(DELETE_RELOAD);
                } else {
                    self.status = None;
                }
            }
            self.list = Some(r);
        }
        if self.reload_at.is_some_and(|t| cx.now >= t) {
            self.reload_at = None;
            self.reload = true;
        }
        self.collect_thumbs(&ctx);

        ui.horizontal_wrapped(|ui| {
            ui.heading("Library");
            match &self.list {
                Some(Ok((_, st))) => sub(
                    ui,
                    format!(
                        "{} snapshot{} \u{b7} {}",
                        st.count,
                        if st.count == 1 { "" } else { "s" },
                        fmt_bytes(st.bytes)
                    ),
                ),
                _ => sub(ui, "snapshots \u{2014}"),
            };
            if secondary_button(ui, "Snap now").clicked() {
                cx.actions.push(Action::Snapshot);
                self.reload_at = Some(cx.now + Duration::from_secs(2));
                ctx.request_repaint_after(Duration::from_secs(2));
            }
            if secondary_button(ui, "Refresh").clicked() {
                self.reload = true;
            }
            let any = !self.entries().is_empty();
            if ui
                .add_enabled_ui(any, |ui| {
                    gc_ui_kit::widgets::button(ui, "Delete all", ButtonKind::Ghost)
                })
                .inner
                .clicked()
            {
                self.confirm_delete = true;
            }
        });
        if let Some(s) = &self.status {
            sub(ui, s);
        }

        let Some(dir) = dir else {
            empty_state(
                ui,
                "No snapshot folder",
                "Set the snapshots folder in Settings \u{2014} the desktop app captures a reduced-size screenshot every few seconds while you play.",
                None,
            );
            return;
        };
        if self.reload && !self.list_job.busy() {
            self.reload = false;
            let d = dir.clone();
            self.list_job.start(&ctx, "library", move || load_list(&d));
        }

        if self.confirm_delete {
            let n = self.entries().len();
            gc_ui_kit::widgets::panel(ui, "Delete all snapshots?", |ui| {
                ui.label(format!(
                    "Delete all {n} snapshot{}? This cannot be undone.",
                    if n == 1 { "" } else { "s" }
                ));
                ui.horizontal(|ui| {
                    if gc_ui_kit::widgets::button(ui, "Yes, delete all", ButtonKind::Primary)
                        .clicked()
                    {
                        // The shell owns the snapshot store (the running
                        // snapshotter writes the same index), so it deletes;
                        // its toast reports the count. Re-read shortly after.
                        self.confirm_delete = false;
                        cx.actions.push(Action::DeleteSnapshots);
                        self.status = Some("Deleting snapshots\u{2026}".into());
                        self.thumbs.clear();
                        self.viewing = None;
                        self.delete_checks = DELETE_CHECKS;
                        self.reload_at = Some(cx.now + DELETE_RELOAD);
                        ctx.request_repaint_after(DELETE_RELOAD);
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        self.confirm_delete = false;
                    }
                });
            });
            ui.add_space(8.0);
        }

        self.viewer(ui, &dir);

        match &self.list {
            None => {
                sub(ui, "loading snapshots\u{2026}");
                return;
            }
            Some(Err(e)) => {
                ui.colored_label(theme::hostile(), format!("Could not load snapshots: {e}"));
                return;
            }
            Some(Ok((e, _))) if e.is_empty() => {
                empty_state(
                    ui,
                    "No snapshots yet",
                    "Enable periodic snapshots in Settings, or press Snap now.",
                    None,
                );
                return;
            }
            _ => {}
        }

        // Group by day, newest first (the list already is).
        let entries = self.entries().to_vec();
        let mut groups: Vec<(String, Vec<&SnapshotEntry>)> = Vec::new();
        for e in &entries {
            let day = e.ts.get(0..10).unwrap_or("unknown").to_string();
            match groups.last_mut() {
                Some((d, v)) if *d == day => v.push(e),
                _ => groups.push((day, vec![e])),
            }
        }
        let mut open: Option<String> = None;
        egui::ScrollArea::vertical()
            .id_salt("library-grid")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (day, snaps) in &groups {
                    ui.label(
                        egui::RichText::new(format!(
                            "{day} \u{2014} {} snapshot{}",
                            snaps.len(),
                            if snaps.len() == 1 { "" } else { "s" }
                        ))
                        .strong(),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for e in snaps {
                            let size = egui::vec2(200.0, 132.0);
                            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                            let label = format!("Snapshot {}", e.ts);
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, &label)
                            });
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            let img_rect = egui::Rect::from_min_size(
                                rect.min,
                                egui::vec2(size.x, size.y - 20.0),
                            );
                            let tex = self.texture(
                                &ctx,
                                &e.id,
                                PathBuf::from(&dir).join(&e.file),
                                THUMB_W,
                            );
                            let p = ui.painter();
                            p.rect_filled(rect, theme::radius(), theme::sunken());
                            match tex {
                                Some(t) => {
                                    let ts = t.resolution_vec2();
                                    let scale = (img_rect.width() / ts.x)
                                        .min(img_rect.height() / ts.y.max(1.0));
                                    let r =
                                        egui::Rect::from_center_size(img_rect.center(), ts * scale);
                                    p.image(
                                        t.id(),
                                        r,
                                        egui::Rect::from_min_max(
                                            egui::pos2(0.0, 0.0),
                                            egui::pos2(1.0, 1.0),
                                        ),
                                        egui::Color32::WHITE,
                                    );
                                }
                                None => {
                                    p.text(
                                        img_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "\u{2026}",
                                        egui::FontId::proportional(14.0),
                                        theme::faint(),
                                    );
                                }
                            }
                            let time = e.ts.get(11..19).unwrap_or("");
                            p.text(
                                egui::pos2(rect.left() + 6.0, rect.bottom() - 10.0),
                                egui::Align2::LEFT_CENTER,
                                time,
                                egui::FontId::monospace(11.0),
                                theme::muted(),
                            );
                            if resp.hovered() {
                                p.rect_stroke(
                                    rect,
                                    theme::radius(),
                                    egui::Stroke::new(1.0, theme::line_strong()),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                open = Some(e.id.clone());
                            }
                        }
                    });
                    ui.add_space(10.0);
                }
            });
        if let Some(id) = open {
            self.viewing = Some(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_folder_is_empty_and_not_created() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("snaps");
        let (e, st) = load_list(&p.to_string_lossy()).unwrap();
        assert!(e.is_empty() && st.count == 0);
        assert!(!p.exists());
    }

    #[test]
    fn decodes_a_jpeg_thumbnail() {
        let frame = gc_capture::Frame {
            width: 640,
            height: 360,
            rgb: vec![90; 640 * 360 * 3],
        };
        let jpeg = gc_capture::encode_jpeg(&frame, 60).unwrap();
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.jpg");
        std::fs::write(&f, jpeg).unwrap();
        let img = decode(&f, THUMB_W).unwrap();
        assert_eq!(img.resolution()[0], THUMB_W as usize);
        assert!(decode(&d.path().join("missing.jpg"), THUMB_W).is_none());
    }
}
