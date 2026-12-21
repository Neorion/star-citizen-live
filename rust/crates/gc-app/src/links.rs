//! `fabric:` links (upstream `main.js` `registerFabricProtocol`): Windows
//! starts this program with the link as its argument. When the app already
//! runs, the new copy leaves the link in `<data>/links` and exits; the
//! running one picks it up. A link only fills in a form: nothing is sent or
//! joined until the player presses a button there.
//!
//! The Electron app claims the scheme at every start. This one does so only
//! while Settings > General > "Open fabric: links with this app" is on.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

const DIR: &str = "links";
/// Windows limits a command line to 32,767 characters.
const MAX: usize = 32 * 1024;

/// A well-formed `fabric:` link: one word of URL characters.
pub fn valid(t: &str) -> Option<&str> {
    let t = t.trim();
    let scheme = t.get(..7)?;
    (scheme.eq_ignore_ascii_case("fabric:")
        && t.len() > 7
        && t.len() <= MAX
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b)))
    .then_some(t)
}

/// The link this program was started with.
pub fn from_args(args: &[String]) -> Option<String> {
    args.iter()
        .skip(1)
        .find_map(|a| valid(a))
        .map(str::to_string)
}

/// Held by the running app for its data folder; `Ok(None)` when another
/// copy holds it. The file stays; only the lock matters.
pub fn claim(data_dir: &Path) -> io::Result<Option<File>> {
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data_dir.join("running.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Leave a link for the running app.
pub fn leave(data_dir: &Path, link: &str) -> io::Result<()> {
    let dir = data_dir.join(DIR);
    fs::create_dir_all(&dir)?;
    let name = format!(
        "{}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros())
            .unwrap_or(0),
        std::process::id()
    );
    let tmp = dir.join(format!("{name}.tmp"));
    fs::write(&tmp, link)?;
    fs::rename(tmp, dir.join(format!("{name}.link")))
}

/// Take the links left so far, oldest first; each is returned once.
pub fn take(data_dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(data_dir.join(DIR)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "link"))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|p| {
            let small = fs::metadata(&p).is_ok_and(|m| m.len() <= MAX as u64);
            let text = small.then(|| fs::read_to_string(&p).ok()).flatten();
            fs::remove_file(&p).ok()?;
            valid(&text?).map(str::to_string)
        })
        .collect()
}

/// Make this program the player's `fabric:` handler, or stop being it.
/// Another program's claim is never removed. Windows only.
#[cfg(windows)]
pub fn set_handler(on: bool) {
    const KEY: &str = r"HKCU\Software\Classes\fabric";
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let ours = format!("\"{}\" \"%1\"", exe.display());
    let command = format!(r"{KEY}\shell\open\command");
    if on {
        reg(&["add", KEY, "/ve", "/d", "URL:fabric", "/f"]);
        reg(&["add", KEY, "/v", "URL Protocol", "/d", "", "/f"]);
        reg(&["add", &command, "/ve", "/d", &ours, "/f"]);
    } else if reg(&["query", &command, "/ve"]).contains(&ours) {
        reg(&["delete", KEY, "/f"]);
    }
}

#[cfg(windows)]
fn reg(args: &[&str]) -> String {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("reg")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub fn set_handler(_on: bool) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_fabric_links_are_taken() {
        assert_eq!(valid(" fabric:abc123 "), Some("fabric:abc123"));
        assert_eq!(valid("FABRIC:abc"), Some("FABRIC:abc"));
        for bad in [
            "fabric:",
            "https://example.test",
            "fabric:a b",
            "fabric:a\"b",
            "fabric:é",
            "é",
        ] {
            assert_eq!(valid(bad), None, "{bad}");
        }
        let args = ["app", "--x", "fabric:one"].map(String::from);
        assert_eq!(from_args(&args).as_deref(), Some("fabric:one"));
        assert_eq!(from_args(&args[..2]), None);
    }

    #[test]
    fn a_second_copy_hands_its_link_over() {
        let d = tempfile::tempdir().unwrap();
        let first = claim(d.path()).unwrap();
        assert!(first.is_some());
        assert!(claim(d.path()).unwrap().is_none());
        leave(d.path(), "fabric:one").unwrap();
        leave(d.path(), "fabric:two").unwrap();
        fs::write(d.path().join("links/zz.link"), "calc.exe").unwrap();
        assert_eq!(take(d.path()), ["fabric:one", "fabric:two"]);
        assert!(take(d.path()).is_empty(), "once, and junk is dropped");
        drop(first);
        assert!(claim(d.path()).unwrap().is_some());
    }
}
