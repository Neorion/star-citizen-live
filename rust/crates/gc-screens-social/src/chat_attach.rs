//! Files in chat (JS `functions/chatAttachment.js`, `Chat.js`
//! `onFilePicked` / `renderAttachmentCard`).
//!
//! A message never carries the file. The sidecar keeps the file in its own
//! file list, marks it published, and sends the name, type, size and download
//! fee; what a reader gets is that listing. Saving therefore works for files
//! this computer already holds; for the rest the card says where the file is.
//!
//! Received files are only ever written to a folder the player picks, under a
//! cleaned name, never over an existing file, and never opened or run.
//! Images are not shown inline: the UI has no image loader.

use crate::chat_keys::{is_hidden, plain};
use crate::util::{enc, err_text, num, opt, p, s};
use gc_screen::{Action, Pending, PickKind, Remote};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

const WIRE_PREFIX: &str = "fabric-doc:";
/// The JS chat sets no limit of its own; this is the app's upload limit
/// (Files tab, and what the sidecar connection allows time for).
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// `ChatManager.MAX_BODY`: the sidecar cuts longer messages without a word.
pub const MAX_BODY: usize = 2000;
/// `HTLC_MINIMUM_SATS`: the sidecar raises any smaller non-zero fee to this.
pub const MIN_FEE_SATS: u64 = 716;

/// Ids for the file pickers of this screen.
const PICK_BASE: u64 = 0xc4a7_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub document_id: String,
    pub name: String,
    pub mime: String,
    pub size: Option<u64>,
    pub fee: u64,
}

fn parse_attachment(v: &Value) -> Option<Attachment> {
    let id = opt(v, "documentId").or_else(|| opt(v, "id"))?.trim();
    if id.is_empty() {
        return None;
    }
    Some(Attachment {
        document_id: id.to_string(),
        name: opt(v, "name").unwrap_or("file").to_string(),
        mime: plain(opt(v, "mime").unwrap_or("application/octet-stream")),
        size: v.get("size").and_then(Value::as_u64),
        fee: num(v, "purchasePriceSats"),
    })
}

/// Split a `fabric-doc:{…}\ncaption` body.
pub fn decode_wire(body: &str) -> (String, Option<Attachment>) {
    let Some(rest) = body.strip_prefix(WIRE_PREFIX) else {
        return (body.to_string(), None);
    };
    let (meta, caption) = rest.split_once('\n').unwrap_or((rest, ""));
    let att = serde_json::from_str::<Value>(meta)
        .ok()
        .and_then(|v| parse_attachment(&v));
    if att.is_none() && caption.is_empty() {
        return (body.to_string(), None);
    }
    (caption.to_string(), att)
}

/// The attachment of a chat message, if it has one.
pub fn attachment(m: &Value) -> Option<Attachment> {
    m.get("attachment")
        .and_then(parse_attachment)
        .or_else(|| decode_wire(s(m, "body")).1)
}

/// The text to show for a message: never the raw file line. Empty when the
/// message is only a file (the card shows its name).
pub fn caption(m: &Value) -> String {
    let (text, wired) = decode_wire(s(m, "body"));
    let att = m.get("attachment").and_then(parse_attachment).or(wired);
    match att {
        Some(a) if text.trim() == format!("📎 {}", a.name) => String::new(),
        _ => text,
    }
}

/// One line for previews and notifications.
pub fn preview(m: &Value) -> String {
    let c = caption(m);
    match attachment(m) {
        Some(a) if c.trim().is_empty() => format!("File: {}", safe_name(&a.name)),
        _ => c,
    }
}

/// A file name that is safe to show and to write: one path part, no
/// separators, reserved characters, hidden characters or device names, and
/// not over 120 characters (the extension is kept).
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control() && !is_hidden(*c))
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c => c,
        })
        .collect();
    let t = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let mut out = if t.chars().count() > 120 {
        match t.rsplit_once('.') {
            Some((stem, ext)) if ext.chars().count() <= 16 => {
                let keep = 119 - ext.chars().count();
                let stem: String = stem.chars().take(keep).collect();
                format!("{stem}.{ext}")
            }
            _ => t.chars().take(120).collect(),
        }
    } else {
        t.to_string()
    };
    if out.is_empty() {
        out = "file".into();
    }
    let stem = out.split('.').next().unwrap_or("").trim().to_uppercase();
    let numbered = |pre: &str| {
        stem.strip_prefix(pre)
            .is_some_and(|n| n.chars().count() == 1 && n != "0")
    };
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT")
    {
        out.insert(0, '_');
    }
    out
}

