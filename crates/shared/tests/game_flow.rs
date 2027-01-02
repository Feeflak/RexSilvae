mod bots;

use bots::*;
use rexsilvae_shared::assets::{MarketCard, TileTarget};
use rexsilvae_shared::combat::{ActionSource, Duel, DuelStep, Order, PlannedAction, stats};
use rexsilvae_shared::map_gen::{new_hero, new_item};
use rexsilvae_shared::state::{GameState, MarketPick, PlayAction, TurnAction};
use rexsilvae_shared::targeting;
use rexsilvae_shared::types::{CardInstance, CardKind, Effect, HexCoord, Phase, Side, Slot};

const ARENA: HexCoord = HexCoord { q: 2, r: -1 };

fn give(s: &mut GameState, p: usize, card: &str) -> u64 {
    let uid = s.ids.uid();
    s.players[p].hand.push(CardInstance { uid, config_id: card.into() });
    uid
}

fn rich(s: &mut GameState, p: usize) {
    let r = &mut s.players[p].resources;
    (r.ap, r.food, r.wood, r.metal, r.steel, r.salt) = (20, 50, 50, 50, 50, 50);
}

fn play(s: &mut GameState, p: usize, a: PlayAction) {
    let a_ = assets();
    s.submit_turn(p, TurnAction::Play(a), &a_).unwrap();
    for q in s.active_players() {
        if q != p && s.players[q].submitted.is_none() {
            s.submit_turn(q, TurnAction::Pass, &a_).unwrap();
        }
    }
}

fn place(s: &mut GameState, side: Side, class: &str, items: &[&str]) -> u64 {
    let a = assets();
    let mut h = new_hero(&a, class, side, 9, &mut s.ids);
    for i in items {
        h.items.push(new_item(&a, i, &mut s.ids));
    }
    h.hp = stats(&h, &a).hp;
    let id = h.id;
    s.tile_mut(ARENA).unwrap().heroes.push(h);
    id
}

/// Two players and an empty tile to fight on.
fn arena() -> GameState {
    let mut s = new_game(&["mole_guild", "zombie_fungus"], 5);
    let t = s.tile_mut(ARENA).unwrap();
    t.heroes.clear();
    t.ruin = None;
    s
}

const P0: Side = Side::Player(0);
const P1: Side = Side::Player(1);

fn duel(s: &GameState) -> &Duel {
    s.combat.as_ref().unwrap().duel.as_ref().unwrap()
}

fn fx(s: &GameState, h: u64, e: Effect) -> i32 {
    duel(s).fighters.iter().find(|f| f.hero == h).unwrap().effects.get(e)
}

fn set_fx(s: &mut GameState, h: u64, e: Effect, n: i32) {
    let d = s.combat.as_mut().unwrap().duel.as_mut().unwrap();
    d.fighters.iter_mut().find(|f| f.hero == h).unwrap().effects.add(e, n);
}

fn hp(s: &GameState, h: u64) -> i32 {
    s.hero(h).unwrap().hp
}

fn plan(s: &GameState, h: u64, name: &str, targets: &[u64]) -> PlannedAction {
    let a = assets();
    let hero = s.hero(h).unwrap();
    let source = rexsilvae_shared::combat::available_actions(hero, &a).into_iter().find(|(_, x)| x.name == name).unwrap_or_else(|| panic!("no action {name}")).0;
    PlannedAction { source, targets: targets.to_vec(), repair: None }
}

fn order(s: &mut GameState, h: u64, name: &str, targets: &[u64]) {
    let p = plan(s, h, name, targets);
    submit(s, h, Order::Act { actions: vec![p] });
}

fn submit(s: &mut GameState, h: u64, o: Order) {
    let side = s.hero(h).unwrap().owner;
    let p = s.controller_of(side).unwrap();
    s.submit_order(p, h, o, &assets()).unwrap();
}

/// Make every wheel of the pending strike land (or miss), then resolve it.
fn strike(s: &mut GameState, win: bool) {
    let by = {
        let st = s.combat.as_mut().unwrap().duel.as_mut().unwrap().strike.as_mut().expect("a strike is pending");
        for (r, spun) in st.rolls.iter_mut().zip(&mut st.spun) {
            r.field = if win { 0 } else { r.hits };
            *spun = true;
        }
        st.by_player
    };
    s.resolve_strike(by, &assets()).unwrap();
}

