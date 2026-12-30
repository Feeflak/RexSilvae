//! WebSocket protocol between the Bevy client and the authoritative server.
//! Clients connect to `ws://HOST:PORT/ws?lobby=CODE&name=NAME` (`lobby=NEW`
//! creates a lobby). All messages are JSON.

use serde::{Deserialize, Serialize};

use crate::assets::AssetPack;
use crate::combat::HitAssignment;
use crate::state::{GameView, TurnAction};
use crate::types::Strategy;

pub const PROTOCOL_VERSION: u32 = 2;
pub const DEFAULT_PORT: u16 = 7979;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMessage {
    // Lobby
    ChooseFaction(String),
    UpdateSettings(LobbySettings),
    StartGame,
    // Board round
    SubmitTurn(TurnAction),
    RetractTurn,
    ChooseEventOption(usize),
    // Combat
    SubmitStrategy { army_id: u64, strategy: Strategy },
    SpinWheel(usize),
    AssignHits(HitAssignment),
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
