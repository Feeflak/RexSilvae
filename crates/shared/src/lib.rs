//! Rex Silvae shared crate: asset schemas, authoritative rules engine, combat
//! and the client/server protocol. The server owns a `GameState`; clients only
//! ever see a filtered `GameView`.
pub mod assets;
pub mod combat;
pub mod hex;
pub mod map_gen;
pub mod protocol;
pub mod rules;
pub mod state;
pub mod targeting;
pub mod types;
pub mod ui_config;