// Economy

#[test]
fn heroes_gather_what_has_piled_up() {
    let a = assets();
    let mut s = new_game(&["mole_guild", "cat_republic"], 3);
    // An unvisited tile keeps producing.
    let far = s.tiles.values().find(|t| t.heroes.is_empty() && !t.nodes.is_empty()).unwrap().clone();
    let made = a.production(&far.nodes);
    for _ in 0..3 {
        pass_all(&mut s, &a);
    }
    assert_eq!(s.round, 4);
    assert_eq!(s.tile(far.coord).unwrap().stock, made.scaled(3 + a.rules.economy.starting_rounds));
    // Someone who ends the round there takes everything.
    let hero = targeting::own_heroes(&s.tiles, 0)[0];
    let i = s.tile(hero.1).unwrap().heroes.iter().position(|h| h.id == hero.0).unwrap();
    let h = s.tile_mut(hero.1).unwrap().heroes.remove(i);
    s.tile_mut(far.coord).unwrap().heroes.push(h);
    let before = s.players[0].resources.clone();
    let expected = s.income_report(0, &a).income;
    pass_all(&mut s, &a);
    let after = &s.players[0].resources;
    assert_eq!(after.food - before.food, expected.food);
    assert!(expected.food >= 4 * made.food);
    assert!(s.tile(far.coord).unwrap().stock.is_empty());
}

#[test]
fn gathering_and_building_need_a_tile_free_of_enemies() {
    let a = assets();
    for card in ["foraging_party", "plant_orchard"] {
        let mut s = arena();
        rich(&mut s, 0);
        let hero = place(&mut s, P0, "rogue", &[]);
        let foe = place(&mut s, P1, "rogue", &[]);
        let uid = give(&mut s, 0, card);
        let e = a.card(card).unwrap().parsed.effect.clone();
        let needs = e.targets();
        let act = PlayAction { card_uid: uid, hero: needs.hero.then_some(hero), tile: needs.tile.map(|_| ARENA), ..Default::default() };
        assert!(s.validate_play(0, &act, &a).is_err(), "{card}");
        assert!(!needs.hero || !targeting::hero_targets(&s.tiles, 0, &e).contains(&hero));
        s.tile_mut(ARENA).unwrap().heroes.retain(|h| h.id != foe);
        s.validate_play(0, &act, &a).unwrap();
    }
}

#[test]
fn repair_cards_charge_the_price_printed_on_the_item() {
    let a = assets();
    let mut s = arena();
    rich(&mut s, 0);
    let hero = place(&mut s, P0, "berserk", &["hammer", "bandage"]);
    for i in &mut s.hero_mut(hero).unwrap().items {
        i.uses = 0;
    }
    let (hammer, bandage) = (s.hero(hero).unwrap().items[0].uid, s.hero(hero).unwrap().items[1].uid);
    let uid = give(&mut s, 0, "field_repairs");
    let act = |item| PlayAction { card_uid: uid, item: Some(item), ..Default::default() };
    assert!(s.validate_play(0, &act(bandage), &a).is_err(), "consumables cannot be repaired");
    s.players[0].resources.metal = 0;
    assert!(s.validate_play(0, &act(hammer), &a).is_err(), "a hammer needs metal");
    s.players[0].resources.metal = 5;
    let before = s.players[0].resources.clone();
    play(&mut s, 0, act(hammer));
    assert_eq!(s.hero(hero).unwrap().items[0].uses, 7);
    let after = &s.players[0].resources;
    assert_eq!((before.wood - after.wood, before.metal - after.metal), (2, 1));
}

#[test]
fn items_never_mend_by_waiting_but_heroes_heal() {
    let a = assets();
    let mut s = arena();
    let hero = place(&mut s, P0, "berserk", &["axe"]);
    let h = s.hero_mut(hero).unwrap();
    (h.hp, h.items[0].uses) = (5, 1);
    pass_all(&mut s, &a);
    let h = s.hero(hero).unwrap();
    assert_eq!((h.hp, h.items[0].uses), (7, 1));
}

