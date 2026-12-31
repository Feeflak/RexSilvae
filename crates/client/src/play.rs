//! Playing a card: pick it, then pick each required target (market card, army,
//! tile, hand cards, opponent). Only valid targets flash; the camera moves to the
//! view the step needs.

use bevy::prelude::*;
use rexsilvae_shared::assets::{AssetPack, CardPick, TileTarget, market_targets};
use rexsilvae_shared::protocol::ClientMessage;
use rexsilvae_shared::state::{GameView, MarketPick, PlayAction, TurnAction};
use rexsilvae_shared::targeting;
use rexsilvae_shared::types::{CardKind, HexCoord, Phase, Resources, Side};

use crate::board::Highlights;
use crate::camera::CamRig;
use crate::net::Net;
use crate::{Client, Screen, Toast, UiAction, UiVersion, View};

#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub card_uid: u64,
    pub config_id: String,
    pub action: PlayAction,
    pub cards_done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Market(Option<CardKind>),
    Army { on_land: bool },
    Tile(TileTarget, i32),
    Cards(CardPick),
    Opponent,
    Ready,
}

#[derive(Resource, Default)]
pub struct Play {
    pub sel: Option<Selection>,
    /// Tile clicked outside of targeting (info popup).
    pub inspect_tile: Option<HexCoord>,
}

pub struct PlayPlugin;

impl Plugin for PlayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Play>()
            .add_systems(Update, (play_actions, drop_stale_selection, update_highlights).chain().run_if(in_state(Screen::Game)));
    }
}

pub fn affordable(view: &GameView, cost: &Resources) -> bool {
    view.players[view.for_player].resources.can_pay(cost)
}

pub fn compute_step(sel: &Selection, assets: &AssetPack, view: &GameView) -> Step {
    let Some(card) = assets.card(&sel.config_id) else { return Step::Ready };
    let e = &card.parsed.effect;
    let needs = e.targets();
    let a = &sel.action;
    if let Some(spec) = &e.buy_from_market {
        if a.market.is_none() {
            return Step::Market(spec.kind);
        }
    }
    let (mut need_army, mut on_land, mut tile_kind) = (needs.army, false, needs.tile);
    if let Some(m) = &a.market {
        let (army, tile) = market_targets(m.kind);
        if army {
            need_army = true;
            on_land = true;
        }
        if tile.is_some() {
            tile_kind = tile;
        }
    }
    if need_army && a.army.is_none() {
        return Step::Army { on_land };
    }
    if let Some(k) = tile_kind {
        if a.tile.is_none() {
            let reach = match k {
                TileTarget::MoveDestination => e.move_tiles.unwrap_or(1),
                TileTarget::Explore => e.explore.unwrap_or(1),
                _ => 0,
            };
            return Step::Tile(k, reach);
        }
    }
    if let Some(pick) = needs.cards {
        if !sel.cards_done {
            return Step::Cards(pick);
        }
    }
    let _ = view;
    if needs.opponent && a.opponent.is_none() {
        return Step::Opponent;
    }
    Step::Ready
}

pub fn valid_armies(view: &GameView, on_land: bool) -> Vec<u64> {
    let me = view.for_player;
    let list = if on_land { targeting::armies_on_own_land(&view.tiles, me) } else { targeting::own_armies(&view.tiles, me) };
    list.into_iter().map(|(id, _)| id).collect()
}

pub fn valid_tiles(view: &GameView, assets: &AssetPack, sel: &Selection, kind: TileTarget, reach: i32) -> Vec<HexCoord> {
    targeting::tile_targets(&view.tiles, view.for_player, kind, sel.action.army, reach, assets)
}

/// How many cards the current pick needs (min, max).
pub fn card_pick_bounds(pick: CardPick, view: &GameView, sel: &Selection) -> (usize, usize) {
    let others = view.me.hand.iter().filter(|c| c.uid != sel.card_uid).count();
    match pick {
        CardPick::Discard(n) => {
            let k = (n as usize).min(others);
            (k, k)
        }
        CardPick::Store(n) => {
            let free = view.me.reserve_slots.saturating_sub(view.me.reserved.len());
            (1, (n as usize).min(free).min(others))
        }
        CardPick::Destroy(n) => (1, n as usize),
        CardPick::Sell => (1, others),
    }
}

