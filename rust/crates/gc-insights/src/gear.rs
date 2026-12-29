//! What you are wearing and carrying, from `Game.log`'s
//! `inventory:attachment` lines (the Cockpit's On Foot page).
//!
//! What the log does, checked on 60 real logs of the game's 5.0 and earlier
//! builds (2026-12-29):
//!
//! - each spawn lists the whole outfit at once, in any order, within about
//!   three seconds of the line for the body itself. Empty slots are left out,
//!   so that list replaces everything known before;
//! - the main menu has a character with gear of its own, listed the same way
//!   (about half of all lists). It is not yours, so lines are skipped from
//!   the first that says `gamerules="SC_Frontend"` until one that names
//!   other rules. Joining a server has no line of its own for this: only
//!   the loading steps name its rules, so any line's word is taken;
//! - an item that moves (a helmet into the hand, a rifle onto the back) is
//!   reported again in its new slot, with the same entity id;
//! - the class `Default` means the slot is empty;
//! - no line was found for an item that is dropped, sold or put away. Such an
//!   item stays listed until the next spawn, so the page says when each item
//!   was last seen.
//!
//! Kept in `insights/gear.json`: slot, item class and time. No player name and
//! no entity id is saved.

use crate::time::parse_iso_ms;
use gc_core::{LineObserver, ObservedBatch};
use gc_model::{kinds, ParsedLine};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// The observer's name, for `Action::Replay`.
pub const NAME: &str = "gear";
/// The file inside the `insights` folder.
pub const FILE_NAME: &str = "gear.json";
/// The body's own line, once per spawn.
const BODY_PORT: &str = "Body_ItemPort";
/// The game rules of the main menu.
const MENU_RULES: &str = "SC_Frontend";
/// How far apart the lines of one spawn's list can be.
const SPAWN_MS: i64 = 3_000;
/// A re-read skips log files older than this.
const REPLAY_DAYS: f64 = 14.0;

/// The places the page shows, in the order it shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Helmet,
    Torso,
    Arms,
    Legs,
    Backpack,
    Undersuit,
    RightHand,
    LeftHand,
    LongGun1,
    LongGun2,
    Sidearm,
    Tool1,
    Tool2,
}

impl Slot {
    pub const WORN: [Slot; 6] = [
        Slot::Helmet,
        Slot::Torso,
        Slot::Arms,
        Slot::Legs,
        Slot::Backpack,
        Slot::Undersuit,
    ];
    pub const CARRIED: [Slot; 7] = [
        Slot::RightHand,
        Slot::LeftHand,
        Slot::LongGun1,
        Slot::LongGun2,
        Slot::Sidearm,
        Slot::Tool1,
        Slot::Tool2,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Slot::Helmet => "Helmet",
            Slot::Torso => "Torso",
            Slot::Arms => "Arms",
            Slot::Legs => "Legs",
            Slot::Backpack => "Backpack",
            Slot::Undersuit => "Undersuit",
            Slot::RightHand => "Right hand",
            Slot::LeftHand => "Left hand",
            Slot::LongGun1 => "Long gun 1",
            Slot::LongGun2 => "Long gun 2",
            Slot::Sidearm => "Sidearm",
            Slot::Tool1 => "Tool 1",
            Slot::Tool2 => "Tool 2",
        }
    }

    /// The slot's name in the log.
    pub fn port(self) -> &'static str {
        match self {
            Slot::Helmet => "Armor_Helmet",
            Slot::Torso => "Armor_Torso",
            Slot::Arms => "Armor_Arms",
            Slot::Legs => "Armor_Legs",
            Slot::Backpack => "backpack",
            Slot::Undersuit => "Armor_Undersuit",
            Slot::RightHand => "weapon_attach_hand_right",
            Slot::LeftHand => "weapon_attach_hand_left",
            Slot::LongGun1 => "wep_stocked_2",
            Slot::LongGun2 => "wep_stocked_3",
            Slot::Sidearm => "wep_sidearm",
            Slot::Tool1 => "utility_attach_1",
            Slot::Tool2 => "utility_attach_2",
        }
    }
}

fn is_hand(port: &str) -> bool {
    port.starts_with("weapon_attach_hand_")
}

/// Slots whose item is still "yours, in hand" while you hold it.
fn is_holster(port: &str) -> bool {
    port.starts_with("wep_") || port.starts_with("utility_attach_")
}

