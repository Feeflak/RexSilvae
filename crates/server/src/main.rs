//! Rex Silvae authoritative server: LAN lobby website + WebSocket game server.
//!
//! Environment: REX_ASSETS (assets dir), REX_DATA (state files), REX_PORT, REX_BIND.
//! Each lobby's game state is saved atomically to `REX_DATA/lobby_<CODE>.toml`
//! after every transition and reloaded on restart (spec 2.2).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rexsilvae_shared::assets::AssetPack;
use rexsilvae_shared::protocol::{
    ClientMessage, DEFAULT_PORT, LobbyInfo, LobbyPlayer, LobbySettings, LobbyView, PROTOCOL_VERSION, ServerMessage,
};
use rexsilvae_shared::state::{GameState, Settings};
use rexsilvae_shared::types::Phase;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

type WsSender = mpsc::UnboundedSender<ServerMessage>;

/// How often each client is pinged, and how long it may stay silent before its
/// seat is freed (sleeping laptops and lost wifi never close the socket).
const PING_EVERY: Duration = Duration::from_secs(5);
const IDLE_TIMEOUT: Duration = Duration::from_secs(20);

struct Lobby {
    code: String,
    players: Vec<LobbyPlayerSlot>,
    settings: LobbySettings,
    state: Option<GameState>,
    /// connection id -> (player index, sender)
    conns: HashMap<u64, (usize, WsSender)>,
    state_path: PathBuf,
}

struct LobbyPlayerSlot {
    name: String,
    faction: Option<String>,
    class: Option<String>,
}

impl Lobby {
    fn connected(&self) -> Vec<bool> {
        (0..self.players.len()).map(|p| self.conns.values().any(|(q, _)| *q == p)).collect()
    }
}

struct Server {
    assets: Arc<AssetPack>,
    data_dir: PathBuf,
    lobbies: HashMap<String, Lobby>,
    next_conn: u64,
}

