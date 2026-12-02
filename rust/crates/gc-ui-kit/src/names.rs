//! Display names for raw Game.log entity ids.
//!
//! Kill and death lines name NPCs and weapons by class id with a trailing
//! instance number, e.g. `PU_Human-NineTails-Gunner-Male-Light_01_5616254923321`
//! or `BEHR_LaserCannon_S5_9796670561043`. The instance number only tells one
//! spawn from another, so it is dropped (the JS does the same with
//! `/_\d{6,}$/` in `shipCatalog.js` and `presence.js`), and the class id is
//! turned into words the way `genericNameFromClassId` does. Display only: the
//! raw line stays available wherever the screen offers it.

/// Strip a trailing `_<6+ digits>` instance id (`/_\d{6,}$/`).
pub fn strip_instance_id(s: &str) -> &str {
    if let Some(i) = s.rfind('_') {
        let tail = &s[i + 1..];
        if i > 0 && tail.len() >= 6 && tail.bytes().all(|b| b.is_ascii_digit()) {
            return &s[..i];
        }
    }
    s
}

/// `LaserCannon` → `Laser Cannon` (`/([a-z])([A-Z])/g` → `$1 $2`).
fn split_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_lower = false;
    for c in s.chars() {
        if prev_lower && c.is_ascii_uppercase() {
            out.push(' ');
        }
        prev_lower = c.is_ascii_lowercase();
        out.push(c);
    }
    out
}

/// True when every char of `s` is an ASCII digit (and `s` is not empty).
fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A human NPC class (`PU_Human-<faction>-<role>-<sex>-<variant>`):
/// `Nine Tails Gunner (NPC)`.
fn npc_name(class: &str) -> Option<String> {
    let rest = class.strip_prefix("PU_Human-")?;
    let words: Vec<String> = rest
        .split('-')
        .filter(|p| !p.is_empty() && *p != "Male" && *p != "Female")
        // Variant tags such as `Light_01`, `Grunt_10`.
        .filter(|p| !p.rsplit_once('_').is_some_and(|(_, n)| digits(n)))
        .take(2)
        .map(|p| split_camel(&p.replace('_', " ")))
        .collect();
    if words.is_empty() {
        return None;
    }
    Some(format!("{} (NPC)", words.join(" ")))
}

/// Friendly name for one entity id. Anything that is not an instance-tagged
/// class id (a player handle, a plain word) comes back unchanged.
pub fn friendly_entity(id: &str) -> String {
    let class = strip_instance_id(id);
    if class.len() == id.len() || !class.contains('_') {
        return id.to_string();
    }
    if let Some(n) = npc_name(class) {
        return n;
    }
    // `^[A-Z]{2,5}_` manufacturer code, then the item: `BEHR_LaserCannon_S5`.
    let item = match class.split_once('_') {
        Some((mfr, rest))
            if (2..=5).contains(&mfr.len())
                && mfr.bytes().all(|b| b.is_ascii_uppercase())
                && !rest.is_empty() =>
        {
            rest
        }
        _ => class,
    };
    let words = split_camel(&item.replace('_', " "));
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        class.to_string()
    } else {
        words
    }
}

/// Replace every instance-tagged entity id inside free text with its
/// friendly name; all other text is kept as is.
pub fn friendly_text(line: &str) -> String {
    let is_id_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut out = String::with_capacity(line.len());
    let mut start: Option<usize> = None;
    for (i, c) in line.char_indices() {
        if is_id_char(c) {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            out.push_str(&friendly_entity(&line[s..i]));
            out.push(c);
        } else {
            out.push(c);
        }
    }
    if let Some(s) = start {
        out.push_str(&friendly_entity(&line[s..]));
    }
    drop_bracket_ids(&out)
}

/// Drop bare numeric entity ids in brackets, the other way the game prints
/// instance ids: `name [578314014802]` becomes `name`, and
/// `[695599289798 (PC2 ...` becomes `[(PC2 ...`. Shorter numbers stay.
fn drop_bracket_ids(line: &str) -> String {
    let b = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'[' {
            let digits = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
            let end = i + 1 + digits;
            if digits >= 6 && b.get(end) == Some(&b']') {
                if out.ends_with(' ') {
                    out.pop();
                }
                i = end + 1;
                continue;
            }
            if digits >= 6 && b.get(end) == Some(&b' ') {
                out.push('[');
                i = end + 1;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_bracketed_numeric_ids() {
        assert_eq!(
            friendly_text("platform 'Pad' [578314014802] found"),
            "platform 'Pad' found"
        );
        assert_eq!(
            friendly_text("Attachment [695599289798 (BEHR_PC2_Dual_S3_553658382053)"),
            "Attachment [(PC2 Dual S3)"
        );
        assert_eq!(friendly_text("frame [12345] ok"), "frame [12345] ok");
        assert_eq!(friendly_text("café [123456789]"), "café");
    }

    #[test]
    fn strips_trailing_instance_ids_only() {
        assert_eq!(
            strip_instance_id("BEHR_Pistol_S1_788041246662"),
            "BEHR_Pistol_S1"
        );
        assert_eq!(strip_instance_id("Light_01"), "Light_01");
        assert_eq!(strip_instance_id("TestPilot"), "TestPilot");
        assert_eq!(strip_instance_id("_1234567"), "_1234567");
    }

    #[test]
    fn names_npcs_and_weapons() {
        assert_eq!(
            friendly_entity("PU_Human-NineTails-Gunner-Male-Light_01_5616254923321"),
            "Nine Tails Gunner (NPC)"
        );
        assert_eq!(
            friendly_entity("PU_Human-NineTails-Grunt-Male-Grunt_10_423981698864"),
            "Nine Tails Grunt (NPC)"
        );
        assert_eq!(
            friendly_entity("BEHR_LaserCannon_S5_9796670561043"),
            "Laser Cannon S5"
        );
        assert_eq!(
            friendly_entity("GATS_BallisticGatling_Mounted_S1_583222709434"),
            "Ballistic Gatling Mounted S1"
        );
        assert_eq!(friendly_entity("BEHR_Pistol_S1_788041246662"), "Pistol S1");
    }

    #[test]
    fn leaves_handles_and_plain_words_alone() {
        for s in [
            "TestPilot",
            "Outlaw-Joe",
            "Test_Pilot",
            "Mission",
            "S1",
            "123456789",
        ] {
            assert_eq!(friendly_entity(s), s);
        }
    }

    #[test]
    fn rewrites_ids_inside_a_feed_line() {
        assert_eq!(
            friendly_text(
                "TestPilot killed PU_Human-NineTails-Gunner-Male-Light_01_5616254923321 \
                 with BEHR_LaserCannon_S5_9796670561043"
            ),
            "TestPilot killed Nine Tails Gunner (NPC) with Laser Cannon S5"
        );
        assert_eq!(
            friendly_text("TestPilot was killed by Outlaw-Joe (BEHR_Pistol_S1_266019202365)"),
            "TestPilot was killed by Outlaw-Joe (Pistol S1)"
        );
        assert_eq!(
            friendly_text("Quantum drive arrived"),
            "Quantum drive arrived"
        );
    }
}