/// A file type that can run code when opened.
pub fn can_run(name: &str) -> bool {
    let ext = safe_name(name)
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    [
        "exe", "msi", "msix", "appx", "bat", "cmd", "com", "scr", "pif", "ps1", "psm1", "vbs",
        "vbe", "js", "jse", "wsf", "wsh", "hta", "jar", "lnk", "url", "reg", "dll", "cpl", "msc",
        "iso", "img", "vhd", "sh", "apk", "docm", "xlsm", "pptm", "html", "htm", "svg",
    ]
    .contains(&ext.as_str())
}

pub fn size_label(n: u64) -> String {
    if n < 1024 {
        format!("{n} bytes")
    } else if n < 1024 * 1024 {
        format!("{:.1} KiB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MiB", n as f64 / (1024.0 * 1024.0))
    }
}

/// The type the browser would fill in from the extension.
fn mime_for(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "csv" => "text/csv",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let at = |i: usize| u32::from(c.get(i).copied().unwrap_or(0));
        let n = (at(0) << 16) | (at(1) << 8) | at(2);
        for i in 0..4 {
            if i <= c.len() {
                out.push(B64[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn b64_decode(text: &str) -> Option<Vec<u8>> {
    let t = text.trim().trim_end_matches('=');
    let mut out = Vec::with_capacity(t.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in t.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (t.len() % 4 != 1).then_some(out)
}

/// A file read from disk, waiting for the player to press Send.
pub struct PendingFile {
    pub name: String,
    pub mime: &'static str,
    pub size: u64,
    b64: String,
}

impl PendingFile {
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "mime": self.mime,
            "size": self.size,
            "contentBase64": self.b64,
        })
    }
}

pub fn read_file(path: &str, limit: u64) -> Result<PendingFile, String> {
    let unreadable = |_| "Could not read that file.".to_string();
    let meta = std::fs::metadata(path).map_err(unreadable)?;
    if !meta.is_file() {
        return Err("Could not read that file.".into());
    }
    let too_big = || format!("That file is larger than {}.", size_label(limit));
    if meta.len() > limit {
        return Err(too_big());
    }
    let bytes = std::fs::read(path).map_err(unreadable)?;
    if bytes.len() as u64 > limit {
        return Err(too_big());
    }
    // The sidecar drops an empty file and sends the message without it.
    if bytes.is_empty() {
        return Err("That file is empty.".into());
    }
    let name = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "attachment".into());
    Ok(PendingFile {
        mime: mime_for(&name),
        size: bytes.len() as u64,
        b64: b64_encode(&bytes),
        name,
    })
}

/// Length of a message as the sidecar counts it (UTF-16 units, with the file
/// line in front when a file is attached).
pub fn body_len(text: &str, file: Option<&PendingFile>, fee: u64) -> usize {
    let len = |t: &str| t.encode_utf16().count();
    let Some(f) = file else {
        return len(text.trim());
    };
    let meta = json!({
        "kind": "DocumentPublish",
        "documentId": "0".repeat(64),
        "name": f.name,
        "mime": f.mime,
        "purchasePriceSats": fee,
        "sealed": fee > 0,
        "size": f.size,
    });
    let text = if text.trim().is_empty() {
        format!("📎 {}", f.name)
    } else {
        text.trim().to_string()
    };
    len(WIRE_PREFIX) + len(&meta.to_string()) + 1 + len(&text)
}

/// Write `bytes` as a new file in `dir`; an existing file is never replaced.
pub fn save_into(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let name = safe_name(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((a, b)) if !a.is_empty() => (a.to_string(), format!(".{b}")),
        _ => (name.clone(), String::new()),
    };
    for n in 0..1000 {
        let path = dir.join(if n == 0 {
            name.clone()
        } else {
            format!("{stem} ({n}){ext}")
        });
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path);
        let mut f = match made {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Could not save the file: {e}")),
        };
        if let Err(e) = f.write_all(bytes) {
            drop(f);
            let _ = std::fs::remove_file(&path);
            return Err(format!("Could not save the file: {e}"));
        }
        drop(f);
        mark_as_received(&path);
        return Ok(path);
    }
    Err("Could not save the file: too many files with that name.".into())
}

/// Tell Windows the file came from someone else, as a browser does, so it
/// warns before running it. Best effort.
#[cfg(windows)]
fn mark_as_received(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

#[cfg(not(windows))]
fn mark_as_received(_path: &Path) {}

fn in_background<T: Send + 'static>(
    ctx: &egui::Context,
    f: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(f());
        ctx.request_repaint();
    });
    rx
}

