//! One parsed log line, as `functions/parser.js` `parseLine()` returns it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A parsed `Game.log` line.
///
/// The common fields are typed. Every kind-specific field (`missionId`,
/// `killer`, `destination`, ...) lives in `fields`, so a line round-trips to
/// exactly the JSON the JS produced. Typed accessors for each kind are added
/// in Wave 1 by gc-parse, without changing this shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedLine {
    /// 1-based line number in the source file. Golden files only; the JS
    /// `parseLine` does not set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Event kind, e.g. `player:death`. See [`kinds`].
    pub kind: String,
    /// `Notice`, `Error`, ... or `null` for lines without a bracketed channel.
    pub channel: Option<String>,
    /// The `<Tag>` after the channel, or `null`.
    pub tag: Option<String>,
    /// Raw log timestamp string, never reformatted.
    pub timestamp: Option<String>,
    /// The line as read.
    pub raw: String,
    /// The text after the tag.
    pub rest: String,
    /// Always `true` in the JS today (parse.md, "verified").
    pub verified: bool,
    /// Kind-specific fields, kept verbatim.
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

impl ParsedLine {
    /// A kind-specific string field, if present and a string.
    pub fn str_field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).and_then(Value::as_str)
    }
}

/// Every event kind the JS parser (`functions/parser.js`) can emit, generated
/// from its source. gc-parse must emit only these, plus any added together with
/// a golden file and a DECISIONS.md entry. Kinds marked `(no golden yet)` have
/// no fixture line exercising them; Wave 1 adds fixtures for them.
pub mod kinds {
    /// `character:status`
    pub const CHARACTER_STATUS: &str = "character:status";
    /// `comms:connection` (no golden yet)
    pub const COMMS_CONNECTION: &str = "comms:connection";
    /// `grpc:channel:create` (no golden yet)
    pub const GRPC_CHANNEL_CREATE: &str = "grpc:channel:create";
    /// `grpc:channel:reuse` (no golden yet)
    pub const GRPC_CHANNEL_REUSE: &str = "grpc:channel:reuse";
    /// `grpc:stream:start`
    pub const GRPC_STREAM_START: &str = "grpc:stream:start";
    /// `hud:notification`
    pub const HUD_NOTIFICATION: &str = "hud:notification";
    /// `hud:notification:update`
    pub const HUD_NOTIFICATION_UPDATE: &str = "hud:notification:update";
    /// `inventory:access:terminate`
    pub const INVENTORY_ACCESS_TERMINATE: &str = "inventory:access:terminate";
    /// `inventory:attachment`
    pub const INVENTORY_ATTACHMENT: &str = "inventory:attachment";
    /// `inventory:move:add` (no golden yet)
    pub const INVENTORY_MOVE_ADD: &str = "inventory:move:add";
    /// `inventory:personal`
    pub const INVENTORY_PERSONAL: &str = "inventory:personal";
    /// `inventory:player:request:complete`
    pub const INVENTORY_PLAYER_REQUEST_COMPLETE: &str = "inventory:player:request:complete";
    /// `inventory:query:api-elapsed`
    pub const INVENTORY_QUERY_API_ELAPSED: &str = "inventory:query:api-elapsed";
    /// `inventory:query:elapsed`
    pub const INVENTORY_QUERY_ELAPSED: &str = "inventory:query:elapsed";
    /// `inventory:query:start`
    pub const INVENTORY_QUERY_START: &str = "inventory:query:start";
    /// `inventory:request` (no golden yet)
    pub const INVENTORY_REQUEST: &str = "inventory:request";
    /// `inventory:request:completed`
    pub const INVENTORY_REQUEST_COMPLETED: &str = "inventory:request:completed";
    /// `inventory:request:processing` (no golden yet)
    pub const INVENTORY_REQUEST_PROCESSING: &str = "inventory:request:processing";
    /// `inventory:token`
    pub const INVENTORY_TOKEN: &str = "inventory:token";
    /// `inventory:ui:remove`
    pub const INVENTORY_UI_REMOVE: &str = "inventory:ui:remove";
    /// `kill`
    pub const KILL: &str = "kill";
    /// `log:notice`
    pub const LOG_NOTICE: &str = "log:notice";
    /// `log:raw`
    pub const LOG_RAW: &str = "log:raw";
    /// `mission:contract` (no golden yet)
    pub const MISSION_CONTRACT: &str = "mission:contract";
    /// `mission:end`
    pub const MISSION_END: &str = "mission:end";
    /// `mission:marker` (no golden yet)
    pub const MISSION_MARKER: &str = "mission:marker";
    /// `mission:notification` (no golden yet)
    pub const MISSION_NOTIFICATION: &str = "mission:notification";
    /// `mission:objective`
    pub const MISSION_OBJECTIVE: &str = "mission:objective";
    /// `mission:objective:marker`
    pub const MISSION_OBJECTIVE_MARKER: &str = "mission:objective:marker";
    /// `mission:objective:state` (no golden yet)
    pub const MISSION_OBJECTIVE_STATE: &str = "mission:objective:state";
    /// `mission:start`
    pub const MISSION_START: &str = "mission:start";
    /// `party:marker`
    pub const PARTY_MARKER: &str = "party:marker";
    /// `player:crimestat`
    pub const PLAYER_CRIMESTAT: &str = "player:crimestat";
    /// `player:death`
    pub const PLAYER_DEATH: &str = "player:death";
    /// `player:incap`
    pub const PLAYER_INCAP: &str = "player:incap";
    /// `player:login`
    pub const PLAYER_LOGIN: &str = "player:login";
    /// `quantum:arrive`
    pub const QUANTUM_ARRIVE: &str = "quantum:arrive";
    /// `quantum:route`
    pub const QUANTUM_ROUTE: &str = "quantum:route";
    /// `quantum:select`
    pub const QUANTUM_SELECT: &str = "quantum:select";
    /// `session:channel:connected` (no golden yet)
    pub const SESSION_CHANNEL_CONNECTED: &str = "session:channel:connected";
    /// `session:disconnect`
    pub const SESSION_DISCONNECT: &str = "session:disconnect";
    /// `session:gamemode` (no golden yet)
    pub const SESSION_GAMEMODE: &str = "session:gamemode";
    /// `session:level` (no golden yet)
    pub const SESSION_LEVEL: &str = "session:level";
    /// `session:start`
    pub const SESSION_START: &str = "session:start";
    /// `session:universe:register` (no golden yet)
    pub const SESSION_UNIVERSE_REGISTER: &str = "session:universe:register";
    /// `social:group-cache`
    pub const SOCIAL_GROUP_CACHE: &str = "social:group-cache";
    /// `social:player-instance` (no golden yet)
    pub const SOCIAL_PLAYER_INSTANCE: &str = "social:player-instance";
    /// `vehicle:control`
    pub const VEHICLE_CONTROL: &str = "vehicle:control";
    /// `vehicle:destroy` (no golden yet)
    pub const VEHICLE_DESTROY: &str = "vehicle:destroy";
    /// `vehicle:list:request`
    pub const VEHICLE_LIST_REQUEST: &str = "vehicle:list:request";
    /// `vehicle:list:result` (no golden yet)
    pub const VEHICLE_LIST_RESULT: &str = "vehicle:list:result";
    /// `vehicle:stow`
    pub const VEHICLE_STOW: &str = "vehicle:stow";