#[test]
fn the_whole_map_is_visible_and_ordinary_tiles_are_unguarded() {
    let s = new_game(&["raccoons", "cat_republic"], 7);
    let v = s.view_for(0, &assets(), &[true, true]);
    assert_eq!(v.tiles.len(), 37);
    assert!(v.tiles.values().all(|t| !t.config_id.is_empty()));
    for t in v.tiles.values().filter(|t| t.coord != HexCoord::CENTER && t.palace_of.is_none()) {
        assert!(t.heroes.is_empty());
    }
}

#[test]
fn march_cards_move_heroes_anywhere_in_reach() {
    let mut s = new_game(&["raccoons", "mole_guild"], 4);
    let (hero, home) = targeting::own_heroes(&s.tiles, 0)[0];
    let uid = give(&mut s, 0, "march");
    rich(&mut s, 0);
    let to = targeting::move_destinations(&s.tiles, hero, 2).into_iter().find(|c| c.distance(home) == 2).unwrap();
    play(&mut s, 0, PlayAction { card_uid: uid, hero: Some(hero), tile: Some(to), ..Default::default() });
    assert_eq!(s.find_hero_tile(hero), Some(to));
}

#[test]
fn exploring_a_ruin_wakes_guards_and_enriches_the_tile() {
    let a = assets();
    let mut s = new_game(&["raccoons", "mole_guild"], 11);
    rich(&mut s, 0);
    let uid = give(&mut s, 0, "search_the_ruins");
    let ruin = s.tiles.values().find(|t| t.ruin.is_some()).unwrap().coord;
    // No hero there yet.
    let act = PlayAction { card_uid: uid, tile: Some(ruin), ..Default::default() };
    assert!(s.submit_turn(0, TurnAction::Play(act.clone()), &a).is_err());
    let mut h = new_hero(&a, "rogue", P0, 2, &mut s.ids);
    h.hp = 8;
    s.tile_mut(ruin).unwrap().heroes.push(h);
    let before = s.tile(ruin).unwrap().clone();
    play(&mut s, 0, act);
    let t = s.tile(ruin).unwrap();
    assert!(t.sides().contains(&Side::Neutral));
    assert!(t.nodes.len() > before.nodes.len());
    assert!(t.stock.total() > before.stock.total());
    assert!(!t.loot.is_empty());
    assert!(s.players[0].pending_event.is_some());
    assert!(targeting::tile_targets(&s.tiles, 0, TileTarget::Ruin, None, 1).is_empty(), "a ruin is explored once");
}

// Market and items

#[test]
fn the_market_is_one_mixed_deck() {
    let s = new_game(&["raccoons", "mole_guild"], 1);
    let all: Vec<&MarketCard> = s.market.deck.iter().chain(&s.market.hand).collect();
    for kind in CardKind::ALL {
        assert!(all.iter().any(|c| c.kind == kind), "{kind:?}");
    }
    assert_eq!(s.market.hand.len(), assets().rules.market.hand);
}

#[test]
fn two_buyers_roll_for_a_card_and_both_slots_stay_valid() {
    let a = assets();
    let mut s = new_game(&["raccoons", "mole_guild", "cat_republic"], 5);
    s.market.hand[0] = MarketCard { kind: CardKind::Item, id: "mace".into() };
    s.market.hand[1] = MarketCard { kind: CardKind::Hero, id: "paladin".into() };
    for (p, index) in [(0, 0), (1, 0), (2, 1)] {
        rich(&mut s, p);
        let uid = give(&mut s, p, "trade_caravan");
        let market = Some(MarketPick { index, card: s.market.hand[index].clone() });
        s.submit_turn(p, TurnAction::Play(PlayAction { card_uid: uid, market, ..Default::default() }), &a).unwrap();
    }
    let maces = (0..2).map(|p| s.players[p].stash.iter().filter(|i| i.config_id == "mace").count()).sum::<usize>();
    assert_eq!(maces, 1, "exactly one player bought the mace");
    assert_eq!(targeting::own_heroes(&s.tiles, 2).len(), 2, "the paladin starts at home");
    assert!(s.players[2].discard.iter().any(|c| c.config_id == "propaganda_pamphlet"), "the cats protest");
    assert_eq!(s.market.hand.len(), a.rules.market.hand - 2);
}