enum Step {
    Idle,
    /// Asking the sidecar whether this computer has the file.
    Fetch {
        name: String,
        req: Pending,
    },
    /// Decoding the answer off the UI thread.
    Decode {
        name: String,
        rx: Receiver<Option<Vec<u8>>>,
    },
    /// Waiting for the player to pick a folder.
    Folder {
        name: String,
        bytes: Vec<u8>,
        pick: u64,
    },
    Write(Receiver<Result<PathBuf, String>>),
}

/// Reads the file to send and saves received ones, all off the UI thread.
pub struct Files {
    next_pick: u64,
    attach_pick: Option<u64>,
    picked: Option<(u64, Option<String>)>,
    reading: Option<Receiver<Result<PendingFile, String>>>,
    step: Step,
}

impl Default for Files {
    fn default() -> Self {
        Files {
            next_pick: PICK_BASE,
            attach_pick: None,
            picked: None,
            reading: None,
            step: Step::Idle,
        }
    }
}

/// What came out of [`Files::pump`].
pub enum FileNews {
    Ready(PendingFile),
    Saved(PathBuf),
    Failed(String),
}

impl Files {
    fn pick(&mut self, actions: &mut Vec<Action>, kind: PickKind) -> u64 {
        self.next_pick += 1;
        actions.push(Action::Pick {
            id: self.next_pick,
            kind,
        });
        self.next_pick
    }

    /// Open the file picker for a file to send.
    pub fn choose(&mut self, actions: &mut Vec<Action>) {
        self.attach_pick = Some(self.pick(actions, PickKind::File));
    }
    pub fn reading(&self) -> bool {
        self.reading.is_some()
    }
    pub fn saving(&self) -> bool {
        !matches!(self.step, Step::Idle)
    }
    pub fn save(&mut self, remote: &Remote, a: &Attachment) {
        if !self.saving() {
            self.step = Step::Fetch {
                name: a.name.clone(),
                req: remote.get(&p(&format!("/documents/{}", enc(&a.document_id)))),
            };
        }
    }

    pub fn on_picked(&mut self, id: u64, paths: &[String]) {
        let saving = matches!(&self.step, Step::Folder { pick, .. } if *pick == id);
        if saving || self.attach_pick == Some(id) {
            self.picked = Some((id, paths.first().cloned()));
        }
    }

    /// Move everything along; call once per frame.
    pub fn pump(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) -> Option<FileNews> {
        if let Some((id, path)) = self.picked.take() {
            if self.attach_pick == Some(id) {
                self.attach_pick = None;
                if let Some(path) = path {
                    self.reading =
                        Some(in_background(ctx, move || read_file(&path, MAX_FILE_BYTES)));
                }
            } else if let Step::Folder { name, bytes, .. } =
                std::mem::replace(&mut self.step, Step::Idle)
            {
                // No folder picked: the player cancelled.
                if let Some(dir) = path {
                    self.step = Step::Write(in_background(ctx, move || {
                        save_into(Path::new(&dir), &name, &bytes)
                    }));
                }
            }
        }
        if let Some(r) = self.reading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.reading = None;
            return Some(match r {
                Ok(f) => FileNews::Ready(f),
                Err(e) => FileNews::Failed(e),
            });
        }
        match std::mem::replace(&mut self.step, Step::Idle) {
            Step::Fetch { name, mut req } => match req.take() {
                None => self.step = Step::Fetch { name, req },
                Some(Err(e)) if e.status == 404 => {
                    return Some(FileNews::Failed(NOT_HERE.to_string()))
                }
                Some(Err(e)) => return Some(FileNews::Failed(err_text(&e))),
                Some(Ok(mut v)) => {
                    let b64 = v
                        .pointer_mut("/data/document/contentBase64")
                        .map(Value::take);
                    match b64 {
                        Some(Value::String(t)) if !t.is_empty() => {
                            let rx = in_background(ctx, move || b64_decode(&t));
                            self.step = Step::Decode { name, rx };
                        }
                        _ => return Some(FileNews::Failed(NOT_HERE.to_string())),
                    }
                }
            },
            Step::Decode { name, rx } => match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => self.step = Step::Decode { name, rx },
                Ok(Some(bytes)) => {
                    let pick = self.pick(actions, PickKind::Folder);
                    self.step = Step::Folder { name, bytes, pick };
                }
                _ => return Some(FileNews::Failed("The file could not be read.".into())),
            },
            Step::Write(rx) => match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => self.step = Step::Write(rx),
                Ok(Ok(path)) => return Some(FileNews::Saved(path)),
                Ok(Err(e)) => return Some(FileNews::Failed(e)),
                Err(_) => return Some(FileNews::Failed("Could not save the file.".into())),
            },
            other => self.step = other,
        }
        None
    }
}

