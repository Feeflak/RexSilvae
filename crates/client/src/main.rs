//! Rex Silvae — Bevy client.
//!
//!     rexsilvae-client [--server HOST:PORT] [--lobby CODE|NEW] [--name NAME]
//!
//! With --server and --name given the client connects immediately; otherwise a
//! connect screen asks for them. Env: REX_SERVER, REX_ASSETS.

// No console window next to the game in Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autopilot;
mod board;
mod camera;
mod card3d;
mod cards;
mod combat_ui;
mod connect;
mod gfx;
mod hud;
mod net;
mod panels;
mod play;
mod prefs;
mod stations;
mod theme;
mod wheel;

use std::sync::Arc;

use bevy::picking::events::PointerClick;
use bevy::picking::mesh_picking::MeshPickingPlugin;
use bevy::picking::pointer::PointerButton;
use bevy::prelude::*;
use bevy::window::WindowResolution;
use rexsilvae_shared::assets::AssetPack;
use rexsilvae_shared::protocol::{LobbyView, ServerMessage};
use rexsilvae_shared::state::GameView;
use rexsilvae_shared::types::{HexCoord, NotificationKind};

use crate::net::{Net, NetEvent};
use crate::theme::AssetsRoot;

/// Everything clickable carries a `UiAction`; clicks are resolved to the nearest
/// ancestor's action and broadcast as a message to the domain systems.
#[derive(Component, Message, Clone, Debug, PartialEq)]
pub enum UiAction {
    // Navigation
    Nav(View),
    // Connect / lobby
    FocusField(connect::Field),
    Connect { create: bool },
    ChooseFaction(String),
    ChooseClass(String),
    StartGame,
    Radius(i32),
    WinPoints(i32),
    Disconnect,
    // Board round
    HandCard(u64),
    Market(usize),
    Hero(u64),
    /// An item card: equip it, repair it, or let it take a hit.
    Item(u64),
    ToStash,
    Tile(HexCoord),
    PileCard(u64),
    Opponent(usize),
    Confirm,
    Cancel,
    Pass,
    Retract,
    EventOption(usize),
    ToggleLog,
    ToggleSettings,
    AnimSpeed(i32),
    HandHeight(i32),
    Graphics(gfx::GfxOption),
    // Combat
    PickAction { hero: u64, pick: combat_ui::Pick },
    SpinWheel,
    HideReport,
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum View {
    #[default]
    Overview,
    Map,
    Deck,
    Heroes,
    Market,
    Codex,
    Combat,
}

impl View {
    pub fn label(self) -> &'static str {
        match self {
            View::Overview => "Overview",
            View::Map => "Map",
            View::Deck => "Deck",
            View::Heroes => "Heroes",
            View::Market => "Market",
            View::Codex => "Combat Codex",
            View::Combat => "Battle",
        }
    }
    pub fn from_card(s: &str) -> Option<View> {
        match s {
            "map" => Some(View::Map),
            "deck" => Some(View::Deck),
            "hero" | "heroes" => Some(View::Heroes),
            "market" => Some(View::Market),
            "codex" => Some(View::Codex),
            _ => None,
        }
    }
}

#[derive(States, Default, Clone, Eq, PartialEq, Hash, Debug)]
pub enum Screen {
    #[default]
    Connect,
    Lobby,
    Game,
}

#[derive(Resource, Default)]
pub struct Client {
    pub assets: Option<Arc<AssetPack>>,
    pub me: usize,
    pub lobby_code: String,
    pub lobby: Option<LobbyView>,
    pub view: Option<GameView>,
    pub prev: Option<GameView>,
    /// Bumped whenever the server sends new state.
    pub version: u64,
    pub status: String,
    pub last_notification: u64,
}

impl Client {
    pub fn assets(&self) -> &AssetPack {
        self.assets.as_deref().expect("assets received")
    }
}

/// Bumped on local UI changes (selection, view) so panels rebuild.
#[derive(Resource, Default)]
pub struct UiVersion(pub u64);

#[derive(Message, Clone, Debug)]
pub struct Toast {
    pub kind: NotificationKind,
    pub text: String,
}

impl Toast {
    pub fn invalid(reason: impl Into<String>) -> Self {
        Toast { kind: NotificationKind::Invalid, text: format!("This action is invalid — {}", reason.into()) }
    }
    pub fn info(text: impl Into<String>) -> Self {
        Toast { kind: NotificationKind::Info, text: text.into() }
    }
}

