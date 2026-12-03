//! The system tray icon (port of Electron's `createTray` in `main.js`):
//! the brand name as tooltip, a click toggles the window, a double click
//! shows it, and a menu with Show GoonCitizen, Overlay and Quit.
//!
//! Windows and macOS only (the `tray-icon` crate). On Linux it would need
//! GTK and appindicator; there [`Tray::new`] is not offered
//! ([`SUPPORTED`] is false) and closing the window quits the app.
//!
//! The icon's events arrive on the UI thread (Windows: the tray's own
//! window procedure; macOS: the main run loop). They become [`TrayCmd`]s
//! for the shell and wake the window, which runs one frame (or only
//! `logic` while hidden) to handle them. Nothing here polls.

/// Whether this platform has a tray icon.
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "macos"));

/// Tooltip, as Electron's `tray.setToolTip(BRAND_NAME)`.
pub const TOOLTIP: &str = "GoonCitizen";

/// What the tray icon or its menu asks the shell for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCmd {
    /// "Show GoonCitizen", or a double click.
    Show,
    /// A single click: hide a shown window, show a hidden one.
    Toggle,
    /// The "Overlay" check item was clicked.
    ToggleOverlay,
    /// "Quit": close for real (services and the sidecar stop as usual).
    Quit,
}

#[cfg(any(windows, target_os = "macos"))]
pub use native::Tray;

#[cfg(any(windows, target_os = "macos"))]
mod native {
    use super::{TrayCmd, TOOLTIP};
    use std::cell::Cell;
    use std::sync::mpsc::Sender;
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    const SHOW_ID: &str = "gc-tray-show";
    const OVERLAY_ID: &str = "gc-tray-overlay";
    const QUIT_ID: &str = "gc-tray-quit";

    /// Electron's tray images: `trayTemplate@2x.png` as a template image
    /// on macOS (the menu bar tints it), `tray.png` elsewhere.
    #[cfg(target_os = "macos")]
    const ICON_PNG: &[u8] = include_bytes!("../../../../assets/trayTemplate@2x.png");
    #[cfg(not(target_os = "macos"))]
    const ICON_PNG: &[u8] = include_bytes!("../../../../assets/tray.png");

    /// The live tray icon. Dropping it removes the icon. Make one per run:
    /// `tray-icon` takes its click handler only once per process.
    pub struct Tray {
        _icon: TrayIcon,
        overlay: CheckMenuItem,
        /// What the check item shows, so it is only touched on a change.
        overlay_shown: Cell<bool>,
    }

    impl Tray {
        /// Create the icon (on the UI thread, after the event loop started:
        /// eframe's app-creation callback is such a place). Each event
        /// is sent to `tx` and wakes `ctx`.
        pub fn new(
            ctx: &egui::Context,
            tx: Sender<TrayCmd>,
            overlay_on: bool,
        ) -> Result<Tray, String> {
            let show = MenuItem::with_id(SHOW_ID, format!("Show {TOOLTIP}"), true, None);
            let overlay = CheckMenuItem::with_id(OVERLAY_ID, "Overlay", true, overlay_on, None);
            let quit = MenuItem::with_id(QUIT_ID, "Quit", true, None);
            let menu =
                Menu::with_items(&[&show, &overlay, &PredefinedMenuItem::separator(), &quit])
                    .map_err(|e| e.to_string())?;
            let icon = load_icon()?;
            let builder = TrayIconBuilder::new();
            // macOS draws a template image in the menu bar's own colours.
            #[cfg(target_os = "macos")]
            let builder = builder.with_icon_templated(icon);
            #[cfg(not(target_os = "macos"))]
            let builder = builder.with_icon(icon);
            let builder = builder
                .with_tooltip(TOOLTIP)
                .with_menu(Box::new(menu))
                // macOS: a click opens the menu, as status items do there.
                // Windows: a click toggles the window, the right button opens it.
                .with_menu_on_left_click(cfg!(target_os = "macos"));
            let icon = builder.build().map_err(|e| e.to_string())?;

            let (tx_icon, ctx_icon) = (tx.clone(), ctx.clone());
            TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
                if let Some(cmd) = icon_cmd(&ev) {
                    if tx_icon.send(cmd).is_ok() {
                        ctx_icon.request_repaint();
                    }
                }
            }));
            let ctx_menu = ctx.clone();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |ev: MenuEvent| {
                let cmd = match ev.id().as_ref() {
                    SHOW_ID => TrayCmd::Show,
                    OVERLAY_ID => TrayCmd::ToggleOverlay,
                    QUIT_ID => TrayCmd::Quit,
                    _ => return,
                };
                if tx.send(cmd).is_ok() {
                    ctx_menu.request_repaint();
                }
            })));
            Ok(Tray {
                _icon: icon,
                overlay,
                overlay_shown: Cell::new(overlay_on),
            })
        }

        /// Keep the Overlay check mark in step with the setting.
        pub fn set_overlay(&self, on: bool) {
            if self.overlay_shown.get() != on || self.overlay.is_checked() != on {
                self.overlay.set_checked(on);
                self.overlay_shown.set(on);
            }
        }
    }

    /// Left click (on release) toggles; a left double click shows. On
    /// macOS the click opens the menu, so only the double click counts.
    fn icon_cmd(ev: &TrayIconEvent) -> Option<TrayCmd> {
        match ev {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } if !cfg!(target_os = "macos") => Some(TrayCmd::Toggle),
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => Some(TrayCmd::Show),
            _ => None,
        }
    }

    fn load_icon() -> Result<Icon, String> {
        let img = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?
            .into_rgba8();
        let (w, h) = img.dimensions();
        Icon::from_rgba(img.into_raw(), w, h).map_err(|e| e.to_string())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn icon_decodes() {
            assert!(load_icon().is_ok());
        }
    }
}

/// No tray on this platform: never constructed.
#[cfg(not(any(windows, target_os = "macos")))]
pub struct Tray(());

#[cfg(not(any(windows, target_os = "macos")))]
impl Tray {
    /// Always fails: there is no tray here (see [`SUPPORTED`]).
    pub fn new(
        _ctx: &egui::Context,
        _tx: std::sync::mpsc::Sender<TrayCmd>,
        _overlay_on: bool,
    ) -> Result<Tray, String> {
        Err("no tray icon on this platform".into())
    }

    pub fn set_overlay(&self, _on: bool) {}
}