#[test]
fn items_respect_class_and_slots() {
    let a = assets();
    let mut s = arena();
    let paladin = place(&mut s, P0, "paladin", &["mace"]);
    let rogue = place(&mut s, P0, "rogue", &[]);
    let hammer = new_item(&a, "hammer", &mut s.ids);
    let mace = new_item(&a, "mace", &mut s.ids);
    let (h, m) = (hammer.uid, mace.uid);
    s.players[0].stash.extend([hammer, mace]);
    assert!(s.move_item(0, h, Some(paladin), &a).is_err(), "only a berserk swings the hammer");
    assert!(s.move_item(1, m, Some(paladin), &a).is_err(), "not your item");
    s.move_item(0, m, Some(paladin), &a).unwrap();
    assert_eq!(s.hero(paladin).unwrap().items.len(), 1, "the old mace was swapped out");
    assert_eq!(s.players[0].stash.len(), 2);
    for _ in 0..4 {
        let i = new_item(&a, "bandage", &mut s.ids);
        let uid = i.uid;
        s.players[0].stash.push(i);
        s.move_item(0, uid, Some(rogue), &a).unwrap();
    }
    assert_eq!(s.hero(rogue).unwrap().items.len(), Slot::Utility.capacity());
    // Armor raises the maximum; taking it off lowers HP again.
    let leather = new_item(&a, "leather_armor", &mut s.ids);
    let l = leather.uid;
    s.players[0].stash.push(leather);
    s.move_item(0, l, Some(rogue), &a).unwrap();
    assert_eq!(stats(s.hero(rogue).unwrap(), &a).hp, 10);
    s.hero_mut(rogue).unwrap().hp = 10;
    s.move_item(0, l, None, &a).unwrap();
    assert_eq!(hp(&s, rogue), 8);
}

// Combat

#[test]
fn heroes_act_by_initiative_and_orders_stay_secret() {
    let mut s = arena();
    let slow = place(&mut s, P0, "paladin", &["mace"]);
    let fast = place(&mut s, P1, "berserk", &["axe"]);
    s.begin_combat(&assets());
    assert_eq!(duel(&s).queue, vec![fast, slow]);
    order(&mut s, slow, "Blunt Force", &[fast]);
    let theirs = |s: &GameState| s.view_for(1, &assets(), &[true, true]).combat.unwrap().fighters.iter().find(|f| f.hero == slow).unwrap().order.clone();
    assert!(theirs(&s).is_none());
    order(&mut s, fast, "Slice", &[slow]);
    assert!(theirs(&s).is_some(), "an attacked hero shows its order");
}

#[test]
fn kukri_wounds_and_uses_durability() {
    let mut s = arena();
    let doc = place(&mut s, P0, "plague_doctor", &["rusty_kukri"]);
    let foe = place(&mut s, P1, "berserk", &[]);
    s.begin_combat(&assets());
    order(&mut s, doc, "Slice", &[foe]);
    submit(&mut s, foe, Order::Wait);
    let rolls = duel(&s).strike.as_ref().unwrap().rolls.clone();
    assert_eq!((rolls[0].hits, rolls[0].blanks), (2, 2));
    assert_eq!((rolls[1].effect, rolls[1].hits, rolls[1].blanks), (Some(Effect::Infection), 3, 8));
    strike(&mut s, true);
    // 3 damage, then 2 bleeding + 1 infection at the end of the round.
    assert_eq!(hp(&s, foe), 12 - 3 - 3);
    assert_eq!(fx(&s, foe, Effect::Bleeding), 2);
    assert_eq!(fx(&s, foe, Effect::Infection), 2, "untreated infection grows");
    assert_eq!(s.hero(doc).unwrap().items[0].uses, 4);
}

#[test]
fn a_miss_does_nothing() {
    let mut s = arena();
    let a = place(&mut s, P0, "berserk", &["axe"]);
    let b = place(&mut s, P1, "berserk", &[]);
    s.begin_combat(&assets());
    order(&mut s, a, "Dice", &[b]);
    submit(&mut s, b, Order::Wait);
    strike(&mut s, false);
    assert_eq!((hp(&s, b), fx(&s, b, Effect::Bleeding)), (12, 0));
}

