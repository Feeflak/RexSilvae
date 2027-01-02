//! Scripted players for tests and balance checks (not game AI).
#![allow(dead_code)]

use rand::Rng;
use rexsilvae_shared::assets::{AssetPack, TargetKind, TileTarget};
use rexsilvae_shared::combat::{DuelStep, Order, PlannedAction, action_targets, available_actions, repairable, stats};
use rexsilvae_shared::state::{GameState, MarketPick, PlayAction, Settings, TurnAction, load_default_assets};
use rexsilvae_shared::targeting;
use rexsilvae_shared::types::{CardKind, Effect, HexCoord, Phase, Side};

pub fn assets() -> AssetPack {
    load_default_assets().expect("assets load")
}

pub const CLASSES: [&str; 6] = ["berserk", "paladin", "rogue", "plague_doctor", "pyromaniac", "blood_occultist"];

pub fn new_game(factions: &[&str], seed: u64) -> GameState {
    let a = assets();
    let names = (0..factions.len()).map(|i| format!("P{i}")).collect();
    let classes = (0..factions.len()).map(|i| CLASSES[(i + seed as usize) % 6].to_string()).collect();
    GameState::new(Settings::from_rules(&a), names, factions.iter().map(|s| s.to_string()).collect(), classes, &a, seed)
}

pub fn pass_all(s: &mut GameState, a: &AssetPack) {
    for p in s.active_players() {
        if s.players[p].submitted.is_none() {
            s.submit_turn(p, TurnAction::Pass, a).unwrap();
        }
    }
}

/// A sensible order: score every legal single action a little randomly.
pub fn pick_order(s: &mut GameState, hero_id: u64, a: &AssetPack) -> Order {
    let d = s.combat.as_ref().unwrap().duel.clone().unwrap();
    let hero = s.hero(hero_id).unwrap().clone();
    let fighters: Vec<(u64, Side)> = d.fighters.iter().map(|f| (f.hero, f.side)).collect();
    let fx = |h: u64| d.fighters.iter().find(|f| f.hero == h).unwrap().effects.clone();
    let hp = |h: u64| s.hero(h).unwrap().hp as f32;
    let missing = |h: u64| (stats(s.hero(h).unwrap(), a).hp - s.hero(h).unwrap().hp) as f32;
    let strength = fx(hero_id).get(Effect::Strength) as f32;

    // Flee when nearly dead and out of durability.
    let durability: i32 = hero.items.iter().map(|i| i.uses).sum();
    let harmless = !available_actions(&hero, a).iter().any(|(_, x)| x.is_attack());
    let losing = (hero.hp <= 4 && durability <= 3) || harmless || d.round > 40;
    if d.round > 3 && hero.owner != Side::Neutral && losing {
        if let Some(to) = targeting::retreat_targets(&s.tiles, hero.owner, d.tile).first() {
            return Order::Retreat { to: *to };
        }
    }
    let mut options: Vec<(f32, PlannedAction)> = Vec::new();
    for (source, spec) in available_actions(&hero, a) {
        let chance = spec.hit.map(|[h, b]| h as f32 / (h + b) as f32).unwrap_or(1.0);
        let mut targets = action_targets(&fighters, hero_id, spec);
        let value = |t: u64| -> f32 {
            let e = fx(t);
            if spec.target == TargetKind::Enemy {
                let mut dmg = spec.damage as f32 + if spec.damage > 0 { strength } else { 0.0 };
                dmg += spec.damage_per.as_ref().map_or(0.0, |p| (p.times * e.get(p.effect)) as f32);
                dmg += spec.detonate.as_ref().map_or(0.0, |p| (p.times - 1) as f32 * e.get(p.effect) as f32);
                let bleed = spec.apply.iter().map(|(x, n)| match x {
                    Effect::Bleeding | Effect::Infection => 2.0 * (*n).min(5 - e.get(*x)) as f32,
                    _ => 0.7 * (*n).min(5 - e.get(*x)) as f32,
                });
                let kill = if dmg >= hp(t) { 3.0 } else { 0.0 };
                chance * (dmg + bleed.sum::<f32>() + kill) + spec.chance.len() as f32
            } else {
                let heal = (if spec.heal_full { 99.0 } else { spec.heal as f32 }).min(missing(t));
                let cures: i32 = spec.clear.iter().map(|x| e.get(*x)).sum::<i32>() + spec.reduce.iter().map(|(x, n)| e.get(*x).min(*n)).sum::<i32>();
                let regen = spec.apply.get(&Effect::Regeneration).map_or(0.0, |n| (*n as f32 * 1.5).min(missing(t)));
                heal + 2.0 * cures as f32 + regen + if spec.guard { 1.5 } else { 0.0 } - spec.damage as f32
            }
        };
        targets.sort_by(|x, y| value(*y).total_cmp(&value(*x)));
        if spec.needs_target() {
            if targets.is_empty() {
                continue;
            }
            targets.truncate(spec.max_targets());
        } else {
            targets.clear();
        }
        let mut score: f32 = targets.iter().map(|t| value(*t)).sum();
        if spec.target == TargetKind::Oneself {
            score += spec.apply.get(&Effect::Strength).map_or(0.0, |n| if strength < 2.0 { *n as f32 } else { 0.0 });
            score += spec.apply.get(&Effect::Defense).map_or(0.0, |n| *n as f32 * 0.5) + spec.retaliate as f32 * 0.5;
            score += spec.consume.as_ref().map_or(0.0, |c| (fx(hero_id).get(c.effect) * c.times) as f32).min(missing(hero_id)) - 2.0;
        }
        score += (spec.heal_self as f32).min(missing(hero_id)) - spec.self_damage as f32 - spec.parry_damage as f32 * 0.5;
        let mut repair = None;
        if spec.repair > 0 {
            let Some((holder, item)) = targets.iter().find_map(|t| s.hero(*t).unwrap().items.iter().find(|i| repairable(i, a) && i.uses <= 1).map(|i| (*t, i.uid))) else { continue };
            targets = vec![holder];
            repair = Some(item);
            score = 4.0;
        }
        options.push((score, PlannedAction { source, targets, repair }));
    }
    let mut rng = s.rng();
    for o in &mut options {
        o.0 += rng.gen_range(0.0..1.5);
    }
    match options.into_iter().max_by(|x, y| x.0.total_cmp(&y.0)) {
        Some((_, p)) => Order::Act { actions: vec![p] },
        None => Order::Wait,
    }
}

