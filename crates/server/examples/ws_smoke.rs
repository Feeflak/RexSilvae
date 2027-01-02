//! End-to-end protocol smoke test against a running server:
//!   cargo run -p rexsilvae-server --example ws_smoke -- 127.0.0.1:7979
//! Two scripted connections create/join a lobby, start, pass a round, and check
//! that both receive filtered state for round 2. (Test harness, not game AI.)

use futures_util::{SinkExt, StreamExt};
use rexsilvae_shared::protocol::{ClientMessage, ServerMessage};
use rexsilvae_shared::state::TurnAction;
use tokio_tungstenite::{connect_async, tungstenite::Message};

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn send(ws: &mut Ws, m: ClientMessage) {
    ws.send(Message::Text(serde_json::to_string(&m).unwrap().into())).await.unwrap();
}

async fn next(ws: &mut Ws) -> ServerMessage {
    loop {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next()).await.expect("timeout").unwrap().unwrap();
        if let Message::Text(t) = msg {
            return serde_json::from_str(&t).unwrap();
        }
    }
}

async fn until<F: Fn(&ServerMessage) -> bool>(ws: &mut Ws, f: F) -> ServerMessage {
    loop {
        let m = next(ws).await;
        if std::env::var("SMOKE_DEBUG").is_ok() {
            let dbg = format!("{m:?}");
            println!("  <- {}", &dbg[..dbg.len().min(160)]);
        }
        if let ServerMessage::Error(e) = &m {
            println!("  server error: {e}");
        }
        if f(&m) {
            return m;
        }
    }
}

#[tokio::main]
async fn main() {
    let addr = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:7979".into());
    let (mut a, _) = connect_async(format!("ws://{addr}/ws?lobby=NEW&name=Alice")).await.unwrap();
    let code = match until(&mut a, |m| matches!(m, ServerMessage::Welcome { .. })).await {
        ServerMessage::Welcome { lobby_code, assets, .. } => {
            println!("Alice created lobby {lobby_code} ({} action cards received)", assets.action_cards.len());
            lobby_code
        }
        _ => unreachable!(),
    };
    let (mut b, _) = connect_async(format!("ws://{addr}/ws?lobby={code}&name=Bob")).await.unwrap();
    until(&mut b, |m| matches!(m, ServerMessage::Welcome { player_id: 1, .. })).await;
    send(&mut a, ClientMessage::ChooseFaction("mole_guild".into())).await;
    until(&mut b, |m| matches!(m, ServerMessage::Lobby(l) if l.players[0].faction.is_some())).await;
    send(&mut b, ClientMessage::ChooseFaction("mole_guild".into())).await; // rejected: taken
    until(&mut b, |m| matches!(m, ServerMessage::Error(_))).await;
    send(&mut b, ClientMessage::ChooseFaction("cat_republic".into())).await;
    until(&mut a, |m| matches!(m, ServerMessage::Lobby(l) if l.players.len() == 2 && l.players[1].faction.is_some())).await;
    send(&mut a, ClientMessage::ChooseClass("grey_wolf".into())).await; // rejected: not a starting class
    until(&mut a, |m| matches!(m, ServerMessage::Error(_))).await;
    send(&mut a, ClientMessage::ChooseClass("rogue".into())).await;
    until(&mut a, |m| matches!(m, ServerMessage::Lobby(l) if l.players[0].class.as_deref() == Some("rogue"))).await;
    send(&mut b, ClientMessage::StartGame).await; // rejected: not host
    until(&mut b, |m| matches!(m, ServerMessage::Error(_))).await;
    send(&mut a, ClientMessage::StartGame).await;
    let s = until(&mut a, |m| matches!(m, ServerMessage::State(_))).await;
    if let ServerMessage::State(v) = s {
        println!("Game started: round {}, Alice hand {} cards, {} tiles", v.round, v.me.hand.len(), v.tiles.len());
        let hero = v.tiles.values().flat_map(|t| &t.heroes).find(|h| h.owner == rexsilvae_shared::types::Side::Player(0)).unwrap();
        assert_eq!(hero.config_id, "rogue");
        assert_eq!(hero.items.len(), 5);
        let item = hero.items[0].uid;
        send(&mut a, ClientMessage::MoveItem { item, hero: None }).await;
        until(&mut a, |m| matches!(m, ServerMessage::State(v) if v.me.stash.len() == 1)).await;
    }
    send(&mut a, ClientMessage::SubmitTurn(TurnAction::Pass)).await;
    send(&mut b, ClientMessage::SubmitTurn(TurnAction::Pass)).await;
    let s = until(&mut b, |m| matches!(m, ServerMessage::State(v) if v.round == 2)).await;
    if let ServerMessage::State(v) = s {
        println!("Bob sees round {} — hand {} cards, AP {}", v.round, v.me.hand.len(), v.players[1].resources.ap);
        assert_eq!(v.me.hand.len(), 5);
    }
    // Reconnect with the same name restores the seat.
    drop(a);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let (mut a2, _) = connect_async(format!("ws://{addr}/ws?lobby={code}&name=alice")).await.unwrap();
    until(&mut a2, |m| matches!(m, ServerMessage::Welcome { player_id: 0, .. })).await;
    println!("Alice reconnected to her seat. OK");
}
