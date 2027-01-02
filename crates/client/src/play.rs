//! Playing a card: pick it, then pick each required target (market card, hero,
//! tile, hand cards, opponent). Only valid targets flash; the camera moves to the
//! view the step needs. Also exchanging items between heroes and the stash.

use bevy::prelude::*;
use rexsilvae_shared::assets::{AssetPack, CardPick, TileTarget};
use rexsilvae_shared::protocol::ClientMessage;
use rexsilvae_shared::state::{GameView, MarketPick, PlayAction, TurnAction};
use rexsilvae_shared::targeting;
use rexsilvae_shared::types::{CardKind, Hero, HexCoord, ItemInstance, Phase, Resources, Side};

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
    Hero,
    Item,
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
    /// Item being handed to a hero or to the stash.
    pub equip: Option<u64>,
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

pub fn compute_step(sel: &Selection, assets: &AssetPack) -> Step {
    let Some(card) = assets.card(&sel.config_id) else { return Step::Ready };
    let e = &card.parsed.effect;
    let needs = e.targets();
    let a = &sel.action;
    if let Some(spec) = &e.buy_from_market {
        if a.market.is_none() {
            return Step::Market(spec.kind);
        }
    }
    if needs.hero && a.hero.is_none() {
        return Step::Hero;
    }
    if needs.item && a.item.is_none() {
        return Step::Item;
    }
    if let Some(k) = needs.tile {
        if a.tile.is_none() {
            return Step::Tile(k, e.move_tiles.unwrap_or(1));
        }
    }
    if let Some(pick) = needs.cards {
        if !sel.cards_done {
            return Step::Cards(pick);
        }
    }
    if needs.opponent && a.opponent.is_none() {
        return Step::Opponent;
    }
    Step::Ready
}

pub fn valid_heroes(view: &GameView, assets: &AssetPack, sel: &Selection) -> Vec<u64> {
    assets.card(&sel.config_id).map(|c| targeting::hero_targets(&view.tiles, view.for_player, &c.parsed.effect)).unwrap_or_default()
}

/// Items the selected card can repair, and the full price including the card.
pub fn repair_prices(view: &GameView, assets: &AssetPack, sel: &Selection) -> Vec<(u64, Resources)> {
    let Some(card) = assets.card(&sel.config_id) else { return vec![] };
    let Some(discount) = &card.parsed.effect.repair_item else { return vec![] };
    targeting::repair_targets(&view.tiles, view.for_player, &view.me.stash, discount, assets)
        .into_iter()
        .map(|(uid, price)| (uid, price.plus(&card.parsed.cost)))
        .collect()
}

/// The ones among them I can pay for.
pub fn valid_items(view: &GameView, assets: &AssetPack, sel: &Selection) -> Vec<u64> {
    repair_prices(view, assets, sel).into_iter().filter(|(_, price)| affordable(view, price)).map(|(uid, _)| uid).collect()
}

pub fn valid_tiles(view: &GameView, sel: &Selection, kind: TileTarget, reach: i32) -> Vec<HexCoord> {
    targeting::tile_targets(&view.tiles, view.for_player, kind, sel.action.hero, reach)
}

/// One of my items, and the hero carrying it.
pub fn my_item(view: &GameView, uid: u64) -> Option<(&ItemInstance, Option<u64>)> {
    let me = Side::Player(view.for_player);
    let worn = view.tiles.values().flat_map(|t| &t.heroes).filter(|h| h.owner == me).find_map(|h| h.item(uid).map(|i| (i, Some(h.id))));
    worn.or_else(|| view.me.stash.iter().find(|i| i.uid == uid).map(|i| (i, None)))
}