/// Play the current battles to the end; returns the combat rounds fought.
pub fn run_combat(s: &mut GameState, a: &AssetPack) -> u32 {
    let (mut guard, mut rounds) = (0, 0);
    while s.phase == Phase::Combat {
        guard += 1;
        assert!(guard < 20_000, "combat did not terminate");
        let d = s.combat.as_ref().unwrap().duel.clone().expect("duel");
        match d.step {
            DuelStep::Orders => {
                rounds += 1;
                let waiting: Vec<(u64, Side)> = d.fighters.iter().filter(|f| f.order.is_none()).map(|f| (f.hero, f.side)).collect();
                for (h, side) in waiting {
                    let order = pick_order(s, h, a);
                    let p = s.controller_of(side).unwrap();
                    s.submit_order(p, h, order, a).unwrap();
                }
            }
            DuelStep::Spin => {
                let st = d.strike.unwrap();
                for i in 0..st.rolls.len() {
                    s.spin_wheel(st.by_player, i).unwrap();
                }
                s.resolve_strike(st.by_player, a).unwrap();
            }
            DuelStep::Absorb => {
                let ab = d.absorb.unwrap();
                let items = &s.hero(ab.hero).unwrap().items;
                let item = items.iter().filter(|i| i.uses > 0).max_by_key(|i| (a.item(&i.config_id).unwrap().actions.is_empty(), i.uses)).unwrap().uid;
                s.absorb_hit(ab.by_player, item, a).unwrap();
            }
            DuelStep::Resolve => panic!("engine stalled"),
        }
    }
    rounds
}

fn tile_value(s: &GameState, c: HexCoord, p: usize, a: &AssetPack) -> i32 {
    let t = s.tile(c).unwrap();
    if t.has_hostile_to(Side::Player(p)) {
        return -20;
    }
    let stock = t.stock.plus(&a.production(&t.nodes));
    stock.food + stock.wood + 2 * stock.metal + 2 * stock.salt + 4 * stock.steel
}