#[test]
fn effects_change_the_wheel() {
    let mut s = arena();
    let a = place(&mut s, P0, "berserk", &["axe"]);
    let b = place(&mut s, P1, "berserk", &[]);
    s.begin_combat(&assets());
    set_fx(&mut s, a, Effect::Oily, 2);
    set_fx(&mut s, a, Effect::Stunned, 1);
    set_fx(&mut s, a, Effect::Curse, 3);
    set_fx(&mut s, a, Effect::Strength, 2);
    set_fx(&mut s, b, Effect::Marked, 2);
    order(&mut s, a, "Slice", &[b]);
    submit(&mut s, b, Order::Wait);
    let r = duel(&s).strike.as_ref().unwrap().rolls[0].clone();
    assert_eq!((r.hits, r.blanks), (6, 4 + 2 + 1 + 2 - 2));
    strike(&mut s, true);
    assert_eq!(hp(&s, b), 12 - 7, "strength adds to the damage");
    // Fading at the end of the round; oil stays until burned.
    let left = [Effect::Oily, Effect::Stunned, Effect::Curse, Effect::Strength].map(|e| fx(&s, a, e));
    assert_eq!(left, [2, 0, 2, 1]);
    assert_eq!(fx(&s, b, Effect::Marked), 1);
}

#[test]
fn fire_burns_oil_for_double_damage() {
    let mut s = arena();
    let a = place(&mut s, P0, "pyromaniac", &["soldering_iron"]);
    let b = place(&mut s, P1, "berserk", &[]);
    s.begin_combat(&assets());
    set_fx(&mut s, b, Effect::Oily, 3);
    order(&mut s, a, "Burn", &[b]);
    submit(&mut s, b, Order::Wait);
    strike(&mut s, true);
    assert_eq!((hp(&s, b), fx(&s, b, Effect::Oily)), (6, 0));
}

#[test]
fn a_pyromaniac_cools_down_twice_as_fast() {
    let mut s = arena();
    let a = place(&mut s, P0, "pyromaniac", &["soldering_iron"]);
    let b = place(&mut s, P1, "berserk", &[]);
    s.begin_combat(&assets());
    order(&mut s, a, "Heat Up", &[]);
    submit(&mut s, b, Order::Wait);
    assert_eq!(fx(&s, a, Effect::Strength), 3);
}

#[test]
fn body_guard_takes_the_hit_and_retaliates() {
    let mut s = arena();
    let paladin = place(&mut s, P0, "paladin", &[]);
    let rogue = place(&mut s, P0, "rogue", &[]);
    let foe = place(&mut s, P1, "berserk", &["axe"]);
    s.begin_combat(&assets());
    // The berserk is faster, yet the guard already stands.
    order(&mut s, paladin, "Body Guard", &[rogue]);
    submit(&mut s, rogue, Order::Wait);
    order(&mut s, foe, "Slice", &[rogue]);
    strike(&mut s, true);
    assert_eq!((hp(&s, rogue), hp(&s, paladin), hp(&s, foe)), (8, 14 - 5, 12 - 2));
}

#[test]
fn thrown_daggers_ignore_retaliation() {
    let mut s = arena();
    let rogue = place(&mut s, P0, "rogue", &["dagger_set"]);
    let paladin = place(&mut s, P1, "paladin", &["scutum_shield"]);
    s.begin_combat(&assets());
    order(&mut s, rogue, "Throw", &[paladin]);
    order(&mut s, paladin, "Brace", &[]);
    strike(&mut s, true);
    assert_eq!((hp(&s, rogue), hp(&s, paladin)), (8, 14), "5 defense soak 3 damage");
    assert_eq!(fx(&s, paladin, Effect::Defense), 0, "defense is gone after the round");
    order(&mut s, rogue, "Double Trouble", &[paladin]);
    order(&mut s, paladin, "Brace", &[]);
    strike(&mut s, true);
    assert_eq!(hp(&s, rogue), 6);
}

#[test]
fn grabbing_the_blade_parries_but_a_hammer_breaks_through() {
    let mut s = arena();
    let a = place(&mut s, P0, "berserk", &["hammer"]);
    let b = place(&mut s, P1, "berserk", &[]);
    let c = place(&mut s, P0, "paladin", &["mace"]);
    s.begin_combat(&assets());
    submit(&mut s, a, Order::Wait);
    order(&mut s, b, "Grab the Blade", &[]);
    order(&mut s, c, "Blunt Force", &[b]);
    strike(&mut s, true);
    assert_eq!((hp(&s, b), hp(&s, c)), (12 - 5, 14 - 3));
    assert_eq!((fx(&s, b, Effect::Daze), fx(&s, c, Effect::Daze)), (0, 1), "the attacker is dazed, minus one at round end");
    order(&mut s, a, "Blunt Force", &[b]);
    order(&mut s, b, "Grab the Blade", &[]);
    submit(&mut s, c, Order::Wait);
    strike(&mut s, true);
    assert_eq!(hp(&s, b), 7 - 4);
}