/// Command-line / environment options.
#[derive(Resource, Clone, Debug)]
pub struct Args {
    pub server: String,
    pub lobby: String,
    pub name: String,
    pub autoconnect: bool,
}

#[cfg(target_arch = "wasm32")]
fn parse_args() -> Args {
    // In the browser the page URL carries everything: /play?lobby=CODE&name=NAME
    let window = web_sys::window().expect("window");
    let location = window.location();
    let host = location.host().unwrap_or_default();
    let search = location.search().unwrap_or_default();
    let params = web_sys::UrlSearchParams::new_with_str(&search).ok();
    let get = |k: &str| params.as_ref().and_then(|p| p.get(k)).unwrap_or_default();
    let name = get("name");
    Args { server: host, lobby: get("lobby"), autoconnect: !name.is_empty(), name }
}

/// Keep the page address pointing at the current seat, so that reloading or
/// bookmarking it comes back to the same game. `None` = not in a lobby.
#[cfg(target_arch = "wasm32")]
pub fn show_in_url(seat: Option<(&str, &str)>) {
    let update = || -> Option<()> {
        let window = web_sys::window()?;
        let location = window.location();
        let params = web_sys::UrlSearchParams::new_with_str(&location.search().ok()?).ok()?;
        match seat {
            Some((lobby, name)) => {
                params.set("lobby", lobby);
                params.set("name", name);
            }
            None => {
                params.delete("lobby");
                params.delete("name");
            }
        }
        let query = String::from(params.to_string());
        let path = location.pathname().ok()?;
        let url = if query.is_empty() { path } else { format!("{path}?{query}") };
        window.history().ok()?.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&url)).ok()
    };
    if update().is_none() {
        warn!("could not update the page address");
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn show_in_url(_seat: Option<(&str, &str)>) {}

#[cfg(not(target_arch = "wasm32"))]
fn parse_args() -> Args {
    let mut args = Args {
        server: std::env::var("REX_SERVER").unwrap_or_else(|_| format!("127.0.0.1:{}", rexsilvae_shared::protocol::DEFAULT_PORT)),
        lobby: String::new(),
        name: std::env::var("USER").map(|u| u.chars().take(12).collect()).unwrap_or_else(|_| "Player".into()),
        autoconnect: false,
    };
    let mut it = std::env::args().skip(1);
    let mut got_name = false;
    let mut got_server = false;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--server" | "-s" => {
                args.server = it.next().unwrap_or_default();
                got_server = true;
            }
            "--lobby" | "-l" => args.lobby = it.next().unwrap_or_default(),
            "--name" | "-n" => {
                args.name = it.next().unwrap_or_default();
                got_name = true;
            }
            "--help" | "-h" => {
                println!("rexsilvae-client [--server HOST:PORT] [--lobby CODE|NEW] [--name NAME]");
                std::process::exit(0);
            }
            _ => {}
        }
    }
    args.autoconnect = got_name && got_server;
    args
}

#[cfg(target_arch = "wasm32")]
fn assets_root() -> std::path::PathBuf {
    std::path::PathBuf::from("assets")
}

#[cfg(not(target_arch = "wasm32"))]
fn assets_root() -> std::path::PathBuf {
    let mut candidates = vec![rexsilvae_shared::state::default_assets_path()];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("assets"));
            candidates.push(dir.join("../../assets"));
        }
    }
    candidates
        .into_iter()
        .find(|p| p.join("rules.toml").exists())
        .and_then(|p| p.canonicalize().ok())
        .unwrap_or_else(|| std::path::PathBuf::from("assets"))
}

