//! Game actions the player starts, through the game's own action service.
//!
//! This is the only file that may call the service (tests/boundaries.rs). It
//! sends one documented action per call, only while the player's switch is on
//! and only if the game offers that action. Nothing is queued or retried: a
//! press that can't go out now is refused now.
//!
//! Licence, section 4: "Send only documented commands that the player
//! deliberately initiates." Telemetry never leads here.

use std::sync::mpsc::Sender;
use std::sync::Arc;

use sc_telemetry_client::stream::Receivers;
use sc_telemetry_client::{trigger_game_action, ClientError};
use sc_telemetry_proto::v1::TriggerGameActionStatus as Sdk;

use crate::Waker;

/// gRPC's number for "permission denied".
const PERMISSION_DENIED: i32 = 7;

/// What came of one press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionOutcome {
    /// The game took the action.
    Done,
    /// The app's own switch is off.
    SwitchedOff,
    /// Not connected to the game.
    NotConnected,
    /// The game doesn't offer this action.
    NotOffered,
    /// The action doesn't apply here (for example, not in the pilot seat).
    NotHere,
    /// Pressed again too soon.
    TooSoon,
    /// The game is blocking it: a menu, a cutscene, or you are down.
    Blocked,
    /// "Game Telemetry Actions" is off in the game's options.
    GameSwitchOff,
    /// The connection failed before the game answered. It may have acted.
    NoAnswer,
    /// The game said no without a reason.
    Failed,
}

impl ActionOutcome {
    /// What to tell the player.
    pub fn text(&self) -> &'static str {
        match self {
            ActionOutcome::Done => "done",
            ActionOutcome::SwitchedOff => "action buttons are off in Settings",
            ActionOutcome::NotConnected => "not connected to the game",
            ActionOutcome::NotOffered => "the game doesn't offer this action",
            ActionOutcome::NotHere => "not available from where you are",
            ActionOutcome::TooSoon => "too soon, try again",
            ActionOutcome::Blocked => "the game is blocking it (a menu or cutscene?)",
            ActionOutcome::GameSwitchOff => "turn on Game Telemetry Actions in the game's options",
            ActionOutcome::NoAnswer => "no answer; check the ship before pressing again",
            ActionOutcome::Failed => "the game refused",
        }
    }

    fn from_sdk(r: Result<Sdk, ClientError>) -> ActionOutcome {
        match r {
            Ok(Sdk::Ok) => ActionOutcome::Done,
            Ok(Sdk::UnknownAction) => ActionOutcome::NotOffered,
            Ok(Sdk::MapInactive) => ActionOutcome::NotHere,
            Ok(Sdk::RateLimited) => ActionOutcome::TooSoon,
            Ok(Sdk::Filtered) => ActionOutcome::Blocked,
            Ok(Sdk::Failed | Sdk::Unspecified | Sdk::HoldNotAllowed) => ActionOutcome::Failed,
            // The game's answer while its own actions option is off.
            Err(ClientError::Rpc(s)) if s.code() as i32 == PERMISSION_DENIED => {
                ActionOutcome::GameSwitchOff
            }
            Err(_) => ActionOutcome::NoAnswer,
        }
    }
}

/// The names of the actions the game offers on this connection.
pub(crate) fn offered(rx: &Receivers) -> Arc<[String]> {
    rx.actions
        .borrow()
        .iter()
        .flat_map(|list| list.iter())
        .map(|a| a.action_name.clone())
        .collect()
}

/// Send one press to the game on the running connection, and its outcome to
/// `reply`. Must run inside the reader's runtime.
pub(crate) fn press(
    rx: Option<&Receivers>,
    on: bool,
    name: String,
    reply: Sender<ActionOutcome>,
    waker: Waker,
) {
    let answer = move |o| {
        let _ = reply.send(o);
        waker();
    };
    if !on {
        return answer(ActionOutcome::SwitchedOff);
    }
    let Some(rx) = rx else {
        return answer(ActionOutcome::NotConnected);
    };
    let Some(link) = rx.channel.borrow().clone() else {
        return answer(ActionOutcome::NotConnected);
    };
    if !offered(rx).contains(&name) {
        return answer(ActionOutcome::NotOffered);
    }
    // Off the reader's loop, so a slow answer never holds up the numbers.
    tokio::spawn(async move {
        answer(ActionOutcome::from_sdk(
            trigger_game_action(&link, &name, None).await,
        ));
    });
}