#[test]
fn resisted_bleeding_gets_its_own_wheel() {
    let mut s = arena();
    let a = place(&mut s, P0, "berserk", &["axe"]);
    let b = place(&mut s, P1, "paladin", &[]);
    s.begin_combat(&assets());
    order(&mut s, a, "Dice", &[b]);
    submit(&mut s, b, Order::Wait);
    let r = &duel(&s).strike.as_ref().unwrap().rolls;
    assert_eq!((r[1].effect, r[1].hits, r[1].blanks), (Some(Effect::Bleeding), 3, 4 + 2));
}

#[test]
fn lethal_hits_must_go_to_an_item_but_bleeding_cannot() {
    let a = assets();
    let mut s = arena();
    let foe = place(&mut s, P0, "berserk", &["axe"]);
    let hero = place(&mut s, P1, "berserk", &["chain_armor", "bandage"]);
    s.hero_mut(hero).unwrap().hp = 3;
    s.begin_combat(&a);
    order(&mut s, foe, "Slice", &[hero]);
    submit(&mut s, hero, Order::Wait);
    strike(&mut s, true);
    assert_eq!(duel(&s).step, DuelStep::Absorb);
    let armor = s.hero(hero).unwrap().items[0].uid;
    assert!(s.absorb_hit(0, armor, &a).is_err(), "the defender chooses");
    s.absorb_hit(1, armor, &a).unwrap();
    assert_eq!((hp(&s, hero), s.hero(hero).unwrap().items[0].uses), (3, 7));
    set_fx(&mut s, hero, Effect::Bleeding, 3);
    submit(&mut s, foe, Order::Wait);
    submit(&mut s, hero, Order::Wait);
    assert!(s.hero(hero).is_none(), "bled to death");
    assert_eq!(s.phase, Phase::Turn, "the battle is over");
    assert!(s.players[0].stash.iter().any(|i| i.uid == armor), "the winner loots the armor");
}

#[test]
fn broken_items_are_useless_until_repaired() {
    let a = assets();
    let mut s = arena();
    let hero = place(&mut s, P0, "berserk", &["axe", "leather_armor", "large_toolbox"]);
    let foe = place(&mut s, P1, "berserk", &[]);
    for i in &mut s.hero_mut(hero).unwrap().items[..2] {
        i.uses = 0;
    }
    assert_eq!(stats(s.hero(hero).unwrap(), &a).hp, 12, "no bonus from broken leather");
    s.begin_combat(&a);
    let axe = s.hero(hero).unwrap().items[0].uid;
    let broken = PlannedAction { source: ActionSource::Item { uid: axe, index: 0 }, targets: vec![foe], repair: None };
    assert!(s.submit_order(0, hero, Order::Act { actions: vec![broken] }, &a).is_err());
    let fix = PlannedAction { repair: Some(axe), ..plan(&s, hero, "Proper Repair", &[hero]) };
    submit(&mut s, hero, Order::Act { actions: vec![fix] });
    submit(&mut s, foe, Order::Wait);
    assert_eq!(s.hero(hero).unwrap().items[0].uses, 5);
}

#[test]
fn only_quick_items_allow_a_second_action() {
    let a = assets();
    let mut s = arena();
    let hero = place(&mut s, P0, "paladin", &["mace", "small_shield"]);
    let foe = place(&mut s, P1, "berserk", &["axe"]);
    s.begin_combat(&a);
    let (hit, pray, block) = (plan(&s, hero, "Blunt Force", &[foe]), plan(&s, hero, "Pray", &[hero]), plan(&s, hero, "Quick Block", &[]));
    assert!(s.submit_order(0, hero, Order::Act { actions: vec![hit.clone(), pray] }, &a).is_err());
    submit(&mut s, hero, Order::Act { actions: vec![block, hit] });
    order(&mut s, foe, "Slice", &[hero]);
    strike(&mut s, true); // the faster axe: 5 damage, 2 blocked
    assert_eq!(hp(&s, hero), 14 - 3);
    strike(&mut s, true); // the mace still follows
    assert_eq!(hp(&s, foe), 12 - 5);
}

