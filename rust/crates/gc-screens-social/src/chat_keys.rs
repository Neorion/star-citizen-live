//! Person keys and direct-message channel keys (JS `functions/identity.js`
//! and `ChatManager.dmChannelKey`).
//!
//! The sidecar stores chat authors as x-only keys (64 hex) while the signed-in
//! identity and the presence list use compressed keys (`02`/`03` + 64 hex), so
//! keys are always compared through [`same_key`].

/// Lowercase x-only form of a compressed or x-only public key.
pub fn x_only(key: &str) -> Option<String> {
    let k = key.trim().to_ascii_lowercase();
    let k = k.strip_prefix("0x").unwrap_or(&k);
    let hex = |t: &str| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit());
    if hex(k) {
        return Some(k.to_string());
    }
    k.strip_prefix("02")
        .or_else(|| k.strip_prefix("03"))
        .filter(|t| hex(t))
        .map(str::to_string)
}

/// Same Fabric person, whichever form each key is in.
pub fn same_key(a: &str, b: &str) -> bool {
    matches!((x_only(a), x_only(b)), (Some(x), Some(y)) if x == y)
}

/// One key per person for lists: x-only for Fabric keys, `discord:<id>` (or
/// whatever was given) otherwise.
pub fn person_key(key: &str) -> String {
    x_only(key).unwrap_or_else(|| key.trim().to_string())
}

/// `discord:<user id>` → the id (a chat author, not a channel).
pub fn discord_user(key: &str) -> Option<&str> {
    let id = key.trim().strip_prefix("discord:")?.trim();
    (!id.is_empty()).then_some(id)
}

/// The channel for a direct conversation, as the sidecar builds it: both
/// x-only keys in order. `None` for a bad key or for yourself.
pub fn dm_key(me: &str, peer: &str) -> Option<String> {
    let (a, b) = (x_only(me)?, x_only(peer)?);
    if a == b {
        return None;
    }
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    Some(format!("dm:{lo}:{hi}"))
}

/// The other person in a `dm:<key>:<key>` channel.
pub fn dm_peer(channel: &str, me: &str) -> Option<String> {
    let (a, b) = channel.strip_prefix("dm:")?.split_once(':')?;
    if same_key(a, me) {
        Some(b.to_string())
    } else if same_key(b, me) {
        Some(a.to_string())
    } else {
        None
    }
}

/// Check a pasted public key; the error is shown as is.
pub fn pasted_key(text: &str, me: &str) -> Result<String, &'static str> {
    let t = text.trim();
    let Some(x) = x_only(t) else {
        return Err("That is not a public key. It is 66 characters: 02 or 03, then 64 of 0-9 a-f.");
    };
    if same_key(&x, me) {
        return Err("That is your own key.");
    }
    Ok(t.trim_start_matches("0x").to_ascii_lowercase())
}

/// Drop characters that can disguise text: control characters and the
/// invisible direction marks that can make `exe.txt` out of `txt.exe`.
pub fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !is_hidden(*c))
        .collect()
}

pub fn is_hidden(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{061c}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(prefix: &str, c: char) -> String {
        format!("{prefix}{}", c.to_string().repeat(64))
    }

    #[test]
    fn dm_key_is_the_same_from_both_sides_and_in_either_form() {
        let want = format!("dm:{}:{}", k("", 'a'), k("", 'b'));
        assert_eq!(dm_key(&k("02", 'a'), &k("03", 'b')), Some(want.clone()));
        assert_eq!(dm_key(&k("03", 'b'), &k("", 'a')), Some(want.clone()));
        assert_eq!(dm_key(&k("02", 'a'), &k("", 'a')), None, "not yourself");
        assert_eq!(dm_key(&k("02", 'a'), "zz"), None);
        assert_eq!(dm_peer(&want, &k("02", 'a')), Some(k("", 'b')));
        assert_eq!(dm_peer(&want, &k("02", 'c')), None);
    }

    #[test]
    fn pasted_keys_are_checked() {
        let me = k("02", 'a');
        assert_eq!(
            pasted_key(&format!("  {} \n", k("02", 'B')), &me),
            Ok(k("02", 'b'))
        );
        assert!(pasted_key("hello", &me).is_err());
        assert!(pasted_key(&k("04", 'b'), &me).is_err());
        assert!(pasted_key(&k("", 'a'), &me).is_err(), "own key");
    }

    #[test]
    fn plain_drops_direction_marks() {
        assert_eq!(plain("a\u{202e}txt.exe\n"), "atxt.exe");
    }
}