/// Could the item being exchanged go to this hero?
pub fn can_equip(view: &GameView, assets: &AssetPack, play: &Play, hero: &Hero) -> bool {
    let Some((item, holder)) = play.equip.and_then(|uid| my_item(view, uid)) else { return false };
    hero.owner == Side::Player(view.for_player) && holder != Some(hero.id) && assets.item(&item.config_id).is_some_and(|i| i.fits_class(&hero.config_id))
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
        Step::Hero if valid_heroes(view, assets, sel).is_empty() => format!("{title}: every hero of yours has enemies on its tile"),
        Step::Item if repair_prices(view, assets, sel).is_empty() => format!("{title}: none of your items needs repair"),
        Step::Item if valid_items(view, assets, sel).is_empty() => format!("{title}: you cannot pay for any repair (see the cost on the items)"),
        Step::Item => format!("{title}: choose a flashing item to repair"),
        Step::Hero => format!("{title}: choose one of your heroes (flashing banners)"),
        Step::Tile(TileTarget::MoveDestination, r) => format!("{title}: choose a tile up to {r} steps away"),
        Step::Tile(TileTarget::Ruin, _) if valid_tiles(view, sel, TileTarget::Ruin, 1).is_empty() => {
            format!("{title}: none of your heroes stands on an unexplored ruin")
        }
        Step::Tile(TileTarget::Ruin, _) => format!("{title}: choose the ruin to explore"),
        Step::Tile(TileTarget::HeroTile, _) => format!("{title}: choose a tile where one of your heroes stands without enemies"),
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

/// The view a card opens.
fn card_view(assets: &AssetPack, config_id: &str) -> Option<View> {
    assets.card(config_id)?.required.view.as_deref().and_then(View::from_card)
}

fn step_view(step: Step) -> Option<View> {
    match step {
        Step::Market(_) => Some(View::Market),
        Step::Item => Some(View::Heroes),
        Step::Hero | Step::Tile(..) => Some(View::Map),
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
        let step = play.sel.as_ref().map(|s| compute_step(s, assets));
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
                play.equip = None;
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
            UiAction::Market(idx) => match (step, play.sel.as_mut()) {
                (Some(Step::Market(filter)), Some(sel)) => {
                    let Some(card) = view.market.hand.get(*idx).cloned() else { continue };
                    if let Some(f) = filter.filter(|f| *f != card.kind) {
                        toasts.write(Toast::invalid(format!("this card can only buy {} cards", f.as_str())));
                        continue;
                    }
                    let discount = assets.card(&sel.config_id).and_then(|c| c.parsed.effect.buy_from_market.as_ref()).map(|m| m.discount.clone()).unwrap_or_default();
                    let mut total = assets.card(&sel.config_id).map(|c| c.parsed.cost.clone()).unwrap_or_default();
                    total.add_all(&assets.market_price(card.kind, &card.id).unwrap_or_default().discounted(&discount));
                    if !affordable(view, &total) {
                        toasts.write(Toast::invalid(format!("you need {} in total", total.describe())));
                        continue;
                    }
                    sel.action.market = Some(MarketPick { index: *idx, card });
                }
                _ => {
                    toasts.write(Toast::info("To buy from the market, first play a card such as Trade Caravan."));
                }
            },
            UiAction::Item(uid) => {
                if !in_turn {
                    continue;
                }
                if let (Some(Step::Item), Some(sel)) = (step, play.sel.as_mut()) {
                    match repair_prices(view, assets, sel).into_iter().find(|(i, _)| i == uid) {
                        Some((_, price)) if affordable(view, &price) => sel.action.item = Some(*uid),
                        Some((_, price)) => {
                            toasts.write(Toast::invalid(format!("this repair costs {} in total", price.describe())));
                        }
                        None => {
                            toasts.write(Toast::invalid("that item needs no repair, or cannot be repaired"));
                        }
                    }
                    continue;
                }
                if play.sel.is_some() {
                    toasts.write(Toast::invalid("finish or cancel the card you are playing first"));
                    continue;
                }
                play.equip = if play.equip == Some(*uid) { None } else { Some(*uid) };
                ui.0 += 1;
            }
            UiAction::ToStash => {
                if let Some(item) = play.equip.take() {
                    net.send(ClientMessage::MoveItem { item, hero: None });
                    ui.0 += 1;
                }
            }
            UiAction::Hero(id) => match (step, play.sel.as_mut()) {
                (Some(Step::Hero), Some(sel)) => {
                    if valid_heroes(view, assets, sel).contains(id) {
                        sel.action.hero = Some(*id);
                    } else {
                        toasts.write(Toast::invalid("choose one of your flashing heroes"));
                    }
                }
                _ => {
                    let Some((tile, hero)) = targeting::find_hero(&view.tiles, *id) else { continue };
                    if can_equip(view, assets, &play, hero) {
                        let item = play.equip.take().unwrap();
                        net.send(ClientMessage::MoveItem { item, hero: Some(*id) });
                        ui.0 += 1;
                    } else {
                        play.inspect_tile = Some(tile.coord);
                        ui.0 += 1;
                    }
                }
            },
            UiAction::Tile(c) => match (step, play.sel.as_mut()) {
                (Some(Step::Tile(kind, reach)), Some(sel)) => {
                    if valid_tiles(view, sel, kind, reach).contains(c) {
                        sel.action.tile = Some(*c);
                    } else {
                        toasts.write(Toast::invalid(match kind {
                            TileTarget::Ruin => "one of your heroes must stand on an unexplored ruin".to_string(),
                            TileTarget::MoveDestination => format!("that tile is more than {reach} steps away"),
                            TileTarget::HeroTile => "choose a tile where one of your heroes stands without enemies".to_string(),
                        }));
                    }
                }
                (Some(Step::Hero), Some(sel)) => {
                    // Clicking a tile with exactly one of my heroes selects it.
                    let valid = valid_heroes(view, assets, sel);
                    let here: Vec<u64> = view.tiles.get(&c.key()).map(|t| t.heroes.iter().map(|h| h.id).filter(|id| valid.contains(id)).collect()).unwrap_or_default();
                    match here.as_slice() {
                        [one] => sel.action.hero = Some(*one),
                        [] => {
                            toasts.write(Toast::invalid("choose one of your flashing heroes"));
                        }
                        _ => {
                            toasts.write(Toast::info("Several of your heroes are here: click a banner to choose"));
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
                if play.equip.take().is_some() {
                    ui.0 += 1;
                }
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
            let step = compute_step(sel, assets);
            if let Some(v) = step_view(step).filter(|v| *v != rig.view) {
                rig.go(v);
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
    if play.equip.is_some_and(|uid| view.phase != Phase::Turn || my_item(view, uid).is_none()) {
        play.equip = None;
        ui.0 += 1;
    }
}

fn update_highlights(play: Res<Play>, client: Res<Client>, battle: Res<crate::combat_ui::Draft>, mut hl: ResMut<Highlights>) {
    let mut next = Highlights::default();
    if let (Some(view), Some(assets), Some(sel)) = (&client.view, &client.assets, &play.sel) {
        next.selected_hero = sel.action.hero;
        next.selected_tile = sel.action.tile;
        match compute_step(sel, assets) {
            Step::Hero => next.heroes = valid_heroes(view, assets, sel).into_iter().collect(),
            Step::Tile(kind, reach) => next.tiles = valid_tiles(view, sel, kind, reach).into_iter().collect(),
            _ => {}
        }
    }
    next.tiles.extend(battle.retreat.iter().copied());
    if *hl != next {
        *hl = next;
    }
}