/// Small things that are used up. The log does not say when, so only the
/// number at the last spawn or pick-up is known.
fn is_supply(port: &str) -> bool {
    ["grenade_attach_", "medPen_attach_", "oxyPen_attach_"]
        .iter()
        .any(|p| port.starts_with(p))
}

fn is_tracked(port: &str) -> bool {
    is_supply(port)
        || Slot::WORN
            .iter()
            .chain(&Slot::CARRIED)
            .any(|s| s.port() == port)
}

/// How heavy a piece of armour is, from its class name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Light,
    Medium,
    Heavy,
}

impl Weight {
    pub fn of(class: &str) -> Option<Weight> {
        class.split('_').find_map(|w| match w {
            "light" => Some(Weight::Light),
            "medium" => Some(Weight::Medium),
            "heavy" => Some(Weight::Heavy),
            _ => None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Weight::Light => "Light",
            Weight::Medium => "Medium",
            Weight::Heavy => "Heavy",
        }
    }
}

/// One item in one slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The game's own name for it, such as `rsi_odyssey_undersuit_01_01_01`.
    pub class: String,
    /// When the log last put it there (UTC).
    pub at: String,
}

/// Everything known about the outfit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Outfit {
    items: BTreeMap<String, Item>,
}

impl Outfit {
    pub fn get(&self, s: Slot) -> Option<&Item> {
        self.items.get(s.port())
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The item of `s` is in a hand right now.
    pub fn in_hand(&self, s: Slot) -> bool {
        is_holster(s.port())
            && self.get(s).is_some_and(|i| {
                [Slot::RightHand, Slot::LeftHand]
                    .iter()
                    .any(|h| self.get(*h).is_some_and(|x| x.class == i.class))
            })
    }

    /// Grenades, medical pens and oxygen pens last listed.
    pub fn supplies(&self) -> Vec<(&'static str, usize)> {
        [
            ("Grenades", "grenade_"),
            ("Med pens", "medPen_"),
            ("Oxy pens", "oxyPen_"),
        ]
        .into_iter()
        .map(|(name, port)| (name, self.items.keys().filter(move |k| k.starts_with(port))))
        .map(|(name, found)| (name, found.count()))
        .filter(|(_, n)| *n > 0)
        .collect()
    }

    /// The newest line behind this outfit.
    pub fn last_seen(&self) -> Option<&str> {
        self.items.values().map(|i| i.at.as_str()).max()
    }
}

/// The game rules a line names. Lines about a connection that ends can come
/// after the next one has started, so they don't count.
fn game_rules(l: &ParsedLine) -> Option<&str> {
    let (_, rest) = l.raw.split_once("gamerules=\"")?;
    let tag = l.tag.as_deref().unwrap_or_default();
    if tag.contains("Disconnect") || tag.contains("Destroyed") {
        return None;
    }
    rest.split_once('"').map(|(rules, _)| rules)
}

/// Turns log lines into an [`Outfit`].
#[derive(Default)]
struct Tracker {
    outfit: Outfit,
    /// Which entity is in which slot. In memory only.
    ids: HashMap<String, String>,
    /// The newest line counted, also when it emptied a slot.
    last: Option<String>,
    /// The game is in the main menu.
    in_menu: bool,
}

impl Tracker {
    /// Returns true when the outfit changed.
    fn line(&mut self, l: &ParsedLine) -> bool {
        if let Some(rules) = game_rules(l) {
            self.in_menu = rules == MENU_RULES;
        }
        if self.in_menu || l.kind != kinds::INVENTORY_ATTACHMENT {
            return false;
        }
        let (Some(port), Some(class), Some(at)) = (
            l.str_field("port"),
            l.str_field("itemClass"),
            l.timestamp.as_deref(),
        ) else {
            return false;
        };
        if port == BODY_PORT {
            return self.spawned(at);
        }
        if !is_tracked(port) {
            return false;
        }
        self.last = Some(at.to_string());
        if class == "Default" {
            self.ids.remove(port);
            return self.outfit.items.remove(port).is_some();
        }
        let id = l.str_field("entityId").unwrap_or_default();
        // The item left the slot it was in. A gun taken in hand still has its
        // holster, so it stays there too.
        let moved: Vec<String> = self
            .outfit
            .items
            .iter()
            .filter(|(p, i)| {
                p.as_str() != port
                    && !(is_hand(port) && is_holster(p))
                    && match self.ids.get(p.as_str()) {
                        Some(known) => !id.is_empty() && known == id,
                        // Read back from the file: no id, so go by the class,
                        // and only out of a hand (two tools can be alike).
                        None => i.class == class && (is_hand(p) || is_hand(port)),
                    }
            })
            .map(|(p, _)| p.clone())
            .collect();
        for p in moved {
            self.outfit.items.remove(&p);
            self.ids.remove(&p);
        }
        self.ids.insert(port.to_string(), id.to_string());
        self.outfit.items.insert(
            port.to_string(),
            Item {
                class: class.to_string(),
                at: at.to_string(),
            },
        );
        true
    }

