//! The recovery checklist for one disconnect, built from what was at risk.
//!
//! These are general steps for after a server disconnect, not read from
//! the player's log; the screen says so. Each step names the ship,
//! contracts or place from the record where it has them. Nothing here
//! acts in the game: the player does every step themselves.

use crate::Disconnect;
use gc_parse::stability::{disconnect_category, Category};

/// One step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Stable key, for the ticks kept with the record.
    pub key: &'static str,
    pub text: String,
}

fn step(key: &'static str, text: impl Into<String>) -> Step {
    Step {
        key,
        text: text.into(),
    }
}

/// `HH:MM UTC` from a log time, or nothing.
pub fn clock(at: Option<&str>) -> Option<String> {
    let t = at?.get(11..16)?;
    Some(format!("{t} UTC"))
}

/// The steps, in the order to do them.
pub fn steps(d: &Disconnect) -> Vec<Step> {
    let r = &d.risk;
    let mut out = Vec::new();
    out.push(step(
        "relaunch",
        "Log back in, and note where you wake up: a station, your ship's bed, or a hospital.",
    ));
    if let Some(s) = &r.ship {
        let place = s
            .left_at_place
            .as_deref()
            .map(|p| format!(" The app last saw it left at {p}."))
            .unwrap_or_default();
        out.push(step(
            "ship",
            format!(
                "Check your {} at a ship terminal (the fleet list at any hangar or landing pad): \
                 is it stored, destroyed, or still out in the world?{place}",
                s.name
            ),
        ));
        out.push(step(
            "claim",
            format!(
                "If the {} shows as destroyed or can't be retrieved, make an insurance claim \
                 at the terminal before you plan the next run.",
                s.name
            ),
        ));
    }
    let scu = r.carrying_scu.unwrap_or(0);
    if scu > 0 {
        out.push(step(
            "cargo",
            format!(
                "About {scu} SCU (Standard Cargo Units) was aboard. If the ship is still where \
                 you left it, go back and check the hold; cargo can be gone if the ship comes \
                 back by claim."
            ),
        ));
    }
    if !r.contracts.is_empty() {
        let n = r.contracts.len();
        let what = if n == 1 {
            "the contract below is".to_string()
        } else {
            format!("each of the {n} contracts below is")
        };
        out.push(step(
            "contracts",
            format!("Open Contracts in your mobiGlas and check that {what} still accepted."),
        ));
    }
    if let Some(t) = &r.tracked {
        out.push(step("track", format!("Track your objective again: {t}.")));
    }
    if disconnect_category(&d.code) == Category::Crash {
        out.push(step(
            "crashes",
            "If it keeps crashing, the Stability tab shows how often this game build has crashed.",
        ));
    }
    let when = clock(d.at.as_deref())
        .map(|c| format!(" with the time ({c})"))
        .unwrap_or_default();
    out.push(step(
        "report",
        format!(
            "If you lost something, report it on the Issue Council, the bug site of Cloud \
             Imperium Games (CIG){when}."
        ),
    ));
    out
}
