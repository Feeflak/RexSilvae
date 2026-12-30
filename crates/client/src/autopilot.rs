//! Developer autopilot for visual checks (not game AI): scripted UI actions and
//! screenshots, driven by env vars.
//!
//!   REX_AUTOPLAN="2:nav:map;3:shot:map;4:hand:0;5:confirm;6:exit"
//!   REX_SHOTS=/tmp/shots   (screenshot directory)
//!
//! Actions: nav:<overview|map|deck|army|market|codex>, shot:<name>, hand:<i>,
//! confirm, cancel, pass, settings, tile:<q>,<r>, flagtile (first flashing tile),
//! order:<attack|ambush|defend|regroup|retreat>, spin, auto (assign hits), hits (confirm
//! them), board:<n> (target the n-th enemy), exit.

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use rexsilvae_shared::types::HexCoord;

use crate::board::Highlights;
use crate::{Client, UiAction, View};

#[derive(Resource)]
struct Plan {
    steps: Vec<(f32, String)>,
    dir: String,
    start: Option<f32>,
}

pub struct AutopilotPlugin;

impl Plugin for AutopilotPlugin {
    fn build(&self, app: &mut App) {
        let Some(spec) = plan_source() else { return };
        let steps = spec
            .split(';')
            .filter_map(|s| s.split_once(':').map(|(t, a)| (t.trim().parse::<f32>().unwrap_or(0.0), a.trim().to_string())))
            .collect();
        let dir = std::env::var("REX_SHOTS").unwrap_or_else(|_| ".".into());
        app.insert_resource(Plan { steps, dir, start: None }).add_systems(Update, run_plan);
    }
}

fn run_plan(
    mut commands: Commands,
    time: Res<Time>,
    mut plan: ResMut<Plan>,
    client: Res<Client>,
    hl: Res<Highlights>,
    mut out: MessageWriter<UiAction>,
    mut exit: MessageWriter<AppExit>,
) {
    // The clock starts once game state arrives.
    if client.view.is_none() && client.lobby.is_none() {
        return;
    }
    let now = time.elapsed_secs();
    let start = *plan.start.get_or_insert(now);
    let t = now - start;
    while plan.steps.first().is_some_and(|(at, _)| *at <= t) {
        let (_, a) = plan.steps.remove(0);
        let (verb, arg) = a.split_once(':').unwrap_or((a.as_str(), ""));
        match verb {
            "nav" => {
                let v = match arg {
                    "map" => View::Map,
                    "deck" => View::Deck,
                    "army" => View::Army,
                    "market" => View::Market,
                    "codex" => View::Codex,
                    _ => View::Overview,
                };
                out.write(UiAction::Nav(v));
            }
            "shot" => {
                let path = format!("{}/{}.png", plan.dir, arg);
                commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
            }
            "hand" => {
                if let (Some(v), Ok(i)) = (&client.view, arg.parse::<usize>()) {
                    if let Some(c) = v.me.hand.get(i) {
                        out.write(UiAction::HandCard(c.uid));
                    }
                }
            }
            "card" => {
                if let Some(v) = &client.view {
                    if let Some(c) = v.me.hand.iter().find(|c| c.config_id == arg) {
                        out.write(UiAction::HandCard(c.uid));
                    }
                }
            }
            "market" => {
                if let Some((k, i)) = arg.split_once(',') {
                    if let (Some(kind), Ok(i)) = (rexsilvae_shared::types::CardKind::parse(k), i.parse()) {
                        out.write(UiAction::Market(kind, i));
                    }
                }
            }
            "flagtile" => {
                if let Some(c) = hl.tiles.iter().min() {
                    out.write(UiAction::Tile(*c));
                }
            }
            "flagarmy" => {
                if let Some(a) = hl.armies.iter().min() {
                    out.write(UiAction::Army(*a));
                }
            }
            "tile" => {
                if let Some((q, r)) = arg.split_once(',') {
                    if let (Ok(q), Ok(r)) = (q.parse(), r.parse()) {
                        out.write(UiAction::Tile(HexCoord::new(q, r)));
                    }
                }
            }
            "event" => {
                out.write(UiAction::EventOption(arg.parse().unwrap_or(0)));
            }
            "confirm" => {
                out.write(UiAction::Confirm);
            }
            "cancel" => {
                out.write(UiAction::Cancel);
            }
            // Order card for the first army of mine still waiting.
            "order" => {
                use crate::combat_ui::StratKind;
                let army = client.view.as_ref().and_then(|v| v.combat.as_ref()).and_then(|c| c.awaiting_me.first().copied());
                let kind = match arg {
                    "attack" => StratKind::Attack,
                    "ambush" => StratKind::Ambush,
                    "regroup" => StratKind::Regroup,
                    "retreat" => StratKind::Retreat,
                    _ => StratKind::Defense,
                };
                if let Some(army) = army {
                    out.write(UiAction::StrategyPick { army, kind });
                }
            }
            // The n-th enemy army of the one picking a target.
            "board" => {
                if let (Some(c), Ok(n)) = (client.view.as_ref().and_then(|v| v.combat.as_ref()), arg.parse::<usize>()) {
                    let side = c.awaiting_me.first().and_then(|a| c.orders.iter().find(|o| o.army == *a)).map(|o| o.side);
                    if let Some(o) = c.orders.iter().filter(|o| Some(o.side) != side).nth(n) {
                        out.write(UiAction::Army(o.army));
                    }
                }
            }
            "spin" => {
                out.write(UiAction::SpinWheel);
            }
            "auto" => {
                out.write(UiAction::HitAuto);
            }
            "hide" => {
                out.write(UiAction::HideReport);
            }
            "hits" => {
                out.write(UiAction::HitConfirm);
            }
            "settings" => {
                out.write(UiAction::ToggleSettings);
            }
            "pass" => {
                out.write(UiAction::Pass);
            }
            "faction" => {
                out.write(UiAction::ChooseFaction(arg.to_string()));
            }
            "start" => {
                out.write(UiAction::StartGame);
            }
            "exit" => {
                exit.write(AppExit::Success);
            }
            _ => warn!("autopilot: unknown action {a}"),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn plan_source() -> Option<String> {
    std::env::var("REX_AUTOPLAN").ok()
}

/// Browser builds read the plan from the page URL (`&autoplan=...`).
#[cfg(target_arch = "wasm32")]
fn plan_source() -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    web_sys::UrlSearchParams::new_with_str(&search).ok()?.get("autoplan")
}