    /// A new body: only what this spawn listed counts.
    fn spawned(&mut self, at: &str) -> bool {
        let Some(now) = parse_iso_ms(at) else {
            return false;
        };
        let before = self.outfit.items.len();
        self.outfit
            .items
            .retain(|_, i| parse_iso_ms(&i.at).is_some_and(|t| now - t <= SPAWN_MS));
        let items = &self.outfit.items;
        self.ids.retain(|p, _| items.contains_key(p));
        self.last = Some(at.to_string());
        self.outfit.items.len() != before
    }
}

#[derive(Default)]
struct State {
    path: Option<PathBuf>,
    now: Tracker,
    /// Filled by a re-read of the logs, then swapped in if it is newer.
    replay: Option<Tracker>,
    /// Neither a saved outfit nor a line yet: the page asks for a re-read.
    unread: bool,
    error: Option<String>,
}

impl State {
    /// Temporary file, then rename, so a crash never leaves half a file.
    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let body =
                serde_json::to_vec_pretty(&self.now.outfit).map_err(std::io::Error::other)?;
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, body)?;
            std::fs::rename(&tmp, path)
        };
        self.error = write().err().map(|e| format!("Could not save gear: {e}"));
    }
}

/// Cheap to clone; every clone sees the same outfit.
#[derive(Clone, Default)]
pub struct GearHandle(Arc<Mutex<State>>);

impl GearHandle {
    /// Open the outfit saved under `dir`. A file that can't be read is
    /// ignored: the next spawn lists everything again.
    pub fn open(dir: &Path) -> Self {
        let path = dir.join(FILE_NAME);
        let saved = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Outfit>(&b).ok());
        let mut st = State {
            unread: saved.is_none(),
            path: Some(path),
            ..Default::default()
        };
        st.now.outfit = saved.unwrap_or_default();
        st.now.last = st.now.outfit.last_seen().map(str::to_string);
        GearHandle(Arc::new(Mutex::new(st)))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn outfit(&self) -> Outfit {
        self.lock().now.outfit.clone()
    }

    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    /// True once, when nothing has been read yet: the caller then asks for a
    /// re-read of the logs ([`NAME`]).
    pub fn take_unread(&self) -> bool {
        std::mem::take(&mut self.lock().unread)
    }

    pub fn observer(&self) -> GearObserver {
        GearObserver(self.clone())
    }
}

pub struct GearObserver(GearHandle);

impl LineObserver for GearObserver {
    fn name(&self) -> &str {
        NAME
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        let mut st = self.0.lock();
        if b.replay {
            if let Some(t) = &mut st.replay {
                for l in b.lines {
                    t.line(l);
                }
            }
            return;
        }
        if !b.live {
            return;
        }
        let mut changed = false;
        for l in b.lines {
            changed |= st.now.line(l);
        }
        if changed {
            st.unread = false;
            st.save();
        }
    }

    fn on_replay_start(&mut self) {
        self.0.lock().replay = Some(Tracker::default());
    }

    fn on_replay_end(&mut self) {
        let mut st = self.0.lock();
        let Some(read) = st.replay.take() else { return };
        // Stamps are all UTC in one format, so they sort as text. Lines that
        // came in while the logs were read may be newer: then keep those.
        if read.last.is_some() && read.last >= st.now.last {
            st.now = read;
            st.save();
        }
    }

    fn replay_since_ms(&self) -> Option<f64> {
        Some(now_ms() as f64 - REPLAY_DAYS * 86_400_000.0)
    }
}

/// How long ago `at` was, `now` in milliseconds: `3 min ago`.
pub fn ago(at: &str, now_ms: i64) -> String {
    let Some(t) = parse_iso_ms(at) else {
        return String::new();
    };
    let m = (now_ms - t).max(0) / 60_000;
    match m {
        0 => "just now".into(),
        1..=59 => format!("{m} min ago"),
        60..=2879 => format!("{} h ago", m / 60),
        _ => format!("{} days ago", m / 1440),
    }
}

