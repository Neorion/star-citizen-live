//! The Wave 2b screen contract (owned by the orchestrator; workers do not
//! change it, they ask in their report).
//!
//! - A screen is a [`Screen`]. Each screens crate exports one
//!   `pub fn register(r: &mut Registry)` that adds its tabs, settings
//!   sections, header widgets and detail pages.
//! - Screens draw with a [`Cx`]: the in-process [`LocalApi`] (game-log data,
//!   no network), a [`Remote`] handle for sidecar routes (Fabric, Passport,
//!   settings, catalogs) that never blocks the UI thread, the [`Gates`] that
//!   decide what is visible, persisted [`Prefs`], and an outbox of
//!   [`Action`]s the shell carries out (navigate, toast, unlock, ...).
//! - Nothing polls unless it is on screen: use [`Poller`], which only fires
//!   from inside `show`, so a hidden tab costs nothing.
//!
//! Spec: `rust/docs/port-specs/screens.md`.

pub mod remote;
#[cfg(feature = "testing")]
pub mod testing;

use gc_model::{BusMessage, LocalApi};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;
use zeroize::Zeroizing;

pub use remote::{Method, Pending, Poller, Remote, Transport};

/// Route prefix for every game and Fabric API route (`P` in the specs).
pub const P: &str = "/services/star-citizen";

/// What a screen needs to be useful.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenClass {
    /// Game-log data only; works with no sidecar and in Offline Mode.
    Local,
    /// Needs the sidecar but no identity (catalogs, maps, fleets).
    Sidecar,
    /// Needs the sidecar and an unlocked identity (Fabric and Passport).
    Fabric,
}

/// The inputs that decide which tabs and panels show. Mirrors the SPA gates
/// in screens.md section 1 (offline mode, advanced mode, feature flags).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Gates {
    /// Offline Mode: hides chat, groups, network, wallet, documents,
    /// notifications and devices.
    pub offline: bool,
    /// Advanced mode (Files tab, Activity Tree, parser rules, raw lines).
    pub advanced: bool,
    /// The sidecar answered its health check.
    pub sidecar_up: bool,
    /// An identity is unlocked (in the shell and in the sidecar).
    pub identity: Option<Identity>,
    /// Feature flags from `constants.js` (`wallet`, `documents`, `library`)
    /// plus settings switches (`runtime.bitcoin.enable`, ...), resolved by
    /// the shell. Missing means off.
    pub features: BTreeMap<String, bool>,
}

impl Gates {
    pub fn feature(&self, name: &str) -> bool {
        self.features.get(name).copied().unwrap_or(false)
    }
    pub fn signed_in(&self) -> bool {
        self.identity.is_some()
    }
    /// True when a screen of this class can work right now.
    pub fn allows(&self, class: ScreenClass) -> bool {
        match class {
            ScreenClass::Local => true,
            ScreenClass::Sidecar => self.sidecar_up,
            ScreenClass::Fabric => self.sidecar_up && self.signed_in() && !self.offline,
        }
    }
}

/// The unlocked identity, public parts only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub pubkey: String,
    pub nickname: Option<String>,
}

