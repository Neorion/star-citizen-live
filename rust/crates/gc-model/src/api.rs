//! The contract between the engine (gc-core) and the local HTTP server
//! (gc-server): the game-log routes of `docs/port-specs/server.md` section
//! 2.2. Each method returns the JSON body the JavaScript relay returns today
//! (same keys, same `type` field), so the existing web dashboard keeps
//! working against the Rust server.
//!
//! gc-core implements this trait; gc-server only routes and serializes.
//! Every other route (settings, catalogs, fleets, RSI, Fabric) is proxied to
//! the Node sidecar in v1.

use crate::BusMessage;
use serde_json::Value;
use std::sync::mpsc::Receiver;

/// An HTTP error with the JSON body the JS returns for it.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub body: Value,
}

impl ApiError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        ApiError {
            status,
            body: serde_json::json!({ "error": message.into() }),
        }
    }
}

pub type ApiResult = Result<Value, ApiError>;

/// Collections served at `P/<name>` (server.md row 24).
pub const COLLECTIONS: &[&str] = &[
    "activities",
    "players",
    "logins",
    "vehicles",
    "kills",
    "incaps",
    "deaths",
    "missionlog",
    "notifications",
    "messages",
];

/// Game-log routes. `P` = `/services/star-citizen`. Row numbers refer to
/// server.md section 2.2.
pub trait LocalApi: Send + Sync + 'static {
    /// Row 6, `GET P`.
    fn status(&self) -> ApiResult;
    /// Row 7, `GET P/monitor?limit=` (default 250, max 1000). Shape: server.md section 3.
    fn monitor(&self, limit: Option<usize>) -> ApiResult;
    /// Row 8, `GET P/feed?limit=` (default 400, max 2000).
    fn feed(&self, limit: Option<usize>) -> ApiResult;
    /// Row 9, `GET P/rules`: the parser table with JS-compatible patterns.
    fn rules(&self) -> ApiResult;
    /// Row 10, `GET P/missiongroups`.
    fn mission_groups(&self) -> ApiResult;
    /// Row 11, `GET P/combat`.
    fn combat(&self) -> ApiResult;
    /// Row 12, `GET P/analytics`.
    fn analytics(&self) -> ApiResult;
    /// Row 13, `GET P/corpus`.
    fn corpus(&self) -> ApiResult;
    /// Row 14, `POST P/corpus/sync`.
    fn corpus_sync(&self) -> ApiResult;
    /// Row 15, `POST P/corpus/import`.
    fn corpus_import(&self, body: &Value) -> ApiResult;
    /// Row 16, `POST P/corpus/remove`.
    fn corpus_remove(&self, body: &Value) -> ApiResult;
    /// Row 17, `GET P/fs?path=`: restricted to the user's home and game folders.
    fn fs_list(&self, path: &str) -> ApiResult;
    /// Row 18, `GET P/activity-tree`.
    fn activity_tree(&self) -> ApiResult;
    /// Row 20, `GET P/loginfo`.
    fn log_info(&self) -> ApiResult;
    /// Row 21, `GET P/logslice?start=&bytes=` (`start` None = tail).
    fn log_slice(&self, start: Option<u64>, bytes: Option<u64>) -> ApiResult;
    /// Row 22, `POST P/reparse`.
    fn reparse_start(&self) -> ApiResult;
    /// Row 23, `GET P/reparse`.
    fn reparse_status(&self) -> ApiResult;
    /// Row 24, `GET P/<name>` for a name in [`COLLECTIONS`]; `None` = 404.
    fn collection(&self, name: &str) -> Option<ApiResult>;
    /// Live updates for the new `GET P/events/stream` (server-sent events)
    /// and for the native window. Each call returns a new subscriber.
    fn subscribe(&self) -> Receiver<BusMessage>;
}