/// Makers behind the first part of a class. Only ones this project is sure
/// of; any other code is left out of the name.
fn maker(code: &str) -> Option<&'static str> {
    Some(match code {
        "rsi" => "RSI",
        "qrt" => "Quirinus Tech",
        "vgl" => "Virgil",
        "ccc" => "CC's Conversions",
        "cds" => "Clark Defense",
        "behr" => "Behring",
        "klwe" => "Klaus & Werner",
        "gmni" => "Gemini",
        "hdgw" => "Hedeby",
        "ksar" => "Kastak Arms",
        "lbco" => "Lightning Bolt",
        "apar" => "Apocalypse Arms",
        "volt" => "VOLT",
        "grin" => "Greycat",
        "crlf" => "CureLife",
        _ => return None,
    })
}

/// A readable name for an item class. The log has no shop names, so this is
/// the class in plain words: `Quirinus Tech utility core`.
pub fn item_name(class: &str) -> String {
    let lower = class.to_ascii_lowercase();
    let mut words: Vec<&str> = lower.split('_').filter(|w| !w.is_empty()).collect();
    if words.first() == Some(&"nodraw") {
        words.remove(0);
    }
    // The first part is a maker's code when it is short: `rsi`, `behr`.
    let made_by = words.first().and_then(|w| maker(w));
    if made_by.is_some() || (words.len() > 2 && words[0].len() <= 4) {
        words.remove(0);
    }
    // Versions, colours and rewards: `01`, `tan01`, `rwd02`, `msn`.
    words.retain(|w| {
        !w.bytes().any(|b| b.is_ascii_digit())
            && !matches!(
                *w,
                "msn" | "iasi" | "default" | "light" | "medium" | "heavy"
            )
    });
    let has = |w: &str| words.contains(&w);
    let kind = |name: &str| {
        let how = ["energy", "ballistic"].into_iter().find(|h| has(h));
        how.map_or(name.to_string(), |h| format!("{h} {name}"))
    };
    let mut text = if has("medgun") {
        "medical gun".to_string()
    } else if has("tractor") {
        "tractor beam".to_string()
    } else if has("multitool") {
        "multi-tool".to_string()
    } else if let Some(gun) = [
        ("rifle", "rifle"),
        ("pistol", "pistol"),
        ("smg", "SMG"),
        ("lmg", "LMG"),
        ("sniper", "sniper rifle"),
        ("shotgun", "shotgun"),
        ("special", "special weapon"),
        ("glauncher", "grenade launcher"),
    ]
    .into_iter()
    .find(|(w, _)| has(w))
    {
        let mag = if has("mag") { " magazine" } else { "" };
        kind(gun.1) + mag
    } else {
        words.join(" ")
    };
    if text.is_empty() {
        return class.to_string();
    }
    if let Some(m) = made_by {
        return format!("{m} {text}");
    }
    if let Some(c) = text.get(..1) {
        let c = c.to_ascii_uppercase();
        text.replace_range(..1, &c);
    }
    text
}