/// Something only the shell can do. Screens push these onto `cx.actions`.
pub enum Action {
    /// Go to a tab id (`"home"`, `"chat"`, ...) or a page route
    /// (`"/groups/abc"`). Unknown routes are ignored with a toast.
    Navigate(String),
    /// Go back from a detail page.
    Back,
    Toast(Toast),
    /// Hand a decrypted extended private key to the shell, which keeps it
    /// and unlocks the sidecar with it. The string is wiped on drop.
    /// `account` and `network` pick the identity under the master key
    /// (Fabric Passport v2; `None` for the sidecar's defaults, account 0).
    Unlock {
        xprv: Zeroizing<String>,
        account: Option<u32>,
        network: Option<String>,
        nickname: Option<String>,
    },
    /// Forget the key and lock the sidecar.
    Lock,
    /// Re-read settings (after a screen changed them in the sidecar).
    SettingsChanged,
    /// Open a native file or folder picker; the answer comes back as
    /// [`ShellEvent::Picked`] with this request id.
    Pick {
        id: u64,
        kind: PickKind,
    },
    /// Take one screenshot now (Library / snapshots).
    Snapshot,
    /// Open a URL in the system browser (only https, only from user input
    /// or a fixed address in the code).
    OpenUrl(String),
    /// Show a desktop notification.
    Notify {
        title: String,
        body: String,
    },
    /// Turn the overlay's edit mode on or off.
    OverlayInteractive(bool),
    /// Delete every snapshot (the shell owns the snapshot store).
    DeleteSnapshots,
    /// Re-read every known log file for the feature observer with this
    /// name (gc-core `Core::replay`). Used once when a feature's own store
    /// is new, and by its "Rebuild" button.
    Replay(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickKind {
    Folder,
    LogFiles,
    File,
}

/// What the shell hands back to screens, outside the bus.
#[derive(Debug, Clone, PartialEq)]
pub enum ShellEvent {
    Picked {
        id: u64,
        paths: Vec<String>,
    },
    /// The identity was locked or unlocked.
    IdentityChanged,
    /// Settings were reloaded.
    SettingsChanged,
    /// The player chose this page for a `fabric:` link they opened: fill in
    /// its form. Never act on it by itself; anyone can write such a link.
    FabricLink(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
}

impl Toast {
    pub fn info(t: impl Into<String>) -> Action {
        Action::Toast(Toast {
            kind: ToastKind::Info,
            text: t.into(),
        })
    }
    pub fn ok(t: impl Into<String>) -> Action {
        Action::Toast(Toast {
            kind: ToastKind::Success,
            text: t.into(),
        })
    }
    pub fn error(t: impl Into<String>) -> Action {
        Action::Toast(Toast {
            kind: ToastKind::Error,
            text: t.into(),
        })
    }
}

/// Small persisted key-value store owned by the shell (replaces the SPA's
/// `localStorage` keys: `advancedMode`, `feedSources`, `homeLogScope`,
/// `offlineMode`, ...). Values are JSON. The shell saves it when it changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prefs {
    map: BTreeMap<String, Value>,
    dirty: bool,
}

impl Prefs {
    pub fn from_map(map: BTreeMap<String, Value>) -> Self {
        Prefs { map, dirty: false }
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.map.get(key)
    }
    pub fn bool(&self, key: &str) -> bool {
        self.map.get(key).and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn str(&self, key: &str) -> Option<&str> {
        self.map.get(key).and_then(Value::as_str)
    }
    pub fn set(&mut self, key: &str, v: Value) {
        if self.map.get(key) != Some(&v) {
            self.map.insert(key.to_string(), v);
            self.dirty = true;
        }
    }
    pub fn map(&self) -> &BTreeMap<String, Value> {
        &self.map
    }
    /// True once since the last call if anything changed.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }
}

/// Everything a screen draws with. Built by the shell each frame.
pub struct Cx<'a> {
    pub local: &'a Arc<dyn LocalApi>,
    pub remote: &'a Remote,
    pub gates: &'a Gates,
    pub prefs: &'a mut Prefs,
    pub actions: &'a mut Vec<Action>,
    /// Frame time; use it for [`Poller`] and "updated hh:mm:ss" labels.
    pub now: Instant,
    /// Id of the tab drawn in the main area this frame (`"chat"`,
    /// `"home"`, ...). Empty while a detail page is stacked over the tab, or
    /// when no tab is shown (sign-in gate). Chrome such as the chat dock
    /// uses it to stand down while its own tab is on screen.
    pub active_tab: &'a str,
}

/// One screen, panel or header widget.
pub trait Screen {
    /// Stable id: a tab id (`"home"`), a settings section id
    /// (`"settings/fabric"`) or a page route prefix (`"/groups"`).
    fn id(&self) -> &str;
    /// Label for the tab strip or settings list.
    fn title(&self) -> &str;
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }
    /// Extra visibility rule on top of `class` (feature flags, advanced
    /// mode, offline mode). Default: visible.
    fn visible(&self, _gates: &Gates) -> bool {
        true
    }
    /// Draw. Called only while the screen is on screen.
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>);
    /// Called for every bus message, shown or not. Keep it cheap: update
    /// counters or set a "stale" flag, do not fetch here.
    fn on_bus(&mut self, _msg: &BusMessage) {}
    fn on_shell(&mut self, _ev: &ShellEvent) {}
    /// When true the shell shows this screen full-window instead of the app
    /// (first-run identity setup). Only gate screens return true.
    fn blocking(&self, _gates: &Gates) -> bool {
        false
    }
    /// Detail pages only: true when the page draws its own Back control, so
    /// the shell does not add a second one above it.
    fn draws_back(&self) -> bool {
        false
    }
    /// Detail pages only: the id of the record shown, once known. A page
    /// opened by another key (a group by its slug) returns the record's own
    /// id, so the shell can match it with state kept by id (the voice
    /// room). `None` until loaded, and for every other screen.
    fn record_id(&self) -> Option<String> {
        None
    }
}