    /// All kinds above, for exhaustiveness checks in tests.
    pub const ALL: &[&str] = &[
        CHARACTER_STATUS,
        COMMS_CONNECTION,
        GRPC_CHANNEL_CREATE,
        GRPC_CHANNEL_REUSE,
        GRPC_STREAM_START,
        HUD_NOTIFICATION,
        HUD_NOTIFICATION_UPDATE,
        INVENTORY_ACCESS_TERMINATE,
        INVENTORY_ATTACHMENT,
        INVENTORY_MOVE_ADD,
        INVENTORY_PERSONAL,
        INVENTORY_PLAYER_REQUEST_COMPLETE,
        INVENTORY_QUERY_API_ELAPSED,
        INVENTORY_QUERY_ELAPSED,
        INVENTORY_QUERY_START,
        INVENTORY_REQUEST,
        INVENTORY_REQUEST_COMPLETED,
        INVENTORY_REQUEST_PROCESSING,
        INVENTORY_TOKEN,
        INVENTORY_UI_REMOVE,
        KILL,
        LOG_NOTICE,
        LOG_RAW,
        MISSION_CONTRACT,
        MISSION_END,
        MISSION_MARKER,
        MISSION_NOTIFICATION,
        MISSION_OBJECTIVE,
        MISSION_OBJECTIVE_MARKER,
        MISSION_OBJECTIVE_STATE,
        MISSION_START,
        PARTY_MARKER,
        PLAYER_CRIMESTAT,
        PLAYER_DEATH,
        PLAYER_INCAP,
        PLAYER_LOGIN,
        QUANTUM_ARRIVE,
        QUANTUM_ROUTE,
        QUANTUM_SELECT,
        SESSION_CHANNEL_CONNECTED,
        SESSION_DISCONNECT,
        SESSION_GAMEMODE,
        SESSION_LEVEL,
        SESSION_START,
        SESSION_UNIVERSE_REGISTER,
        SOCIAL_GROUP_CACHE,
        SOCIAL_PLAYER_INSTANCE,
        VEHICLE_CONTROL,
        VEHICLE_DESTROY,
        VEHICLE_LIST_REQUEST,
        VEHICLE_LIST_RESULT,
        VEHICLE_STOW,
    ];
}