/// The time now in milliseconds since 1970, for [`ago`].
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: &str = "2026-01-02";

    /// A made-up line in the game's own format.
    fn line(time: &str, port: &str, class: &str, id: u32) -> ParsedLine {
        let status = if class == "Default" {
            "local"
        } else {
            "persistent"
        };
        gc_parse::parse_line(&format!(
            "<{DAY}T{time}Z> [Notice] <AttachmentReceived> Player[Tester] \
             Attachment[{class}_{id}, {class}, {id}] Status[{status}] Port[{port}] \
             Elapsed[0.1] [Team_CoreGameplayFeatures][Inventory]"
        ))
        .unwrap()
    }

    fn feed(h: &GearHandle, lines: &[ParsedLine], replay: bool) {
        h.observer().on_lines(&ObservedBatch {
            source: "test",
            role: gc_model::LogRole::Live,
            live: true,
            lines,
            replay,
            end_of_file: false,
        });
    }

    fn spawn(min: u32) -> Vec<ParsedLine> {
        let t = |s: &str| format!("10:{min:02}:{s}");
        vec![
            line(
                &t("00.100"),
                "Armor_Undersuit",
                "rsi_odyssey_undersuit_01_01_01",
                11,
            ),
            line(
                &t("00.100"),
                "Armor_Helmet",
                "qrt_utility_heavy_helmet_01_04_01",
                12,
            ),
            line(&t("00.200"), BODY_PORT, "body_01", 13),
            line(
                &t("00.300"),
                "Armor_Torso",
                "qrt_utility_heavy_core_01_04_01",
                14,
            ),
            line(&t("02.000"), "wep_stocked_2", "volt_rifle_energy_01", 15),
            line(&t("02.000"), "grenade_attach_1", "ksar_gren_frag_01", 16),
        ]
    }

    #[test]
    fn a_spawn_lists_the_whole_outfit_whatever_the_order() {
        let h = GearHandle::default();
        feed(&h, &spawn(1), false);
        let o = h.outfit();
        for s in [Slot::Undersuit, Slot::Helmet, Slot::Torso, Slot::LongGun1] {
            assert!(o.get(s).is_some(), "{s:?}");
        }
        assert_eq!(o.get(Slot::Legs), None);
        assert_eq!(o.supplies(), [("Grenades", 1)]);
        assert_eq!(o.last_seen(), Some("2026-01-02T10:01:02.000Z"));
    }

    #[test]
    fn the_next_spawn_drops_what_it_does_not_list() {
        let h = GearHandle::default();
        feed(&h, &spawn(1), false);
        feed(
            &h,
            &[
                line(
                    "10:30:00.000",
                    "Armor_Undersuit",
                    "cds_undersuit_02_01_01",
                    21,
                ),
                line("10:30:00.000", BODY_PORT, "body_01", 22),
            ],
            false,
        );
        let o = h.outfit();
        assert_eq!(o.get(Slot::Helmet), None);
        assert_eq!(o.get(Slot::LongGun1), None);
        assert_eq!(
            o.get(Slot::Undersuit).unwrap().class,
            "cds_undersuit_02_01_01"
        );
        assert!(o.supplies().is_empty());
    }

    /// A loading step of the menu or a server, in the game's own format.
    fn loading(time: &str, tag: &str, rules: &str) -> ParsedLine {
        gc_parse::parse_line(&format!(
            "<{DAY}T{time}Z> [Notice] <{tag}> establisher=\"Network\" message=\"CET completed\" \
             taskname=\"OnNewConnection\" map=\"megamap\" gamerules=\"{rules}\" sessionId=\"0\""
        ))
        .unwrap()
    }

    const STEP: &str = "ContextEstablisherTaskFinished";

    #[test]
    fn the_menu_characters_gear_is_not_yours() {
        let h = GearHandle::default();
        feed(&h, &[loading("10:00:00.000", STEP, "SC_Default")], false);
        feed(&h, &spawn(1), false);
        let yours = h.outfit();
        feed(&h, &[loading("10:29:00.000", STEP, "SC_Frontend")], false);
        let menu = [
            line("10:30:00.000", BODY_PORT, "body_01", 41),
            line(
                "10:30:00.000",
                "Armor_Undersuit",
                "rsi_menu_undersuit_01",
                42,
            ),
        ];
        feed(&h, &menu, false);
        assert_eq!(h.outfit(), yours);
        // The menu's own goodbye comes after the server's first step.
        let back = [
            loading("10:31:00.000", STEP, "SC_Default"),
            loading("10:31:01.000", "Channel Disconnected", "SC_Frontend"),
        ];
        feed(&h, &back, false);
        feed(&h, &spawn(32), false);
        assert_eq!(h.outfit().last_seen(), Some("2026-01-02T10:32:02.000Z"));
    }

    #[test]
    fn a_helmet_in_the_hand_is_not_on_the_head() {
        let h = GearHandle::default();
        feed(&h, &spawn(1), false);
        let helmet = "qrt_utility_heavy_helmet_01_04_01";
        let hand = Slot::LeftHand.port();
        feed(&h, &[line("10:05:00.000", hand, helmet, 12)], false);
        assert_eq!(h.outfit().get(Slot::Helmet), None);
        assert_eq!(h.outfit().get(Slot::LeftHand).unwrap().class, helmet);
        feed(
            &h,
            &[line("10:06:00.000", "Armor_Helmet", helmet, 12)],
            false,
        );
        assert_eq!(h.outfit().get(Slot::LeftHand), None);
        assert!(h.outfit().get(Slot::Helmet).is_some());
    }

    #[test]
    fn a_gun_in_the_hand_keeps_its_place_on_the_back() {
        let h = GearHandle::default();
        feed(&h, &spawn(1), false);
        let (hand, gun) = (Slot::RightHand.port(), "volt_rifle_energy_01");
        feed(&h, &[line("10:05:00.000", hand, gun, 15)], false);
        assert!(h.outfit().in_hand(Slot::LongGun1));
        feed(&h, &[line("10:06:00.000", "wep_stocked_2", gun, 15)], false);
        assert!(!h.outfit().in_hand(Slot::LongGun1));
        assert!(h.outfit().get(Slot::LongGun1).is_some());
        assert_eq!(h.outfit().get(Slot::RightHand), None);
    }

    #[test]
    fn default_means_empty() {
        let h = GearHandle::default();
        feed(&h, &spawn(1), false);
        feed(
            &h,
            &[line("10:05:00.000", "Armor_Torso", "Default", 0)],
            false,
        );
        assert_eq!(h.outfit().get(Slot::Torso), None);
    }

    #[test]
    fn two_tools_of_the_same_kind_stay_two_tools() {
        let h = GearHandle::default();
        let tool = "grin_multitool_01";
        let lines = [
            line("10:01:00.000", "utility_attach_1", tool, 31),
            line("10:01:00.000", "utility_attach_2", tool, 32),
        ];
        feed(&h, &lines, false);
        assert!(h.outfit().get(Slot::Tool1).is_some());
        assert!(h.outfit().get(Slot::Tool2).is_some());
    }

    #[test]
    fn it_survives_a_restart_without_names_or_ids_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let h = GearHandle::open(dir.path());
        assert!(h.take_unread() && !h.take_unread());
        feed(&h, &spawn(1), false);
        let text = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        assert!(
            !text.contains("Tester") && !text.contains("\"12\""),
            "{text}"
        );
        assert!(!text.contains("_12\""), "{text}");

        let again = GearHandle::open(dir.path());
        assert!(!again.take_unread());
        assert_eq!(again.outfit(), h.outfit());
        // The helmet still leaves the head, though its id is not known now.
        let (hand, helmet) = (Slot::LeftHand.port(), "qrt_utility_heavy_helmet_01_04_01");
        feed(&again, &[line("10:05:00.000", hand, helmet, 12)], false);
        assert_eq!(again.outfit().get(Slot::Helmet), None);
    }

    #[test]
    fn a_re_read_fills_an_empty_page_but_never_undoes_newer_lines() {
        let h = GearHandle::default();
        h.observer().on_replay_start();
        feed(&h, &spawn(1), true);
        assert!(h.outfit().is_empty(), "nothing shows until it is done");
        h.observer().on_replay_end();
        assert!(h.outfit().get(Slot::Helmet).is_some());

        let gone = [line("10:20:00.000", "Armor_Helmet", "Default", 0)];
        h.observer().on_replay_start();
        feed(&h, &gone, false);
        feed(&h, &spawn(1), true);
        h.observer().on_replay_end();
        assert_eq!(h.outfit().get(Slot::Helmet), None);
    }

    #[test]
    fn names_read_like_words() {
        for (class, name) in [
            (
                "qrt_utility_heavy_core_01_04_01",
                "Quirinus Tech utility core",
            ),
            ("rsi_odyssey_undersuit_01_01_01", "RSI odyssey undersuit"),
            ("behr_rifle_ballistic_01_tan01", "Behring ballistic rifle"),
            (
                "behr_rifle_ballistic_01_mag",
                "Behring ballistic rifle magazine",
            ),
            ("grin_tractor_01_msn_rwd01", "Greycat tractor beam"),
            ("crlf_medgun_01", "CureLife medical gun"),
            ("asad_rifle_energy_01", "Energy rifle"),
            ("srvl_helmet_01_01_13", "Helmet"),
            ("Drink_bottle_cruz_01_lux_a", "Drink bottle cruz lux a"),
            ("12345", "12345"),
        ] {
            assert_eq!(item_name(class), name, "{class}");
        }
        assert_eq!(Weight::of("qrt_utility_heavy_core_01"), Some(Weight::Heavy));
        assert_eq!(Weight::of("rsi_odyssey_undersuit_01"), None);
    }

    #[test]
    fn ages_read_plainly() {
        let now = parse_iso_ms("2026-01-02T12:00:00.000Z").unwrap();
        assert_eq!(ago("2026-01-02T11:59:50.000Z", now), "just now");
        assert_eq!(ago("2026-01-02T11:15:00.000Z", now), "45 min ago");
        assert_eq!(ago("2026-01-02T07:00:00.000Z", now), "5 h ago");
        assert_eq!(ago("not a time", now), "");
    }
}