enum Event {
    Http { method: String, path: String, body: String, reply: oneshot::Sender<(u16, &'static str, String)> },
    WsOpen { lobby: String, name: String, sender: WsSender, reply: oneshot::Sender<Result<(String, u64), String>> },
    WsClose { lobby: String, conn: u64 },
    WsMsg { lobby: String, conn: u64, msg: ClientMessage },
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let assets_path = std::env::var("REX_ASSETS").map(PathBuf::from).unwrap_or_else(|_| rexsilvae_shared::state::default_assets_path());
    let data_dir = std::env::var("REX_DATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("data"));
    let port: u16 = std::env::var("REX_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(DEFAULT_PORT);
    let bind = std::env::var("REX_BIND").unwrap_or_else(|_| "0.0.0.0".to_string());

    let assets = AssetPack::load_from_dir(&assets_path)
        .map_err(|e| format!("failed to load assets from {}: {e}", assets_path.display()))?;
    std::fs::create_dir_all(&data_dir)?;
    let web_dir = std::env::var("REX_WEB").map(PathBuf::from).unwrap_or_else(|_| {
        let local = PathBuf::from("web");
        if local.exists() { local } else { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web") }
    });
    let _ = STATIC.set(StaticDirs { assets: assets_path.clone(), web: web_dir.clone() });
    if !web_dir.join("pkg/rexsilvae-client_bg.wasm").exists() {
        println!("Note: browser client not built yet — run tools/build_web.sh (serving {})", web_dir.display());
    }

    let listener = TcpListener::bind(format!("{bind}:{port}")).await?;
    println!("Rex Silvae server listening on http://{}", listener.local_addr()?);
    println!(
        "Assets: {} — {} factions, {} tiles, {} action cards, {} items, {} heroes, {} ruins, {} events",
        assets_path.display(),
        assets.factions.len(),
        assets.tiles.len(),
        assets.action_cards.len(),
        assets.items.len(),
        assets.heroes.len(),
        assets.ruins.len(),
        assets.events.len()
    );

    let mut server = Server { assets: Arc::new(assets), data_dir, lobbies: HashMap::new(), next_conn: 1 };
    server.load_saved_games();

    let (tx, mut rx) = mpsc::unbounded_channel::<Event>();
    loop {
        tokio::select! {
            Ok((stream, peer)) = listener.accept() => {
                let tx = tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle_connection(stream, tx).await {
                        eprintln!("connection error from {peer}: {e}");
                    }
                });
            }
            Some(event) = rx.recv() => server.handle(event),
        }
    }
}

// ---------------------------------------------------------------- transport

struct StaticDirs {
    assets: PathBuf,
    web: PathBuf,
}

static STATIC: std::sync::OnceLock<StaticDirs> = std::sync::OnceLock::new();

fn content_type(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript",
        "wasm" => "application/wasm",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "json" => "application/json",
        "toml" | "md" | "txt" => "text/plain; charset=utf-8",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        _ => "application/octet-stream",
    }
}

/// Resolve a static file under `root` (no path traversal).
fn static_file(root: &std::path::Path, rel: &str) -> Option<PathBuf> {
    let rel = url_decode(rel);
    if rel.split('/').any(|c| c == ".." || c.starts_with('.')) {
        return None;
    }
    let p = root.join(rel.trim_start_matches('/'));
    p.is_file().then_some(p)
}

async fn write_response(stream: &mut TcpStream, status: u16, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-cache\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.shutdown().await.ok();
    Ok(())
}

async fn handle_connection(stream: TcpStream, tx: mpsc::UnboundedSender<Event>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut buf = vec![0u8; 16384];
    let mut filled = 0;
    loop {
        let n = stream.peek(&mut buf[filled..]).await?;
        if n == 0 {
            return Ok(());
        }
        // `peek` returns everything buffered; stop once the header is complete.
        filled = n;
        if buf[..filled].windows(4).any(|w| w == b"\r\n\r\n") || filled >= buf.len() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let head = String::from_utf8_lossy(&buf[..filled]).to_string();
    let first = head.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();

    if path.starts_with("/ws") {
        let query = path.split_once('?').map(|(_, q)| q).unwrap_or("");
        let params: HashMap<String, String> =
            query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (url_decode(k), url_decode(v))).collect();
        let lobby = params.get("lobby").cloned().unwrap_or_default().trim().to_uppercase();
        let name = params.get("name").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Player".into());

        let ws = tokio_tungstenite::accept_async(stream).await?;
        let (mut sink, mut source) = ws.split();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<ServerMessage>();
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(Event::WsOpen { lobby, name, sender: out_tx, reply: reply_tx })?;
        let (code, conn) = match reply_rx.await? {
            Ok(v) => v,
            Err(e) => {
                sink.send(Message::Text(ServerMessage::Error(e).to_json()?.into())).await?;
                sink.close().await.ok();
                return Ok(());
            }
        };
        let reader = async {
            // Pongs count as traffic, so a healthy idle client never times out.
            while let Ok(Some(Ok(msg))) = tokio::time::timeout(IDLE_TIMEOUT, source.next()).await {
                match msg {
                    Message::Text(text) => match serde_json::from_str::<ClientMessage>(&text) {
                        Ok(msg) => {
                            if tx.send(Event::WsMsg { lobby: code.clone(), conn, msg }).is_err() {
                                break;
                            }
                        }
                        Err(e) => eprintln!("bad client message: {e}"),
                    },
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        };
        let writer = async {
            let mut ping = tokio::time::interval(PING_EVERY);
            loop {
                let msg = tokio::select! {
                    msg = out_rx.recv() => match msg.map(|m| m.to_json()) {
                        Some(Ok(json)) => Message::Text(json.into()),
                        _ => break,
                    },
                    _ = ping.tick() => Message::Ping(Default::default()),
                };
                if sink.send(msg).await.is_err() {
                    break;
                }
            }
        };
        // Whichever side fails first, the seat must be released.
        tokio::select! {
            _ = reader => {}
            _ = writer => {}
        }
        tx.send(Event::WsClose { lobby: code, conn })?;
        return Ok(());
    }

    // Static files: browser client, its page, and the game assets.
    if method == "GET" {
        let path_only = path.split('?').next().unwrap_or("/").to_string();
        let file = STATIC.get().and_then(|d| {
            if let Some(rest) = path_only.strip_prefix("/assets/") {
                static_file(&d.assets, rest)
            } else if let Some(rest) = path_only.strip_prefix("/pkg/") {
                static_file(&d.web.join("pkg"), rest)
            } else {
                None
            }
        });
        let page = match path_only.as_str() {
            "/play" | "/play.html" => Some(play_page()),
            _ => None,
        };
        if file.is_some() || page.is_some() || path_only.starts_with("/assets/") || path_only.starts_with("/pkg/") {
            let mut stream = stream;
            let mut consumed = vec![0u8; head.find("\r\n\r\n").map(|i| i + 4).unwrap_or(filled)];
            stream.read_exact(&mut consumed).await?;
            match (file, page) {
                (_, Some(html)) => write_response(&mut stream, 200, "text/html; charset=utf-8", html.as_bytes()).await?,
                (Some(f), _) => {
                    let data = tokio::fs::read(&f).await?;
                    write_response(&mut stream, 200, content_type(&f), &data).await?;
                }
                _ => write_response(&mut stream, 404, "text/plain", b"Not found").await?,
            }
            return Ok(());
        }
    }

    // Plain HTTP: consume header + body.
    let header_end = head.find("\r\n\r\n").map(|i| i + 4).unwrap_or(filled);
    let content_len: usize = head
        .lines()
        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse().ok()))
        .unwrap_or(0)
        .min(1 << 20);
    let mut stream = stream;
    let mut consumed = vec![0u8; header_end];
    stream.read_exact(&mut consumed).await?;
    let mut body = vec![0u8; content_len];
    stream.read_exact(&mut body).await?;
    let (reply_tx, reply_rx) = oneshot::channel();
    tx.send(Event::Http { method, path, body: String::from_utf8_lossy(&body).to_string(), reply: reply_tx })?;
    let (status, ctype, resp) = reply_rx.await?;
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{resp}",
        resp.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await.ok();
    Ok(())
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

// ------------------------------------------------------------------- server

impl Server {
    fn load_saved_games(&mut self) {
        let Ok(entries) = std::fs::read_dir(&self.data_dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            let Some(code) = stem.strip_prefix("lobby_") else { continue };
            if path.extension().is_none_or(|x| x != "toml") {
                continue;
            }
            match GameState::load_file(&path) {
                Ok(state) => {
                    let players = state
                        .players
                        .iter()
                        .map(|p| LobbyPlayerSlot { name: p.name.clone(), faction: Some(p.faction.clone()), class: Some(p.class.clone()) })
                        .collect();
                    let settings = LobbySettings {
                        map_radius: state.settings.map_radius,
                        win_points: state.settings.win_points,
                        animation_speed: state.settings.animation_speed,
                    };
                    println!("Resumed lobby {code} (round {}, {:?})", state.round, state.phase);
                    self.lobbies.insert(
                        code.to_string(),
                        Lobby { code: code.to_string(), players, settings, state: Some(state), conns: HashMap::new(), state_path: path.clone() },
                    );
                }
                Err(err) => eprintln!("could not load {}: {err}", path.display()),
            }
        }
    }

    fn new_lobby(&mut self) -> String {
        let code = new_lobby_code(&self.lobbies);
        let r = &self.assets.rules.settings;
        let lobby = Lobby {
            code: code.clone(),
            players: vec![],
            settings: LobbySettings { map_radius: r.map_radius, win_points: r.win_points, animation_speed: 1.0 },
            state: None,
            conns: HashMap::new(),
            state_path: self.data_dir.join(format!("lobby_{code}.toml")),
        };
        self.lobbies.insert(code.clone(), lobby);
        println!("Created lobby {code}");
        code
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Http { method, path, body, reply } => {
                let _ = reply.send(self.http_route(&method, &path, &body));
            }
            Event::WsOpen { lobby, name, sender, reply } => {
                let code = if lobby.is_empty() || lobby == "NEW" { self.new_lobby() } else { lobby };
                let result = self.join(&code, &name, sender);
                let _ = reply.send(result.map(|conn| (code.clone(), conn)));
                self.broadcast(&code);
            }
            Event::WsClose { lobby, conn } => {
                if let Some(l) = self.lobbies.get_mut(&lobby) {
                    l.conns.remove(&conn);
                }
                self.broadcast(&lobby);
            }
            Event::WsMsg { lobby, conn, msg } => self.on_message(&lobby, conn, msg),
        }
    }

    fn join(&mut self, code: &str, name: &str, sender: WsSender) -> Result<u64, String> {
        let conn = self.next_conn;
        self.next_conn += 1;
        let assets = self.assets.clone();
        let lobby = self.lobbies.get_mut(code).ok_or_else(|| format!("lobby {code} does not exist"))?;
        let player = match lobby.players.iter().position(|p| p.name.eq_ignore_ascii_case(name)) {
            Some(p) => {
                if lobby.conns.values().any(|(q, _)| *q == p) {
                    return Err(format!("“{name}” is already connected to lobby {code}"));
                }
                p
            }
            None => {
                if lobby.state.is_some() {
                    return Err("that game has already started — reconnect with your original name".into());
                }
                if lobby.players.len() >= 6 {
                    return Err("the lobby is full (6 players)".into());
                }
                lobby.players.push(LobbyPlayerSlot { name: name.to_string(), faction: None, class: None });
                lobby.players.len() - 1
            }
        };
        let _ = sender.send(ServerMessage::Welcome {
            player_id: player,
            lobby_code: code.to_string(),
            assets: Box::new((*assets).clone()),
            protocol: PROTOCOL_VERSION,
        });
        lobby.conns.insert(conn, (player, sender));
        println!("{name} joined lobby {code} as player {}", player + 1);
        Ok(conn)
    }

    fn on_message(&mut self, code: &str, conn: u64, msg: ClientMessage) {
        let assets = self.assets.clone();
        let Some(lobby) = self.lobbies.get_mut(code) else { return };
        let Some((player, sender)) = lobby.conns.get(&conn).cloned() else { return };
        let result: Result<(), String> = match msg {
            ClientMessage::Ping => {
                let _ = sender.send(ServerMessage::Pong);
                return;
            }
            ClientMessage::ChooseFaction(f) => {
                if lobby.state.is_some() {
                    Err("the game has already started".into())
                } else if !assets.factions.contains_key(&f) {
                    Err(format!("unknown faction {f}"))
                } else if lobby.players.iter().enumerate().any(|(i, p)| i != player && p.faction.as_deref() == Some(&f))
                    && lobby.players.len() <= assets.factions.len()
                {
                    Err("another player already leads that faction".into())
                } else {
                    lobby.players[player].faction = Some(f);
                    Ok(())
                }
            }
            ClientMessage::ChooseClass(c) => {
                if lobby.state.is_some() {
                    Err("the game has already started".into())
                } else if !assets.starter_classes().any(|(id, _)| *id == c) {
                    Err(format!("{c} is not a starting class"))
                } else {
                    lobby.players[player].class = Some(c);
                    Ok(())
                }
            }
            ClientMessage::UpdateSettings(s) => {
                if player != 0 {
                    Err("only the host can change settings".into())
                } else if lobby.state.is_some() {
                    Err("the game has already started".into())
                } else {
                    lobby.settings = LobbySettings {
                        map_radius: s.map_radius.clamp(2, 6),
                        win_points: s.win_points.clamp(1, 20),
                        animation_speed: s.animation_speed.clamp(0.0, 4.0),
                    };
                    Ok(())
                }
            }
            ClientMessage::StartGame => {
                if player != 0 {
                    Err("only the host can start the game".into())
                } else if lobby.state.is_some() {
                    Err("the game has already started".into())
                } else {
                    start_game(lobby, &assets);
                    Ok(())
                }
            }
            other => match lobby.state.as_mut() {
                None => Err("the game has not started yet".into()),
                Some(state) => match other {
                    ClientMessage::SubmitTurn(a) => state.submit_turn(player, a, &assets),
                    ClientMessage::RetractTurn => state.retract_turn(player),
                    ClientMessage::ChooseEventOption(i) => state.choose_event_option(player, i, &assets),
                    ClientMessage::MoveItem { item, hero } => state.move_item(player, item, hero, &assets),
                    ClientMessage::SubmitOrder { hero, order } => state.submit_order(player, hero, order, &assets),
                    ClientMessage::SpinWheel(i) => state.spin_wheel(player, i),
                    ClientMessage::ResolveStrike => state.resolve_strike(player, &assets),
                    ClientMessage::AbsorbHit { item } => state.absorb_hit(player, item, &assets),
                    _ => Ok(()),
                },
            },
        };
        if let Err(e) = result {
            let _ = sender.send(ServerMessage::Error(e));
        }
        if let Some(state) = &lobby.state {
            if let Err(e) = state.save_file(&lobby.state_path) {
                eprintln!("failed to save {}: {e}", lobby.state_path.display());
            }
        }
        self.broadcast(code);
    }

    fn broadcast(&self, code: &str) {
        let Some(lobby) = self.lobbies.get(code) else { return };
        let connected = lobby.connected();
        for (player, sender) in lobby.conns.values() {
            let msg = match &lobby.state {
                Some(state) => ServerMessage::State(Box::new(state.view_for(*player, &self.assets, &connected))),
                None => ServerMessage::Lobby(LobbyView {
                    code: lobby.code.clone(),
                    you: *player,
                    host: 0,
                    players: lobby
                        .players
                        .iter()
                        .enumerate()
                        .map(|(i, p)| LobbyPlayer { name: p.name.clone(), faction: p.faction.clone(), class: p.class.clone(), connected: connected[i] })
                        .collect(),
                    settings: lobby.settings.clone(),
                }),
            };
            let _ = sender.send(msg);
        }
    }

    fn lobby_infos(&self) -> Vec<LobbyInfo> {
        let mut out: Vec<LobbyInfo> = self
            .lobbies
            .values()
            .map(|l| LobbyInfo {
                code: l.code.clone(),
                host: l.players.first().map(|p| p.name.clone()).unwrap_or_else(|| "(empty)".into()),
                players: l.players.iter().map(|p| p.name.clone()).collect(),
                phase: match &l.state {
                    None => "Lobby".into(),
                    Some(s) => match s.phase {
                        Phase::Turn => format!("Round {} — turn {}", s.round, s.turn),
                        Phase::Combat => format!("Round {} — battle", s.round),
                        Phase::Finished => "Finished".into(),
                    },
                },
                round: l.state.as_ref().map(|s| s.round).unwrap_or(0),
                started: l.state.is_some(),
            })
            .collect();
        out.sort_by(|a, b| a.code.cmp(&b.code));
        out
    }

    fn http_route(&mut self, method: &str, path: &str, _body: &str) -> (u16, &'static str, String) {
        let path_only = path.split('?').next().unwrap_or("/");
        match (method, path_only) {
            ("GET", "/") => (200, "text/html; charset=utf-8", lobby_page()),
            ("GET", "/api/lobbies") => (200, "application/json", json!(self.lobby_infos()).to_string()),
            ("POST", "/api/lobbies") => {
                let code = self.new_lobby();
                (200, "application/json", json!({ "code": code }).to_string())
            }
            ("GET", p) if p.starts_with("/api/lobbies/") => {
                let code = p.trim_start_matches("/api/lobbies/").to_uppercase();
                match self.lobbies.get(&code) {
                    None => (404, "application/json", json!({"error": "no such lobby"}).to_string()),
                    Some(l) => {
                        let scores: Vec<Value> = l
                            .state
                            .as_ref()
                            .map(|s| s.players.iter().map(|p| json!({"name": p.name, "faction": p.faction, "points": p.win_points})).collect())
                            .unwrap_or_default();
                        (200, "application/json", json!({"code": code, "players": l.players.iter().map(|p| &p.name).collect::<Vec<_>>(), "scores": scores, "connected": l.connected()}).to_string())
                    }
                }
            }
            _ => (404, "text/plain", "Not found".into()),
        }
    }
}

fn start_game(lobby: &mut Lobby, assets: &AssetPack) {
    // Fill missing factions with unused ones (duplicates only if more players than factions).
    let all: Vec<String> = assets.factions.keys().cloned().collect();
    for i in 0..lobby.players.len() {
        if lobby.players[i].faction.is_none() {
            let used: Vec<String> = lobby.players.iter().filter_map(|p| p.faction.clone()).collect();
            let pick = all.iter().find(|f| !used.contains(f)).cloned().unwrap_or_else(|| all[i % all.len()].clone());
            lobby.players[i].faction = Some(pick);
        }
    }
    // Players who did not choose get different classes.
    let classes: Vec<String> = assets.starter_classes().map(|(id, _)| id.clone()).collect();
    for i in 0..lobby.players.len() {
        if lobby.players[i].class.is_none() {
            let used: Vec<String> = lobby.players.iter().filter_map(|p| p.class.clone()).collect();
            let pick = classes.iter().find(|c| !used.contains(c)).unwrap_or(&classes[i % classes.len()]).clone();
            lobby.players[i].class = Some(pick);
        }
    }
    let mut settings = Settings::from_rules(assets);
    settings.map_radius = lobby.settings.map_radius;
    settings.win_points = lobby.settings.win_points;
    settings.animation_speed = lobby.settings.animation_speed;
    let names = lobby.players.iter().map(|p| p.name.clone()).collect();
    let factions = lobby.players.iter().map(|p| p.faction.clone().unwrap()).collect();
    let classes = lobby.players.iter().map(|p| p.class.clone().unwrap()).collect();
    let state = GameState::new(settings, names, factions, classes, assets, rand_seed());
    if let Err(e) = state.save_file(&lobby.state_path) {
        eprintln!("failed to save {}: {e}", lobby.state_path.display());
    }
    println!("Lobby {} started with {} players", lobby.code, lobby.players.len());
    lobby.state = Some(state);
}

fn rand_seed() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    t ^ (std::process::id() as u64).rotate_left(32)
}

fn new_lobby_code(lobbies: &HashMap<String, Lobby>) -> String {
    const CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut seed = rand_seed();
    loop {
        let code: String = (0..4)
            .map(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                CHARS[((seed >> 33) as usize) % CHARS.len()] as char
            })
            .collect();
        if !lobbies.contains_key(&code) {
            return code;
        }
    }
}

