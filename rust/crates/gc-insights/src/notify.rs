//! Wakes the UI when an observer changed data (screens idle at zero CPU).

/// The egui context of the window showing a screen, set on its first draw.
#[derive(Default, Clone)]
pub struct Repaint(Option<egui::Context>);

impl Repaint {
    pub fn set(&mut self, ctx: &egui::Context) {
        if self.0.is_none() {
            self.0 = Some(ctx.clone());
        }
    }
    pub fn poke(&self) {
        if let Some(c) = &self.0 {
            c.request_repaint();
        }
    }
}

impl std::fmt::Debug for Repaint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Repaint({})", self.0.is_some())
    }
}

/// The file name of a cursor key (never the full path: paths can carry
/// the user's home folder).
pub fn basename(source: &str) -> Option<String> {
    std::path::Path::new(source)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| source.rsplit(['/', '\\']).next().map(str::to_string))
        .filter(|s| !s.is_empty())
}