#[test]
fn retreat_opens_after_three_rounds_and_gathers_nothing() {
    let a = assets();
    let mut s = arena();
    let x = place(&mut s, P0, "paladin", &[]);
    let y = place(&mut s, P1, "paladin", &[]);
    s.begin_combat(&a);
    let to = targeting::retreat_targets(&s.tiles, P0, ARENA)[0];
    for _ in 0..3 {
        assert!(s.submit_order(0, x, Order::Retreat { to }, &a).is_err());
        submit(&mut s, x, Order::Wait);
        submit(&mut s, y, Order::Wait);
    }
    let stock = s.tile(to).unwrap().stock.clone();
    submit(&mut s, y, Order::Wait);
    submit(&mut s, x, Order::Retreat { to });
    assert_eq!(s.phase, Phase::Turn);
    assert_eq!(s.find_hero_tile(x), Some(to));
    assert!(s.tile(to).unwrap().stock.total() >= stock.total(), "nothing was gathered there");
    assert!(s.tile(ARENA).unwrap().stock.is_empty(), "the winner gathered the arena");
}

#[test]
fn acid_and_hemorrhage_pay_off_bleeding() {
    let mut s = arena();
    let rogue = place(&mut s, P0, "rogue", &["bottle_of_acid"]);
    let cultist = place(&mut s, P0, "blood_occultist", &[]);
    let foe = place(&mut s, P1, "cave_bear", &[]);
    s.hero_mut(cultist).unwrap().hp = 2;
    s.begin_combat(&assets());
    set_fx(&mut s, foe, Effect::Bleeding, 2);
    order(&mut s, cultist, "Hemorrhage", &[foe]);
    order(&mut s, rogue, "Into the Wound", &[foe]);
    submit(&mut s, foe, Order::Wait);
    // Equal initiative: the bear waits first, then the two in order of arrival.
    while s.combat.as_ref().and_then(|c| c.duel.as_ref()).is_some_and(|d| d.strike.is_some()) {
        strike(&mut s, true);
    }
    assert_eq!(hp(&s, foe), 18 - 6, "acid removed the bleeding before the occultist struck");
    assert_eq!(hp(&s, cultist), 2);
    set_fx(&mut s, foe, Effect::Bleeding, 3);
    order(&mut s, cultist, "Hemorrhage", &[foe]);
    submit(&mut s, rogue, Order::Wait);
    submit(&mut s, foe, Order::Wait);
    strike(&mut s, true);
    assert_eq!(hp(&s, foe), 12 - 6 - 3);
    assert_eq!(hp(&s, cultist), 2 + 3);
}

#[test]
fn regeneration_and_meditation_heal() {
    let mut s = arena();
    let a = place(&mut s, P0, "berserk", &["meditation_book"]);
    let b = place(&mut s, P0, "paladin", &["healing_herbs"]);
    let c = place(&mut s, P1, "paladin", &[]);
    s.hero_mut(a).unwrap().hp = 1;
    s.begin_combat(&assets());
    set_fx(&mut s, a, Effect::Strength, 3);
    order(&mut s, a, "Breathe", &[]);
    order(&mut s, b, "Chew", &[a]);
    submit(&mut s, c, Order::Wait);
    assert_eq!(hp(&s, a), 1 + 6 + 3);
    assert_eq!((fx(&s, a, Effect::Regeneration), fx(&s, a, Effect::Stunned)), (2, 1));
}

#[test]
fn neutral_controller_is_never_the_opponent() {
    let mut s = arena();
    place(&mut s, Side::Neutral, "grey_wolf", &[]);
    place(&mut s, P1, "paladin", &[]);
    s.begin_combat(&assets());
    assert_eq!(duel(&s).neutral_controller, Some(0));
}

