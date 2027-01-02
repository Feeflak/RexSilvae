//! Developer autopilot for visual checks (not game AI): scripted UI actions and
//! screenshots, driven by env vars.
//!
//!   REX_AUTOPLAN="2:nav:map;3:shot:map;4:hand:0;5:confirm;6:exit"
//!   REX_SHOTS=/tmp/shots   (screenshot directory)
//!
//! Actions: nav:<overview|map|deck|heroes|market|codex>, shot:<name>, hand:<i>,
//! card:<id>, market:<i>, confirm, cancel, pass, settings, tile:<q>,<r>, flagtile
//! and flaghero (first flashing one), item:<i> (of the stash, then of my heroes),
//! hero:<n> (my n-th hero), order:<action name|wait|retreat|done>, board:<n>
//! (target the n-th enemy), ally:<n>, spin, absorb, hide, faction:<id>, class:<id>,
//! start, exit.

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use rexsilvae_shared::types::{HexCoord, Side};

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
                    "heroes" => View::Heroes,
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
                out.write(UiAction::Market(arg.parse().unwrap_or(0)));
            }
            "item" => {
                if let Some(v) = &client.view {
                    let me = Side::Player(v.for_player);
                    let worn = v.tiles.values().flat_map(|t| &t.heroes).filter(|h| h.owner == me).flat_map(|h| &h.items);
                    if let Some(i) = v.me.stash.iter().chain(worn).nth(arg.parse().unwrap_or(0)) {
                        out.write(UiAction::Item(i.uid));
                    }
                }
            }
            "hero" => {
                if let Some(v) = &client.view {
                    if let Some((id, _)) = rexsilvae_shared::targeting::own_heroes(&v.tiles, v.for_player).get(arg.parse().unwrap_or(0)) {
                        out.write(UiAction::Hero(*id));
                    }
                }
            }
            "flagtile" => {
                if let Some(c) = hl.tiles.iter().min() {
                    out.write(UiAction::Tile(*c));
                }
            }
            "flaghero" => {
                if let Some(h) = hl.heroes.iter().min() {
                    out.write(UiAction::Hero(*h));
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
            // An action, by name, for the first hero of mine still waiting.
            "order" => {
                use crate::combat_ui::Pick;
                let Some((v, assets)) = client.view.as_ref().zip(client.assets.as_ref()) else { continue };
                let Some(hero) = v.combat.as_ref().and_then(|c| c.awaiting_me.first().copied()) else { continue };
                let pick = match arg {
                    "wait" => Some(Pick::Wait),
                    "retreat" => Some(Pick::Retreat),
                    "done" => Some(Pick::Done),
                    name => rexsilvae_shared::targeting::find_hero(&v.tiles, hero)
                        .and_then(|(_, h)| rexsilvae_shared::combat::available_actions(h, assets).into_iter().find(|(_, a)| a.name == name))
                        .map(|(source, _)| Pick::Action(source)),
                };
                match pick {
                    Some(pick) => {
                        out.write(UiAction::PickAction { hero, pick });
                    }
                    None => warn!("autopilot: no action {arg}"),
                }
            }
            // The n-th enemy or friend of the hero choosing a target.
            "board" | "ally" => {
                if let (Some(c), Ok(n)) = (client.view.as_ref().and_then(|v| v.combat.as_ref()), arg.parse::<usize>()) {
                    let side = c.awaiting_me.first().and_then(|h| c.fighters.iter().find(|f| f.hero == *h)).map(|f| f.side);
                    if let Some(f) = c.fighters.iter().filter(|f| (Some(f.side) == side) == (verb == "ally")).nth(n) {
                        out.write(UiAction::Hero(f.hero));
                    }
                }
            }
            "absorb" => {
                let view = client.view.as_ref();
                let hero = view.and_then(|v| v.combat.as_ref()).and_then(|c| c.absorb.as_ref().filter(|_| c.i_absorb)).map(|a| a.hero);
                let item = view.zip(hero).and_then(|(v, h)| rexsilvae_shared::targeting::find_hero(&v.tiles, h)).and_then(|(_, h)| h.items.iter().filter(|i| i.uses > 0).max_by_key(|i| i.uses));
                if let Some(i) = item {
                    out.write(UiAction::Item(i.uid));
                }
            }
            "spin" => {
                out.write(UiAction::SpinWheel);
            }
            "hide" => {
                out.write(UiAction::HideReport);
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
            "class" => {
                out.write(UiAction::ChooseClass(arg.to_string()));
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