fn main() {
    let args = parse_args();
    let root = assets_root();
    App::new()
        .insert_resource(ClearColor(Color::srgb(0.06, 0.08, 0.06)))
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Rex Silvae".into(),
                        resolution: WindowResolution::new(1600, 920),
                        canvas: Some("#rex-silvae".into()),
                        fit_canvas_to_parent: true,
                        prevent_default_event_handling: true,
                        ..default()
                    }),
                    ..default()
                })
                .set(AssetPlugin {
                    file_path: root.to_string_lossy().to_string(),
                    meta_check: bevy::asset::AssetMetaCheck::Never,
                    ..default()
                }),
        )
        .add_plugins(MeshPickingPlugin)
        .init_state::<Screen>()
        .add_message::<UiAction>()
        .add_message::<Toast>()
        .insert_resource(AssetsRoot(root))
        .insert_resource(args)
        .init_resource::<Net>()
        .init_resource::<Client>()
        .init_resource::<UiVersion>()
        .init_resource::<theme::ArtCache>()
        .init_resource::<theme::PendingMipmaps>()
        .add_systems(PreStartup, theme::setup_theme)
        .add_systems(PreUpdate, net_system)
        .add_systems(Update, (resolve_clicks, theme::flash_system, theme::mipmap_textures, hover_brighten))
        .add_plugins((
            connect::ConnectPlugin,
            camera::CameraPlugin,
            board::BoardPlugin,
            hud::HudPlugin,
            panels::PanelsPlugin,
            combat_ui::CombatUiPlugin,
            wheel::WheelPlugin,
            play::PlayPlugin,
            card3d::Card3dPlugin,
            stations::StationsPlugin,
            autopilot::AutopilotPlugin,
            gfx::GfxPlugin,
        ))
        .run();
}

fn net_system(
    mut net: ResMut<Net>,
    mut client: ResMut<Client>,
    mut toasts: MessageWriter<Toast>,
    mut next: ResMut<NextState<Screen>>,
    screen: Res<State<Screen>>,
    form: Res<connect::ConnectForm>,
) {
    for ev in net.drain() {
        match ev {
            NetEvent::Message(msg) => match *msg {
                ServerMessage::Welcome { player_id, lobby_code, assets, .. } => {
                    let mut assets = *assets;
                    assets.reparse();
                    client.assets = Some(Arc::new(assets));
                    client.me = player_id;
                    client.lobby_code = lobby_code.clone();
                    show_in_url(Some((&lobby_code, form.name.trim())));
                    client.status = format!("Connected to lobby {lobby_code}");
                    client.last_notification = 0;
                }
                ServerMessage::Lobby(l) => {
                    client.lobby = Some(l);
                    client.version += 1;
                    if *screen.get() != Screen::Lobby {
                        next.set(Screen::Lobby);
                    }
                }
                ServerMessage::State(v) => {
                    let first = client.view.is_none();
                    if first {
                        // Don't replay the whole notification history on (re)connect.
                        client.last_notification = v.notifications.iter().map(|n| n.id).max().unwrap_or(0);
                    }
                    let old = client.view.take();
                    client.prev = old;
                    client.view = Some(*v);
                    client.version += 1;
                    if *screen.get() != Screen::Game {
                        next.set(Screen::Game);
                    }
                }
                ServerMessage::Error(e) => {
                    toasts.write(Toast::invalid(e));
                }
                ServerMessage::Pong => {}
            },
            NetEvent::Disconnected(reason) => {
                client.status = reason.clone();
                client.view = None;
                client.prev = None;
                client.lobby = None;
                toasts.write(Toast { kind: NotificationKind::Error, text: format!("Error — {reason}") });
                if *screen.get() != Screen::Connect {
                    next.set(Screen::Connect);
                }
            }
        }
    }
}

/// Camera drags must not count as clicks on the board.
#[derive(Resource, Default)]
pub struct DragGuard {
    pub dragged: bool,
}

fn resolve_clicks(
    mut clicks: MessageReader<PointerClick>,
    parents: Query<&ChildOf>,
    actions: Query<&UiAction>,
    ui_nodes: Query<(), With<Node>>,
    drag: Option<Res<DragGuard>>,
    mut out: MessageWriter<UiAction>,
) {
    let dragged = drag.is_some_and(|d| d.dragged);
    let mut done = false;
    for c in clicks.read() {
        if done || c.button != PointerButton::Primary {
            continue;
        }
        let is_ui = ui_nodes.contains(c.entity);
        if dragged && !is_ui {
            continue;
        }
        let mut e = c.entity;
        loop {
            if let Ok(a) = actions.get(e) {
                if *a != UiAction::None {
                    out.write(a.clone());
                }
                done = true;
                break;
            }
            match parents.get(e) {
                Ok(p) => e = p.parent(),
                Err(_) => break,
            }
        }
    }
}

/// Subtle brighten on hover for every `Hoverable` button.
fn hover_brighten(mut q: Query<(&bevy::picking::hover::Hovered, &mut BorderColor), (With<theme::Hoverable>, Changed<bevy::picking::hover::Hovered>)>) {
    for (h, mut b) in &mut q {
        *b = BorderColor::all(if h.get() { theme::GOLD } else { theme::with_alpha(theme::INK, 0.35) });
    }
}