/// Play the best card the bot can think of, or pass.
pub fn take_turn(s: &mut GameState, p: usize, a: &AssetPack) {
    // Wear whatever fits an empty slot.
    for item in s.players[p].stash.clone() {
        let cfg = a.item(&item.config_id).unwrap();
        for (h, _) in targeting::own_heroes(&s.tiles, p) {
            let hero = s.hero(h).unwrap();
            let worn = hero.items.iter().filter(|i| a.item(&i.config_id).unwrap().required.slot == cfg.required.slot).count();
            if item.uses > 0 && cfg.fits_class(&hero.config_id) && worn < cfg.required.slot.capacity() {
                s.move_item(p, item.uid, Some(h), a).unwrap();
                break;
            }
        }
    }
    let heroes = targeting::own_heroes(&s.tiles, p);
    let mut options: Vec<(i32, PlayAction)> = Vec::new();
    for c in s.players[p].hand.clone() {
        let e = a.card(&c.config_id).unwrap().parsed.effect.clone();
        let base = PlayAction { card_uid: c.uid, ..Default::default() };
        if let Some(steps) = e.move_tiles {
            for (h, at) in &heroes {
                for to in targeting::move_destinations(&s.tiles, *h, steps) {
                    let gain = tile_value(s, to, p, a) - tile_value(s, *at, p, a);
                    if gain > 0 {
                        options.push((gain, PlayAction { hero: Some(*h), tile: Some(to), ..base.clone() }));
                    }
                }
            }
        } else if e.buy_from_market.is_some() {
            for (index, card) in s.market.hand.iter().enumerate() {
                let score = match card.kind {
                    CardKind::Hero => 12,
                    CardKind::Item => 5 + a.item(&card.id).unwrap().required.tier,
                    CardKind::Action => 2,
                };
                options.push((score, PlayAction { market: Some(MarketPick { index, card: card.clone() }), ..base.clone() }));
            }
        } else if e.explore {
            for t in targeting::tile_targets(&s.tiles, p, TileTarget::Ruin, None, 1) {
                options.push((9, PlayAction { tile: Some(t), ..base.clone() }));
            }
        } else if let Some(discount) = &e.repair_item {
            for (uid, _) in targeting::repair_targets(&s.tiles, p, &s.players[p].stash, discount, a) {
                let worn = heroes.iter().filter_map(|(h, _)| s.hero(*h)?.item(uid)).any(|i| i.uses <= 2);
                options.push((if worn { 10 } else { 1 }, PlayAction { item: Some(uid), ..base.clone() }));
            }
        } else if e.targets().cards.is_none() && !e.targets().opponent {
            for (h, at) in &heroes {
                let needs = e.targets();
                let act = PlayAction { hero: needs.hero.then_some(*h), tile: needs.tile.map(|_| *at), ..base.clone() };
                options.push((3 + 3 * e.gain.ap, act));
            }
        }
    }
    options.sort_by_key(|o| -o.0);
    for (_, act) in options {
        if s.validate_play(p, &act, a).is_ok() {
            s.submit_turn(p, TurnAction::Play(act), a).unwrap();
            return;
        }
    }
    s.submit_turn(p, TurnAction::Pass, a).unwrap();
}

pub fn play_game(factions: &[&str], seed: u64, max_rounds: u32, a: &AssetPack) -> GameState {
    let mut s = new_game(factions, seed);
    let mut guard = 0;
    while s.phase != Phase::Finished && s.round < max_rounds {
        guard += 1;
        assert!(guard < 20_000, "seed {seed} is stuck in round {}", s.round);
        if s.phase == Phase::Combat {
            run_combat(&mut s, a);
            continue;
        }
        for p in 0..s.players.len() {
            if let Some(ev) = s.players[p].pending_event.clone() {
                let options = &a.events[&ev.event_id].options;
                let i = options.iter().position(|o| s.players[p].resources.can_pay(&o.cost)).unwrap();
                s.choose_event_option(p, i, a).unwrap();
            }
        }
        for p in s.active_players() {
            if s.phase == Phase::Turn && s.players[p].submitted.is_none() && s.players[p].pending_event.is_none() && !s.players[p].passed {
                take_turn(&mut s, p, a);
            }
        }
    }
    s
}