#[test]
fn three_way_gauntlet_leaves_one_side() {
    let a = assets();
    let mut s = new_game(&["raccoons", "mole_guild", "zombie_fungus"], 33);
    s.tile_mut(ARENA).unwrap().ruin = None;
    for p in 0..3 {
        place(&mut s, Side::Player(p), "berserk", &["axe"]);
    }
    s.begin_combat(&a);
    assert_eq!((duel(&s).champion, duel(&s).challenger), (P1, Side::Player(2)), "latest entrants fight first");
    assert_eq!(duel(&s).remaining, vec![P0]);
    run_combat(&mut s, &a);
    assert!(s.tile(ARENA).unwrap().sides().len() <= 1);
    assert_eq!((s.phase, s.round), (Phase::Turn, 2));
}

#[test]
fn a_player_without_heroes_gets_a_new_one() {
    let a = assets();
    let mut s = new_game(&["raccoons", "mole_guild"], 2);
    for t in s.tiles.values_mut() {
        t.heroes.retain(|h| h.owner != P0);
    }
    pass_all(&mut s, &a);
    let heroes = targeting::own_heroes(&s.tiles, 0);
    assert_eq!(heroes.len(), 1);
    let h = s.hero(heroes[0].0).unwrap();
    assert_eq!(h.config_id, s.players[0].class);
    assert_eq!(h.items.len(), 5);
}

#[test]
fn holding_the_center_scores_and_wins() {
    let a = assets();
    let mut s = new_game(&["raccoons", "mole_guild"], 44);
    s.settings.win_points = 2;
    for _ in 0..2 {
        // Clear any Coalition so only the scoring is tested.
        s.tile_mut(HexCoord::CENTER).unwrap().heroes.clear();
        let h = new_hero(&a, "paladin", P0, 5, &mut s.ids);
        s.tile_mut(HexCoord::CENTER).unwrap().heroes.push(h);
        s.finish_round(&a);
    }
    assert_eq!((s.winner, s.phase), (Some(0), Phase::Finished));
}

#[test]
fn saves_round_trip_in_every_combat_step() {
    let a = assets();
    let dir = std::env::temp_dir().join(format!("rex_state_test_{}", std::process::id()));
    let path = dir.join("lobby.toml");
    let check = |s: &GameState| {
        s.save_file(&path).unwrap();
        assert_eq!(&GameState::load_file(&path).unwrap(), s);
    };
    let mut s = new_game(&["raccoons", "cat_republic"], 99);
    s.players[1].submitted = Some(TurnAction::Pass);
    check(&s);
    let mut s = arena();
    let foe = place(&mut s, P0, "plague_doctor", &["rusty_kukri"]);
    let hero = place(&mut s, P1, "paladin", &["mace", "bandage"]);
    s.hero_mut(hero).unwrap().hp = 1;
    s.begin_combat(&a);
    check(&s);
    order(&mut s, foe, "Slice", &[hero]);
    check(&s);
    order(&mut s, hero, "Blunt Force", &[foe]);
    assert_eq!(duel(&s).step, DuelStep::Spin);
    check(&s);
    strike(&mut s, true);
    assert_eq!(duel(&s).step, DuelStep::Absorb);
    check(&s);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn starting_decks_have_twelve_cards_with_enough_movement() {
    let a = assets();
    for (id, f) in &a.factions {
        assert_eq!(f.starting_deck.cards.values().sum::<i32>(), 12, "{id}");
        let moves: i32 = f.starting_deck.cards.iter().filter(|(c, _)| a.card(c).unwrap().parsed.effect.move_tiles.is_some()).map(|(_, n)| n).sum();
        assert!(moves >= 4, "{id}");
        let repairs: i32 = f.starting_deck.cards.iter().filter(|(c, _)| a.card(c).unwrap().parsed.effect.repair_item.is_some()).map(|(_, n)| n).sum();
        assert_eq!(repairs, 2, "{id}");
    }
    for e in a.events.values() {
        assert!(e.options.iter().any(|o| o.cost.is_empty()), "{} needs a free option", e.required.title);
    }
}

#[test]
fn bots_play_whole_games() {
    let a = assets();
    for seed in 0..12 {
        let s = play_game(&["raccoons", "zombie_fungus", "cat_republic", "mole_guild"], seed, 12, &a);
        assert!(s.phase == Phase::Finished || s.round >= 12, "seed {seed} stopped in round {}", s.round);
        s.to_toml().unwrap();
    }
}