pub fn step_hint(step: Step, sel: &Selection, view: &GameView, assets: &AssetPack) -> String {
    let title = assets.card(&sel.config_id).map(|c| c.required.title.as_str()).unwrap_or("card");
    match step {
        Step::Market(None) => format!("{title}: choose a card in the market"),
        Step::Market(Some(k)) => format!("{title}: choose a {} card in the market", k.as_str()),
        Step::Army { on_land: true } => format!("{title}: choose one of your armies standing on your land"),
        Step::Army { .. } => format!("{title}: choose one of your armies (flashing banners)"),
        Step::Tile(TileTarget::MoveDestination, r) => format!("{title}: choose a revealed tile up to {r} away"),
        Step::Tile(TileTarget::Explore, r) => format!("{title}: choose a face-down tile within {r} of your land or armies"),
        Step::Tile(TileTarget::Integrate, _) => format!("{title}: choose a tile to integrate"),
        Step::Tile(TileTarget::Build, _) => format!("{title}: choose one of your tiles with a free building slot"),
        Step::Tile(TileTarget::OwnTile, _) => format!("{title}: choose one of your tiles"),
        Step::Cards(pick) => {
            let (lo, hi) = card_pick_bounds(pick, view, sel);
            let n = sel.action.cards.len();
            let what = match pick {
                CardPick::Discard(_) => "to discard",
                CardPick::Store(_) => "to store off-hand",
                CardPick::Destroy(_) => "to destroy forever (hand or discard pile in the Deck view)",
                CardPick::Sell => "to sell",
            };
            let range = if lo == hi { format!("{lo}") } else { format!("{lo}–{hi}") };
            format!("{title}: select {range} card(s) {what} — {n} selected, then Confirm")
        }
        Step::Opponent => format!("{title}: choose an opponent"),
        Step::Ready => format!("Play {title}?"),
    }
}

/// The view a card opens. Recruits are placed on the map, as when buying units
/// from the market, whatever the card's config says.
fn card_view(assets: &AssetPack, config_id: &str) -> Option<View> {
    let card = assets.card(config_id)?;
    if card.parsed.effect.recruit.is_some() {
        return Some(View::Map);
    }
    card.required.view.as_deref().and_then(View::from_card)
}

