//! WebSocket protocol between the Bevy client and the authoritative server.
//! Clients connect to `ws://HOST:PORT/ws?lobby=CODE&name=NAME` (`lobby=NEW`
//! creates a lobby). All messages are JSON.

use serde::{Deserialize, Serialize};

use crate::assets::AssetPack;
use crate::combat::Order;
use crate::state::{GameView, TurnAction};

pub const PROTOCOL_VERSION: u32 = 3;
pub const DEFAULT_PORT: u16 = 7979;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMessage {
    // Lobby
    ChooseFaction(String),
    /// Class of the player's first hero.
    ChooseClass(String),
    UpdateSettings(LobbySettings),
    StartGame,
    // Board round
    SubmitTurn(TurnAction),
    RetractTurn,
    ChooseEventOption(usize),
    /// Give an item to one of your heroes, or (`None`) put it in the stash.
    /// Free, and possible at any time during the board round.
    MoveItem { item: u64, hero: Option<u64> },
    // Combat
    SubmitOrder { hero: u64, order: Order },
    SpinWheel(usize),
    /// Every wheel has stopped: apply the strike.
    ResolveStrike,
    /// Redirect the lethal hit onto this item.
    AbsorbHit { item: u64 },
    Ping,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMessage {
    Welcome { player_id: usize, lobby_code: String, assets: Box<AssetPack>, protocol: u32 },
    Lobby(LobbyView),
    State(Box<GameView>),
    Error(String),
    Pong,
}

impl ServerMessage {
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LobbySettings {
    pub map_radius: i32,
    pub win_points: u32,
    pub animation_speed: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LobbyPlayer {
    pub name: String,
    pub faction: Option<String>,
    pub class: Option<String>,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LobbyView {
    pub code: String,
    pub you: usize,
    pub host: usize,
    pub players: Vec<LobbyPlayer>,
    pub settings: LobbySettings,
}

/// Summary used by the LAN website.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LobbyInfo {
    pub code: String,
    pub host: String,
    pub players: Vec<String>,
    pub phase: String,
    pub round: u32,
    pub started: bool,
}
