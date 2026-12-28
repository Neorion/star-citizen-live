//! One key with its modifiers, and the scan codes the game listens to.

/// A keyboard scan code (set 1). `extended` keys carry the E0 prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scan {
    pub code: u16,
    pub extended: bool,
}

/// The game's modifier names with their scan codes.
const MODIFIERS: &[(&str, u16, bool)] = &[
    ("lctrl", 0x1D, false),
    ("rctrl", 0x1D, true),
    ("lalt", 0x38, false),
    ("ralt", 0x38, true),
    ("lshift", 0x2A, false),
    ("rshift", 0x36, false),
];

/// The game's key names with their scan codes, by position on a US keyboard.
const KEYS: &[(&str, u16, bool)] = &[
    ("escape", 0x01, false),
    ("1", 0x02, false),
    ("2", 0x03, false),
    ("3", 0x04, false),
    ("4", 0x05, false),
    ("5", 0x06, false),
    ("6", 0x07, false),
    ("7", 0x08, false),
    ("8", 0x09, false),
    ("9", 0x0A, false),
    ("0", 0x0B, false),
    ("minus", 0x0C, false),
    ("equals", 0x0D, false),
    ("backspace", 0x0E, false),
    ("tab", 0x0F, false),
    ("q", 0x10, false),
    ("w", 0x11, false),
    ("e", 0x12, false),
    ("r", 0x13, false),
    ("t", 0x14, false),
    ("y", 0x15, false),
    ("u", 0x16, false),
    ("i", 0x17, false),
    ("o", 0x18, false),
    ("p", 0x19, false),
    ("lbracket", 0x1A, false),
    ("rbracket", 0x1B, false),
    ("enter", 0x1C, false),
    ("a", 0x1E, false),
    ("s", 0x1F, false),
    ("d", 0x20, false),
    ("f", 0x21, false),
    ("g", 0x22, false),
    ("h", 0x23, false),
    ("j", 0x24, false),
    ("k", 0x25, false),
    ("l", 0x26, false),
    ("semicolon", 0x27, false),
    ("apostrophe", 0x28, false),
    ("tilde", 0x29, false),
    ("backslash", 0x2B, false),
    ("z", 0x2C, false),
    ("x", 0x2D, false),
    ("c", 0x2E, false),
    ("v", 0x2F, false),
    ("b", 0x30, false),
    ("n", 0x31, false),
    ("m", 0x32, false),
    ("comma", 0x33, false),
    ("period", 0x34, false),
    ("slash", 0x35, false),
    ("np_multiply", 0x37, false),
    ("space", 0x39, false),
    ("f1", 0x3B, false),
    ("f2", 0x3C, false),
    ("f3", 0x3D, false),
    ("f4", 0x3E, false),
    ("f5", 0x3F, false),
    ("f6", 0x40, false),
    ("f7", 0x41, false),
    ("f8", 0x42, false),
    ("f9", 0x43, false),
    ("f10", 0x44, false),
    ("f11", 0x57, false),
    ("f12", 0x58, false),
    ("np_7", 0x47, false),
    ("np_8", 0x48, false),
    ("np_9", 0x49, false),
    ("np_subtract", 0x4A, false),
    ("np_4", 0x4B, false),
    ("np_5", 0x4C, false),
    ("np_6", 0x4D, false),
    ("np_add", 0x4E, false),
    ("np_1", 0x4F, false),
    ("np_2", 0x50, false),
    ("np_3", 0x51, false),
    ("np_0", 0x52, false),
    ("np_period", 0x53, false),
    ("np_divide", 0x35, true),
    ("np_enter", 0x1C, true),
    ("home", 0x47, true),
    ("up", 0x48, true),
    ("pgup", 0x49, true),
    ("left", 0x4B, true),
    ("right", 0x4D, true),
    ("end", 0x4F, true),
    ("down", 0x50, true),
    ("pgdn", 0x51, true),
    ("insert", 0x52, true),
    ("delete", 0x53, true),
];

fn find(table: &'static [(&'static str, u16, bool)], name: &str) -> Option<(&'static str, Scan)> {
    table
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|&(n, code, extended)| (n, Scan { code, extended }))
}

/// One key, or a key with modifiers, or a modifier alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCombo {
    /// Names as the game writes them; the last one is the main key.
    names: Vec<&'static str>,
    scans: Vec<Scan>,
}

impl KeyCombo {
    /// Read the game's own form: `n`, `lalt+n`, `ralt`. `None` for a name
    /// this app doesn't know, or two main keys.
    pub fn parse(text: &str) -> Option<KeyCombo> {
        let text = text.trim().to_ascii_lowercase();
        let parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let (main, mods) = parts.split_last()?;
        let mut names = Vec::new();
        let mut scans = Vec::new();
        for m in mods {
            let (n, s) = find(MODIFIERS, m)?;
            if names.contains(&n) {
                return None;
            }
            names.push(n);
            scans.push(s);
        }
        let (n, s) = find(KEYS, main).or_else(|| find(MODIFIERS, main))?;
        if names.contains(&n) {
            return None;
        }
        names.push(n);
        scans.push(s);
        Some(KeyCombo { names, scans })
    }

    /// The scan codes in the order they go down.
    pub fn scans(&self) -> &[Scan] {
        &self.scans
    }

    /// For the player: `Left Alt + N`.
    pub fn label(&self) -> String {
        let nice = |n: &str| match n {
            "lctrl" => "Left Ctrl".to_string(),
            "rctrl" => "Right Ctrl".to_string(),
            "lalt" => "Left Alt".to_string(),
            "ralt" => "Right Alt".to_string(),
            "lshift" => "Left Shift".to_string(),
            "rshift" => "Right Shift".to_string(),
            "lbracket" => "[".to_string(),
            "rbracket" => "]".to_string(),
            "pgup" => "Page Up".to_string(),
            "pgdn" => "Page Down".to_string(),
            n => {
                let n = n.replacen("np_", "numpad ", 1);
                let mut c = n.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            }
        };
        let v: Vec<String> = self.names.iter().map(|n| nice(n)).collect();
        v.join(" + ")
    }
}

/// The game's own form, which [`KeyCombo::parse`] reads back.
impl std::fmt::Display for KeyCombo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.names.join("+"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_games_form() {
        let k = KeyCombo::parse("ralt+R").unwrap();
        assert_eq!(k.to_string(), "ralt+r");
        assert_eq!(k.label(), "Right Alt + R");
        let scan = |code, extended| Scan { code, extended };
        assert_eq!(k.scans(), &[scan(0x38, true), scan(0x13, false)]);
        assert_eq!(KeyCombo::parse("np_7").unwrap().label(), "Numpad 7");
        assert_eq!(KeyCombo::parse("lalt").unwrap().scans().len(), 1);
    }

    #[test]
    fn unknown_or_odd_keys_are_refused() {
        for bad in [
            "",
            " ",
            "+",
            "n+",
            "a+b",
            "lalt+lalt",
            "button3",
            "lwin+l",
            "mwheel_up",
        ] {
            assert_eq!(KeyCombo::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn no_two_keys_share_a_name_or_a_scan_code() {
        let all: Vec<_> = KEYS.iter().chain(MODIFIERS).collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.0, b.0);
                assert_ne!((a.1, a.2), (b.1, b.2), "{} and {}", a.0, b.0);
            }
        }
    }
}