/// Where a header widget goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Right side of the header (identity chip, bell, sync pill).
    HeaderRight,
    /// Floating dock bottom-right (global chat dock).
    Dock,
    /// Banner under the header (mission broadcasts).
    Banner,
    /// Full-window first-run gate (onboarding).
    Gate,
}

/// Opens a detail page for a route such as `/groups/abc`.
pub trait PageFactory {
    /// Route prefix this factory owns, e.g. `"/groups/"`.
    fn prefix(&self) -> &str;
    fn open(&self, route: &str) -> Option<Box<dyn Screen>>;
}

/// What each screens crate fills in.
#[derive(Default)]
pub struct Registry {
    /// Tabs with their sort order (Home 0, Missions 10, Map 20, Files 30,
    /// Groups 40, Fleets 50, Chat 60, Wallet 70, Network 80, Library 90).
    pub tabs: Vec<(i32, Box<dyn Screen>)>,
    /// Settings sections with their sort order.
    pub settings: Vec<(i32, Box<dyn Screen>)>,
    pub chrome: Vec<(Slot, Box<dyn Screen>)>,
    pub pages: Vec<Box<dyn PageFactory>>,
    /// Sub-views inside the Network tab (feed, peers, messages), by order.
    pub network: Vec<(i32, Box<dyn Screen>)>,
}

impl Registry {
    pub fn tab(&mut self, order: i32, s: impl Screen + 'static) {
        self.tabs.push((order, Box::new(s)));
    }
    pub fn settings(&mut self, order: i32, s: impl Screen + 'static) {
        self.settings.push((order, Box::new(s)));
    }
    pub fn chrome(&mut self, slot: Slot, s: impl Screen + 'static) {
        self.chrome.push((slot, Box::new(s)));
    }
    pub fn page(&mut self, f: impl PageFactory + 'static) {
        self.pages.push(Box::new(f));
    }
    pub fn network(&mut self, order: i32, s: impl Screen + 'static) {
        self.network.push((order, Box::new(s)));
    }
}

/// Unwrap the SPA's `{type, data}` envelope; returns the value itself when
/// there is no `data` key.
pub fn data(v: &Value) -> &Value {
    v.get("data").unwrap_or(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gates_follow_class() {
        let mut g = Gates::default();
        assert!(g.allows(ScreenClass::Local));
        assert!(!g.allows(ScreenClass::Sidecar));
        g.sidecar_up = true;
        assert!(g.allows(ScreenClass::Sidecar));
        assert!(!g.allows(ScreenClass::Fabric));
        g.identity = Some(Identity {
            pubkey: "02ab".into(),
            nickname: None,
        });
        assert!(g.allows(ScreenClass::Fabric));
        g.offline = true;
        assert!(!g.allows(ScreenClass::Fabric));
    }

    #[test]
    fn prefs_track_changes() {
        let mut p = Prefs::default();
        p.set("advancedMode", Value::Bool(true));
        assert!(p.take_dirty());
        p.set("advancedMode", Value::Bool(true));
        assert!(!p.take_dirty());
        assert!(p.bool("advancedMode"));
    }

    #[test]
    fn data_unwraps_envelope() {
        let v = serde_json::json!({"type":"Collection","data":[1]});
        assert_eq!(data(&v), &serde_json::json!([1]));
    }
}
