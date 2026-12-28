//! The player's own keyboard bindings, from the game's `actionmaps.xml`.
//!
//! The game saves only what the player changed. A default key is not in the
//! file, so an action without a keyboard entry reads as "no key known", never
//! as a guess.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::KeyCombo;

/// Keyboard keys by action name (`v_lights`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bindings(BTreeMap<String, KeyCombo>);

impl Bindings {
    /// Read the file's text. Anything it can't use is left out: sticks, mice,
    /// cleared keys, unknown keys, double taps and holds.
    pub fn parse(xml: &str) -> Bindings {
        let mut out = BTreeMap::new();
        let mut action: Option<String> = None;
        let mut ground = false;
        for tag in tags(xml) {
            let name = tag.split([' ', '\t', '\r', '\n', '/']).next().unwrap_or("");
            match name {
                // Some actions exist again for ground vehicles, with their own
                // keys. The buttons are for ships.
                "actionmap" => {
                    ground = attr(tag, "name").is_some_and(|n| n.starts_with("vehicle_"));
                    action = None;
                }
                "action" => action = attr(tag, "name").map(str::to_string),
                "rebind" if !ground => {
                    let Some(a) = &action else { continue };
                    if let Some(k) = keyboard_tap(tag) {
                        out.entry(a.clone()).or_insert(k);
                    }
                }
                _ => {}
            }
        }
        Bindings(out)
    }

    /// Read `path`, only for reading.
    pub fn read(path: &Path) -> std::io::Result<Bindings> {
        Ok(Self::parse(&std::fs::read_to_string(path)?))
    }

    pub fn key(&self, action: &str) -> Option<&KeyCombo> {
        self.0.get(action)
    }
}

/// The insides of every tag, skipping comments.
fn tags(xml: &str) -> impl Iterator<Item = &str> {
    let mut rest = xml;
    std::iter::from_fn(move || loop {
        let start = rest.find('<')?;
        rest = &rest[start + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            rest = &comment[comment.find("-->")? + 3..];
            continue;
        }
        let end = rest.find('>')?;
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        return Some(tag);
    })
}

/// The value of ` key="…"` in a tag.
fn attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let at = tag
        .match_indices(key)
        .find(|(i, _)| {
            tag[..*i].ends_with(char::is_whitespace) && tag[i + key.len()..].starts_with("=\"")
        })?
        .0;
    let v = &tag[at + key.len() + 2..];
    v.find('"').map(|end| &v[..end])
}

/// The key of a rebind that one short press triggers.
fn keyboard_tap(tag: &str) -> Option<KeyCombo> {
    if attr(tag, "multiTap").is_some_and(|n| n != "1" && n != "0") {
        return None;
    }
    if let Some(mode) = attr(tag, "activationMode") {
        let mode = mode.to_ascii_lowercase();
        if ["hold", "delayed", "long", "double"]
            .iter()
            .any(|w| mode.contains(w))
        {
            return None;
        }
    }
    let (device, key) = attr(tag, "input")?.split_once('_')?;
    let n = device.strip_prefix("kb")?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    KeyCombo::parse(key)
}

/// The bindings file the game wrote last, under the folder that holds
/// `Game.log` (one folder per client id: `user/client/0/…`).
pub fn newest_bindings_file(game_dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(game_dir.join("user/client"))
        .ok()?
        .flatten()
        .map(|e| e.path().join("Profiles/default/actionmaps.xml"))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<ActionMaps>
 <!-- <action name="v_old"><rebind input="kb1_q"/></action> -->
 <actionmap name="spaceship_general">
  <action name="v_flightready">
   <rebind input="js2_button11"/>
   <rebind input="kb1_ralt+r"/>
  </action>
  <action name="v_toggle_all_doors"><rebind input="js2_ "/></action>
  <action name="v_vtol_toggle"><rebind input="kb1_ "/></action>
  <action name="v_twice"><rebind input="kb1_k" multiTap="2"/></action>
  <action name="v_held"><rebind activationMode="delayed_press" input="kb1_k"/></action>
  <action name="v_mouse"><rebind input="mo1_mouse1"/></action>
 </actionmap>
 <actionmap name="vehicle_general">
  <action name="v_flightready"><rebind input="kb1_z"/></action>
  <action name="v_horn"><rebind input="kb1_h"/></action>
 </actionmap>
 <actionmap name="lights_controller">
  <action name="v_lights"><rebind input="kb1_l"/></action>
 </actionmap>
</ActionMaps>"#;

    #[test]
    fn reads_keyboard_taps_for_ships_only() {
        let b = Bindings::parse(XML);
        assert_eq!(b.key("v_flightready").unwrap().to_string(), "ralt+r");
        assert_eq!(b.key("v_lights").unwrap().to_string(), "l");
        assert_eq!(b.0.len(), 2, "{b:?}");
    }

    #[test]
    fn broken_files_never_panic() {
        for cut in 0..XML.len() {
            Bindings::parse(&XML[..cut]);
        }
        Bindings::parse("<action name=\"é<rebind input=\"kb1_é\"/>");
    }

    #[test]
    fn the_newest_client_folder_wins_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(newest_bindings_file(dir.path()), None);
        let file = |n: &str| {
            dir.path()
                .join(format!("user/client/{n}/Profiles/default/actionmaps.xml"))
        };
        for (n, age) in [("0", 100), ("1", 5)] {
            std::fs::create_dir_all(file(n).parent().unwrap()).unwrap();
            std::fs::write(file(n), XML).unwrap();
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            std::fs::File::options()
                .write(true)
                .open(file(n))
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        let found = newest_bindings_file(dir.path()).unwrap();
        assert!(found.starts_with(dir.path().join("user/client/1")));
        Bindings::read(&found).unwrap();
        assert_eq!(std::fs::read_to_string(found).unwrap(), XML);
    }
}