fn web_client_built() -> bool {
    STATIC.get().is_some_and(|d| d.web.join("pkg/rexsilvae-client_bg.wasm").exists())
}

fn lobby_page() -> String {
    let built = web_client_built();
    let warning = if built {
        String::new()
    } else {
        r#"<div class="panel warn">The browser client has not been built on this server yet. Run <code>tools/build_web.sh</code> (inside <code>nix develop</code>) and reload.</div>"#.to_string()
    };
    LOBBY_HTML.replace("{{WARNING}}", &warning)
}

const LOBBY_HTML: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Rex Silvae</title>
<style>
:root{--bg:#18241c;--panel:#223328;--line:#3d5a45;--ink:#f3ecd8;--muted:#b9c4ad;--gold:#e8c87a;--green:#4f8a5b}
*{box-sizing:border-box}body{font-family:Georgia,'DejaVu Serif',serif;background:radial-gradient(circle at 50% 0,#29402f,var(--bg) 70%);color:var(--ink);margin:0;min-height:100vh}
main{max-width:920px;margin:0 auto;padding:2rem 1rem 4rem}
h1{font-size:2.8rem;margin:.2rem 0;color:var(--gold);letter-spacing:.04em}h1 small{display:block;font-size:1rem;color:var(--muted);letter-spacing:0;font-style:italic}
button,input{font:inherit;padding:.8rem 1.2rem;border-radius:12px;border:1px solid #7fa382;min-height:52px}
input{background:#0f1712;color:var(--ink);width:100%}
button{background:var(--green);color:#fff;cursor:pointer}button:hover{filter:brightness(1.15)}button.alt{background:#3e4f75}
.panel{background:var(--panel);border:1px solid var(--line);border-radius:16px;padding:1.2rem 1.4rem;margin:1rem 0;box-shadow:0 8px 24px #0005}
.warn{border-color:#a8663a;background:#3a2a1c}
.row{display:flex;gap:.8rem;flex-wrap:wrap;align-items:center;justify-content:space-between}
.grow{flex:1 1 220px}
code{background:#0f1712;padding:.2rem .5rem;border-radius:7px;color:var(--gold)}
.code{font-size:1.8rem;font-family:monospace;color:var(--gold);letter-spacing:.2em}
.muted{color:var(--muted)}.pill{display:inline-block;padding:.15rem .6rem;border-radius:999px;background:#0f1712;border:1px solid var(--line);margin:.1rem;font-size:.9rem}
</style></head><body><main>
<h1>🌲 Rex Silvae<small>Hold the Heartwood five times to be crowned King of the Forest</small></h1>
{{WARNING}}
<div class="panel">
  <div class="row">
    <div class="grow"><label class="muted">Your name</label><input id="name" maxlength="20" placeholder="e.g. Hazel"></div>
  </div>
  <div class="row" style="margin-top:1rem">
    <button onclick="createLobby()">Create a new game</button>
    <div class="row grow"><input id="code" class="grow" maxlength="6" placeholder="Lobby code" style="text-transform:uppercase"><button class="alt" onclick="joinCode()">Join</button></div>
  </div>
  <p class="muted">Everyone on the same network opens <code id="addr"></code> in a browser. Pick a faction and a hero in the game lobby; the host presses Start.</p>
</div>
<h2>Games on this server</h2><div id="list"></div>
</main>
<script>
const nameEl=document.getElementById('name');nameEl.value=localStorage.getItem('rexName')||'';
document.getElementById('addr').textContent=location.host;
const esc=s=>String(s).replace(/[&<>"]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
function needName(){const n=nameEl.value.trim();if(!n){nameEl.focus();nameEl.style.borderColor='#e74c3c';return null}localStorage.setItem('rexName',n);return n}
function play(code){const n=needName();if(!n)return;location.href='/play?lobby='+encodeURIComponent(code)+'&name='+encodeURIComponent(n)}
async function createLobby(){if(!needName())return;const r=await (await fetch('/api/lobbies',{method:'POST'})).json();play(r.code)}
function joinCode(){const c=document.getElementById('code').value.trim().toUpperCase();if(c)play(c)}
async function refresh(){try{const l=await (await fetch('/api/lobbies')).json();
document.getElementById('list').innerHTML=l.map(x=>`<div class="panel"><div class="row"><span class="code">${esc(x.code)}</span><span class="pill">${esc(x.phase)}</span>
<button onclick="play('${esc(x.code)}')">${x.started?'Rejoin':'Join'}</button></div>
<p>${x.players.length?x.players.map(p=>`<span class="pill">${esc(p)}</span>`).join(' '):'<span class="muted">Waiting for players…</span>'}</p>
${x.started?'<p class="muted">Already running — rejoin with your original name.</p>':''}</div>`).join('')||'<p class="muted">No games yet — create one!</p>';}catch(e){}}
refresh();setInterval(refresh,2500);
</script></body></html>"##;

fn play_page() -> String {
    r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,user-scalable=no">
<title>Rex Silvae</title>
<style>
html,body{margin:0;width:100%;height:100%;background:#0f1712;overflow:hidden;touch-action:none}
canvas{width:100%!important;height:100%!important;display:block;outline:none}
#loading{position:fixed;inset:0;display:flex;flex-direction:column;align-items:center;justify-content:center;color:#e8c87a;font:1.6rem Georgia,serif;gap:1rem;pointer-events:none}
#loading small{color:#b9c4ad;font-size:1rem}
</style></head><body>
<div id="loading">🌲 Growing the forest…<small>loading the game (first visit can take a moment)</small></div>
<canvas id="rex-silvae"></canvas>
<script type="module">
import init from './pkg/rexsilvae-client.js';
const hide=()=>{const l=document.getElementById('loading');if(l)l.remove()};
const obs=new ResizeObserver(()=>{});obs.observe(document.body);
setTimeout(hide,15000);
init().then(hide).catch(e=>{
  if(String(e).includes('Using exceptions for control flow')){hide();return}
  document.getElementById('loading').innerHTML='Could not start the game:<small>'+e+'</small>';
});
</script></body></html>"##
        .to_string()
}