const NOT_HERE: &str =
    "This computer does not have that file. The message only lists it: the file is still with the sender, and chat cannot fetch it.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_escape_or_disguise() {
        assert_eq!(safe_name("..\\..\\evil \"x\".txt"), "evil _x_.txt");
        assert_eq!(safe_name("/etc/passwd"), "passwd");
        assert_eq!(safe_name("a.txt:hidden"), "a.txt_hidden");
        assert_eq!(safe_name("report\u{202e}fdp.exe"), "reportfdp.exe");
        assert!(can_run("report\u{202e}fdp.exe"));
        assert!(can_run("setup.EXE. "), "trailing dots are dropped first");
        assert!(!can_run("map.png"));
        for bad in ["", "..", ". .", "\u{0}\n"] {
            assert_eq!(safe_name(bad), "file");
        }
        assert_eq!(safe_name("con.txt"), "_con.txt");
        assert_eq!(safe_name("COM1"), "_COM1");
        assert_eq!(safe_name("common.txt"), "common.txt");
        let long = safe_name(&format!("{}.png", "x".repeat(300)));
        assert_eq!(long.chars().count(), 120);
        assert!(long.ends_with(".png"));
    }

    #[test]
    fn base64_round_trips() {
        for n in 0..10usize {
            let b: Vec<u8> = (0..n as u8).map(|i| i.wrapping_mul(97)).collect();
            assert_eq!(b64_decode(&b64_encode(&b)), Some(b));
        }
        assert_eq!(b64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(b64_decode("a*b"), None);
    }

    #[test]
    fn wire_line_is_never_shown() {
        let body = "fabric-doc:{\"documentId\":\"d1\",\"name\":\"map.png\",\"mime\":\"image/png\",\"purchasePriceSats\":716,\"size\":5}\nlook";
        let m = json!({ "body": body });
        assert_eq!(caption(&m), "look");
        let a = attachment(&m).unwrap();
        assert_eq!((a.name.as_str(), a.fee, a.size), ("map.png", 716, Some(5)));
        let only = json!({ "body": body.replace("look", "📎 map.png") });
        assert_eq!(caption(&only), "");
        assert_eq!(preview(&only), "File: map.png");
        assert_eq!(caption(&json!({"body": "plain"})), "plain");
    }

    #[test]
    fn reading_checks_size_and_saving_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("gc-chat-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.bin");
        std::fs::write(&big, [1u8; 11]).unwrap();
        let empty = dir.join("empty.bin");
        std::fs::write(&empty, []).unwrap();
        let path = |p: &PathBuf| p.to_string_lossy().to_string();
        assert!(read_file(&path(&big), 10).is_err_and(|e| e.contains("larger")));
        assert!(read_file(&path(&empty), 10).is_err_and(|e| e.contains("empty")));
        assert!(read_file(&path(&dir), 10).is_err());
        let ok = read_file(&path(&big), 11).ok().unwrap();
        assert_eq!((ok.name.as_str(), ok.size), ("big.bin", 11));

        let first = save_into(&dir, "..\\note.txt", b"one").unwrap();
        let second = save_into(&dir, "note.txt", b"two").unwrap();
        assert_eq!(first, dir.join("note.txt"));
        assert_eq!(second, dir.join("note (1).txt"));
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn body_length_counts_the_file_line() {
        assert_eq!(body_len(" hi ", None, 0), 2);
        let f = PendingFile {
            name: "a.txt".into(),
            mime: "text/plain",
            size: 5,
            b64: String::new(),
        };
        assert!(body_len("hi", Some(&f), 0) > 150);
    }
}
