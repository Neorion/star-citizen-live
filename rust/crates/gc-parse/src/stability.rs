//! Stability rules: the network-channel disconnect that carries the real
//! crash cause, the cause-to-category map, the crash detail in the reason
//! text, and the build header. Ported from the fork's
//! `feature/stability-session-health` (`app/parser.js`, commit 7b8aee0).
//!
//! Not part of [`crate::parse_line`]: the JS parser (and so the golden
//! files) has no rule for `<Channel Process Disconnection>`, and these
//! lines repeat every `<Channel Disconnected>` line, which the base parser
//! already turns into `session:disconnect` for the live feed. Callers
//! (gc-stability) apply these on top of a parsed line.
//!
//! What the fork verified on its own 4.7.x/4.8.x corpus (2,523 lines, 0
//! misses, 7 real crashes), carried here as its claim, not re-run:
//! `<Channel Process Disconnection>` is a strict superset of
//! `<Channel Disconnected>` and alone carries the crash cause `30013`;
//! `hostType="GameClient"` lines are a local echo of the same teardown;
//! the "after N minutes and M seconds" in a crash reason is a different
//! clock from `uptime_secs`.
//!
//! Privacy: the line also carries the player's nickname, GEID, session id,
//! node id and the server's address. None of them is captured.

use std::sync::LazyLock;

use gc_model::ParsedLine;
use regex::Regex;

use crate::translate;

/// The line's tag.
pub const PROCESS_DISCONNECTION_TAG: &str = "Channel Process Disconnection";

/// The cause code of a real client crash (GeneralSignal, SEGV).
pub const CRASH_CAUSE: &str = "30013";

/// One `<Channel Process Disconnection>` line, without any player or
/// network identifier.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessDisconnection {
    /// The game's own disconnect-reason code (stable across builds).
    pub cause: String,
    /// The human reason text (wording varies by build).
    pub reason: String,
    /// `Replicant` (the real channel) or `GameClient` (a local echo).
    pub host_type: String,
    /// The network channel's own uptime, when the line has one.
    pub uptime_secs: Option<f64>,
}

impl ProcessDisconnection {
    /// The real channel; `GameClient` lines echo the same teardown.
    pub fn is_replicant(&self) -> bool {
        self.host_type == "Replicant"
    }
}

static DISCONNECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&translate(
        r#"cause=(\d+) reason="([^"]*)".*?hostType="([^"]*)""#,
    ))
    .expect("disconnect regex")
});
static UPTIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&translate(r"\buptime_secs=([\d.]+)")).expect("uptime regex"));

/// The rule: a line tagged `<Channel Process Disconnection>` with a cause,
/// a reason and a host type.
pub fn process_disconnection(p: &ParsedLine) -> Option<ProcessDisconnection> {
    if p.tag.as_deref() != Some(PROCESS_DISCONNECTION_TAG) {
        return None;
    }
    let m = DISCONNECT.captures(&p.rest)?;
    let uptime_secs = UPTIME
        .captures(&p.rest)
        .and_then(|u| u[1].parse::<f64>().ok());
    Some(ProcessDisconnection {
        cause: m[1].to_string(),
        reason: m[2].to_string(),
        host_type: m[3].to_string(),
        uptime_secs,
    })
}

/// What a disconnect was, from its cause code alone (never the reason
/// text, which changes wording between builds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    /// `30013`: GeneralSignal / SEGV, a real client crash.
    Crash,
    /// `30016`: the player asked to disconnect.
    Voluntary,
    /// `30028`: removed for inactivity.
    Idle,
    /// `30000`: the channel timed out.
    Timeout,
    /// `30009`, `30015`, `64004`, `64008`: the server side (missing
    /// loadout, duplicate login, location resolution failed).
    Server,
    /// `30020`: all channels closed before the game shut down.
    Shutdown,
    /// `30010`: "Nub destroyed", a routine local channel close.
    Teardown,
    /// Any cause not in the map (never a guess).
    Other,
}

impl Category {
    pub const ALL: [Category; 8] = [
        Category::Crash,
        Category::Voluntary,
        Category::Idle,
        Category::Timeout,
        Category::Server,
        Category::Shutdown,
        Category::Teardown,
        Category::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Category::Crash => "crash",
            Category::Voluntary => "voluntary",
            Category::Idle => "idle",
            Category::Timeout => "timeout",
            Category::Server => "server",
            Category::Shutdown => "shutdown",
            Category::Teardown => "teardown",
            Category::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.as_str() == s)
    }

    /// Routine closes (teardown, shutdown): part of every normal session,
    /// not a sign of trouble.
    pub fn routine(self) -> bool {
        matches!(self, Category::Teardown | Category::Shutdown)
    }
}

/// `disconnectCategory(cause)` from the fork.
pub fn disconnect_category(cause: &str) -> Category {
    match cause {
        "30010" => Category::Teardown,
        "30020" => Category::Shutdown,
        "30016" => Category::Voluntary,
        "30028" => Category::Idle,
        "30000" => Category::Timeout,
        "30009" | "30015" | "64004" | "64008" => Category::Server,
        CRASH_CAUSE => Category::Crash,
        _ => Category::Other,
    }
}

/// The time to crash and the signal, from a crash's reason text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashDetail {
    /// "after N minutes and M seconds", in seconds (the game process's
    /// clock, not the channel's `uptime_secs`).
    pub uptime_secs: u64,
    /// The signal in the closing brackets, e.g. `SEGV_MAPERR: ...`.
    pub signal: String,
}

static CRASH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&translate(
        r"after (\d+) minutes and (\d+) seconds.*?\(([^)]+)\)\s*$",
    ))
    .expect("crash regex")
});

/// `crashDetail(reason)` from the fork.
pub fn crash_detail(reason: &str) -> Option<CrashDetail> {
    let m = CRASH.captures(reason)?;
    let min: u64 = m[1].parse().ok()?;
    let sec: u64 = m[2].parse().ok()?;
    Some(CrashDetail {
        uptime_secs: min * 60 + sec,
        signal: m[3].to_string(),
    })
}

/// A build header field near the top of every Game.log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildField {
    /// `FileVersion: 4.8.184.x`, the fork's per-build key.
    FileVersion,
    /// `Branch: sc-alpha-4.8.0`.
    Branch,
    /// `Changelist: 1234567`.
    Changelist,
}

/// The build field on a header line, from the same patterns as
/// `parseSessionInfo` ([`crate::session_info`]).
pub fn build_header(line: &str) -> Option<(BuildField, String)> {
    let (key, value) = crate::session_info(line)?;
    let field = match key {
        "fileVersion" => BuildField::FileVersion,
        "branch" => BuildField::Branch,
        "changelist" => BuildField::Changelist,
        _ => return None,
    };
    (!value.is_empty()).then_some((field, value))
}