fn step_view(step: Step, card_view: Option<View>) -> Option<View> {
    match step {
        Step::Market(_) => Some(View::Market),
        Step::Army { .. } => Some(if card_view == Some(View::Army) { View::Army } else { View::Map }),
        Step::Tile(..) => Some(View::Map),
        Step::Cards(CardPick::Destroy(_)) => Some(View::Deck),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn play_actions(
    mut actions: MessageReader<UiAction>,
    mut play: ResMut<Play>,
    client: Res<Client>,
    net: Res<Net>,
    mut toasts: MessageWriter<Toast>,
    mut rig: ResMut<CamRig>,
    mut ui: ResMut<UiVersion>,
) {
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let before = play.sel.clone();
    for a in actions.read() {
        let in_turn = view.phase == Phase::Turn;
        let step = play.sel.as_ref().map(|s| compute_step(s, assets, view));
        match a {
            UiAction::HandCard(uid) => {
                if !in_turn {
                    toasts.write(Toast::invalid("cards can only be played during the board round"));
                    continue;
                }
                // Selecting cards for a discard/store/sell effect.
                if let (Some(Step::Cards(pick)), Some(sel)) = (step, play.sel.as_mut()) {
                    if *uid != sel.card_uid {
                        if let Some(i) = sel.action.cards.iter().position(|c| c == uid) {
                            sel.action.cards.remove(i);
                        } else {
                            let (_, hi) = card_pick_bounds(pick, view, sel);
                            if sel.action.cards.len() >= hi {
                                toasts.write(Toast::invalid(format!("you can select at most {hi} card(s)")));
                            } else {
                                sel.action.cards.push(*uid);
                            }
                        }
                        continue;
                    }
                }
                if play.sel.as_ref().is_some_and(|s| s.card_uid == *uid) {
                    play.sel = None;
                    continue;
                }
                if view.me.submitted.is_some() {
                    toasts.write(Toast::invalid("you already acted this turn — retract to change it"));
                    continue;
                }
                if view.me.pending_event.is_some() {
                    toasts.write(Toast::invalid("resolve your exploration event first"));
                    continue;
                }
                if view.players[view.for_player].passed {
                    toasts.write(Toast::invalid("you passed — wait for the next round"));
                    continue;
                }
                let Some(card) = view.me.hand.iter().chain(view.me.reserved.iter()).find(|c| c.uid == *uid) else { continue };
                let Some(cfg) = assets.card(&card.config_id) else { continue };
                if cfg.parsed.effect.unplayable {
                    toasts.write(Toast::invalid(format!("{} cannot be played", cfg.required.title)));
                    continue;
                }
                if !affordable(view, &cfg.parsed.cost) {
                    toasts.write(Toast::invalid(format!("{} costs {}", cfg.required.title, cfg.parsed.cost.describe())));
                    continue;
                }
                play.sel = Some(Selection {
                    card_uid: *uid,
                    config_id: card.config_id.clone(),
                    action: PlayAction { card_uid: *uid, ..Default::default() },
                    cards_done: false,
                });
                if let Some(v) = card_view(assets, &card.config_id) {
                    rig.go(v);
                }
            }
            UiAction::Market(kind, idx) => match (step, play.sel.as_mut()) {
                (Some(Step::Market(filter)), Some(sel)) => {
                    if filter.is_some_and(|f| f != *kind) {
                        toasts.write(Toast::invalid(format!("this card can only buy {} cards", filter.unwrap().as_str())));
                        continue;
                    }
                    let Some(id) = view.market.hand(*kind).get(*idx).cloned() else { continue };
                    let discount = assets.card(&sel.config_id).and_then(|c| c.parsed.effect.buy_from_market.as_ref()).map(|m| m.discount.clone()).unwrap_or_default();
                    let mut total = assets.card(&sel.config_id).map(|c| c.parsed.cost.clone()).unwrap_or_default();
                    total.add_all(&assets.market_price(*kind, &id).unwrap_or_default().discounted(&discount));
                    if !affordable(view, &total) {
                        toasts.write(Toast::invalid(format!("you need {} in total", total.describe())));
                        continue;
                    }
                    sel.action.market = Some(MarketPick { kind: *kind, index: *idx, card_id: id });
                }
                _ => {
                    toasts.write(Toast::info("To buy from the market, first play a card such as Trade Caravan or Recruiting Drum."));
                }
            },
            UiAction::Army(id) => match (step, play.sel.as_mut()) {
                (Some(Step::Army { on_land }), Some(sel)) => {
                    if valid_armies(view, on_land).contains(id) {
                        sel.action.army = Some(*id);
                    } else if on_land {
                        toasts.write(Toast::invalid("that army is not one of yours standing on your own land"));
                    } else {
                        toasts.write(Toast::invalid("that is not one of your armies"));
                    }
                }
                _ => {
                    if let Some(c) = targeting::find_army(&view.tiles, *id).map(|(t, _)| t.coord) {
                        play.inspect_tile = Some(c);
                    }
                }
            },
            UiAction::Tile(c) => match (step, play.sel.as_mut()) {
                (Some(Step::Tile(kind, reach)), Some(sel)) => {
                    if valid_tiles(view, assets, sel, kind, reach).contains(c) {
                        sel.action.tile = Some(*c);
                    } else {
                        toasts.write(Toast::invalid(match kind {
                            TileTarget::Explore => "only flashing face-down tiles near your land or armies can be explored".to_string(),
                            TileTarget::MoveDestination => format!("that tile is not a revealed tile within {reach} steps"),
                            TileTarget::Integrate => "integrate needs a revealed tile next to your land (or under your army) that is free of enemies".to_string(),
                            _ => "choose one of the flashing tiles".to_string(),
                        }));
                    }
                }
                (Some(Step::Army { on_land }), Some(sel)) => {
                    // Clicking a tile with exactly one of my valid armies selects it.
                    let valid = valid_armies(view, on_land);
                    let here: Vec<u64> = view.tiles.get(&c.key()).map(|t| t.armies.iter().map(|a| a.id).filter(|id| valid.contains(id)).collect()).unwrap_or_default();
                    match here.as_slice() {
                        [one] => sel.action.army = Some(*one),
                        [] => {
                            toasts.write(Toast::invalid("choose one of your flashing armies"));
                        }
                        _ => {
                            toasts.write(Toast::info("Several of your armies are here — click a banner label to choose"));
                        }
                    }
                }
                _ => {
                    play.inspect_tile = if play.inspect_tile == Some(*c) { None } else { Some(*c) };
                    ui.0 += 1;
                }
            },
            UiAction::PileCard(uid) => {
                if let (Some(Step::Cards(CardPick::Destroy(n))), Some(sel)) = (step, play.sel.as_mut()) {
                    if let Some(i) = sel.action.cards.iter().position(|c| c == uid) {
                        sel.action.cards.remove(i);
                    } else if sel.action.cards.len() < n as usize {
                        sel.action.cards.push(*uid);
                    }
                }
            }
            UiAction::Opponent(o) => {
                if let Some(sel) = play.sel.as_mut() {
                    sel.action.opponent = Some(*o);
                }
            }
            UiAction::Confirm => {
                let Some(sel) = play.sel.as_mut() else { continue };
                match step {
                    Some(Step::Cards(pick)) => {
                        let (lo, hi) = card_pick_bounds(pick, view, sel);
                        let n = sel.action.cards.len();
                        if n < lo || n > hi {
                            toasts.write(Toast::invalid(format!("select {} card(s)", if lo == hi { lo.to_string() } else { format!("{lo}–{hi}") })));
                        } else {
                            sel.cards_done = true;
                        }
                    }
                    Some(Step::Ready) => {
                        net.send(ClientMessage::SubmitTurn(TurnAction::Play(sel.action.clone())));
                        play.sel = None;
                    }
                    _ => {
                        toasts.write(Toast::invalid("choose the flashing target first"));
                    }
                }
            }
            UiAction::Cancel => {
                play.sel = None;
            }
            UiAction::Pass => {
                if view.me.submitted.is_some() {
                    toasts.write(Toast::invalid("you already acted this turn"));
                } else {
                    play.sel = None;
                    net.send(ClientMessage::SubmitTurn(TurnAction::Pass));
                }
            }
            UiAction::Retract => net.send(ClientMessage::RetractTurn),
            UiAction::EventOption(i) => net.send(ClientMessage::ChooseEventOption(*i)),
            _ => {}
        }
    }
    if play.sel != before {
        ui.0 += 1;
        // Move the camera to whatever the next step needs.
        if let Some(sel) = &play.sel {
            let step = compute_step(sel, assets, view);
            let card_view = card_view(assets, &sel.config_id);
            if let Some(v) = step_view(step, card_view) {
                // Armies can also be picked in the Army view, except for recruits.
                let stay = v == View::Map && card_view != Some(View::Map) && rig.view == View::Army && matches!(step, Step::Army { .. });
                if rig.view != v && !stay {
                    rig.go(v);
                }
            }
        }
    }
}

/// Drop the selection if the card left the hand (played, discarded, round over).
fn drop_stale_selection(mut play: ResMut<Play>, client: Res<Client>, mut ui: ResMut<UiVersion>) {
    let Some(view) = &client.view else { return };
    if let Some(sel) = &play.sel {
        let still = view.me.hand.iter().chain(view.me.reserved.iter()).any(|c| c.uid == sel.card_uid);
        if !still || view.phase != Phase::Turn {
            play.sel = None;
            ui.0 += 1;
        }
    }
}

fn update_highlights(play: Res<Play>, client: Res<Client>, battle: Res<crate::combat_ui::Draft>, mut hl: ResMut<Highlights>) {
    let mut next = Highlights::default();
    if let (Some(view), Some(assets), Some(sel)) = (&client.view, &client.assets, &play.sel) {
        next.selected_army = sel.action.army;
        next.selected_tile = sel.action.tile;
        match compute_step(sel, assets, view) {
            Step::Army { on_land } => next.armies = valid_armies(view, on_land).into_iter().collect(),
            Step::Tile(kind, reach) => next.tiles = valid_tiles(view, assets, sel, kind, reach).into_iter().collect(),
            _ => {}
        }
    } else if let Some(view) = &client.view {
        // Outside targeting: show my armies' positions subtly? Keep the board calm.
        let _ = view.tiles.values().filter(|t| t.armies.iter().any(|a| a.owner == Side::Player(view.for_player))).count();
    }
    next.tiles.extend(battle.retreat.iter().copied());
    if *hl != next {
        *hl = next;
    }
}
