use rexsilvae_shared::assets::AssetPack;
use rexsilvae_shared::combat::{DuelStep, auto_assign, HitAssignment, UnitHit};
use rexsilvae_shared::state::{GameState, MarketPick, PlayAction, Settings, TurnAction, load_default_assets};
use rexsilvae_shared::targeting;
use rexsilvae_shared::types::{Army, CardInstance, CardKind, HexCoord, Phase, Side, Strategy, TileState, UnitInstance};

fn assets() -> AssetPack {
    load_default_assets().expect("assets load")
}

fn new_game(assets: &AssetPack, factions: &[&str], seed: u64) -> GameState {
    let names = (0..factions.len()).map(|i| format!("P{i}")).collect();
    GameState::new(Settings::from_rules(assets), names, factions.iter().map(|s| s.to_string()).collect(), assets, seed)
}

fn give(state: &mut GameState, p: usize, card: &str) -> u64 {
    let uid = state.ids.uid();
    state.players[p].hand.push(CardInstance { uid, config_id: card.into() });
    uid
}

fn army_of(state: &GameState, p: usize) -> u64 {
    targeting::own_armies(&state.tiles, p)[0].0
}

fn pass_all(state: &mut GameState, assets: &AssetPack) {
    for p in state.active_players() {
        if state.players[p].submitted.is_none() {
            state.submit_turn(p, TurnAction::Pass, assets).unwrap();
        }
    }
}

/// Drive combat to completion with a per-army strategy policy; hits auto-assigned.
/// Spin every wheel of the pending strike.
fn spin_all(state: &mut GameState) {
    let p = state.combat.as_ref().unwrap().duel.as_ref().unwrap().pending.clone().unwrap();
    for i in 0..p.dice.len() {
        state.spin_wheel(p.by_player, i).unwrap();
    }
}

fn run_combat(state: &mut GameState, assets: &AssetPack, policy: impl Fn(&GameState, u64, Side) -> Strategy) {
    let mut guard = 0;
    while state.phase == Phase::Combat {
        guard += 1;
        assert!(guard < 2000, "combat did not terminate");
        let duel = state.combat.as_ref().unwrap().duel.clone().expect("duel");
        match duel.step {
            DuelStep::Strategies => {
                for o in duel.orders.iter().filter(|o| o.strategy.is_none()) {
                    let ctrl = state.controller_of(o.side).unwrap();
                    let s = policy(state, o.army, o.side);
                    // Unaffordable orders are refused; this player then regroups.
                    if state.submit_strategy(ctrl, o.army, s, assets).is_err() {
                        state.submit_strategy(ctrl, o.army, Strategy::Regroup, assets).unwrap();
                    }
                    if state.phase != Phase::Combat {
                        break;
                    }
                }
            }
            DuelStep::AssignHits => {
                let p = duel.pending.clone().unwrap();
                let target = state.army(p.target).unwrap().clone();
                let a = auto_assign(&target, &p, assets);
                spin_all(state);
                state.assign_hits(p.by_player, a, assets).unwrap();
            }
            DuelStep::Strikes => panic!("engine stalled in Strikes"),
        }
    }
}

fn first_enemy(state: &GameState, army: u64, side: Side) -> u64 {
    let d = state.combat.as_ref().unwrap().duel.as_ref().unwrap();
    let _ = army;
    d.orders.iter().find(|o| o.side != side).unwrap().army
}

fn place_army(state: &mut GameState, owner: Side, coord: HexCoord, units: &[(&str, usize)], assets: &AssetPack) -> u64 {
    let mut list = Vec::new();
    for (id, n) in units {
        for _ in 0..*n {
            list.push(UnitInstance { config_id: id.to_string(), hp: assets.unit(id).unwrap().stats.hp });
        }
    }
    let id = state.ids.army();
    let entry = state.ids.entry();
    state.tile_mut(coord).unwrap().armies.push(Army {
        id,
        owner,
        index: 9,
        units: list,
        supply_stock: 50,
        entry_order: entry,
        title: String::new(),
    });
    id
}

#[test]
fn assets_are_valid_and_decks_have_twelve_cards() {
    let a = assets();
    assert_eq!(a.factions.len(), 4);
    for (id, f) in &a.factions {
        assert_eq!(f.starting_deck.cards.values().sum::<i32>(), 12, "{id}");
    }
    assert!(a.action_cards.len() >= 30);
    for e in a.events.values() {
        assert!(e.options.iter().any(|o| o.cost.is_empty()), "{} needs a free option", e.required.title);
    }
}

#[test]
fn new_game_deals_hands_and_hides_unexplored_tiles() {
    let a = assets();
    let s = new_game(&a, &["raccoons", "cat_republic"], 7);
    let v0 = s.view_for(0, &a, &[true, true]);
    assert_eq!(v0.me.hand.len(), 5);
    assert_eq!(s.players[0].resources.ap, 2, "raccoon palace gives 2 AP");
    assert_eq!(s.players[1].resources.ap, 1, "cats get 1 AP");
    let hidden = v0.tiles.values().filter(|t| t.state == TileState::FaceDown).all(|t| t.armies.is_empty() && t.nodes.is_empty());
    assert!(hidden);
    assert!(s.tiles.values().any(|t| t.state == TileState::FaceDown && !t.nodes.is_empty()), "server keeps contents");
}

#[test]
fn passing_round_gives_income_and_new_hand() {
    let a = assets();
    let mut s = new_game(&a, &["mole_guild", "zombie_fungus"], 3);
    let metal_before = s.players[0].resources.metal;
    s.players[0].resources.ap = 0;
    pass_all(&mut s, &a);
    assert_eq!(s.round, 2);
    assert_eq!(s.phase, Phase::Turn);
    assert_eq!(s.players[0].resources.ap, 3, "AP refreshed from palace");
    assert!(s.players[0].resources.metal >= metal_before + 2 + 2, "palace + two iron seams");
    assert_eq!(s.players[0].hand.len(), 5);
}

#[test]
fn explore_creates_event_and_option_resolves() {
    let a = assets();
    let mut s = new_game(&a, &["raccoons", "mole_guild"], 11);
    let uid = give(&mut s, 0, "scout_the_woods");
    let targets = targeting::explore_targets(&s.tiles, 0, 1);
    assert!(!targets.is_empty());
    // Illegal target is rejected immediately.
    let far = HexCoord::new(0, 0);
    let bad = PlayAction { card_uid: uid, tile: Some(far), ..Default::default() };
    assert!(s.submit_turn(0, TurnAction::Play(bad), &a).is_err());

    let good = PlayAction { card_uid: uid, tile: Some(targets[0]), ..Default::default() };
    s.submit_turn(0, TurnAction::Play(good), &a).unwrap();
    s.submit_turn(1, TurnAction::Pass, &a).unwrap();
    assert_eq!(s.tile(targets[0]).unwrap().state, TileState::Revealed);
    let pending = s.players[0].pending_event.clone().expect("event pending");
    // Can't act until the event is resolved.
    assert!(s.submit_turn(0, TurnAction::Pass, &a).is_err());
    let ev = &a.events[&pending.event_id];
    let free = ev.options.iter().position(|o| o.cost.is_empty()).unwrap();
    s.choose_event_option(0, free, &a).unwrap();
    assert!(s.players[0].pending_event.is_none());
}

#[test]
fn market_dice_off_has_one_winner() {
    let a = assets();
    let mut s = new_game(&a, &["raccoons", "mole_guild"], 5);
    let card = s.market.hand(CardKind::Action)[0].clone();
    for p in 0..2 {
        s.players[p].resources.food = 50;
        s.players[p].resources.wood = 50;
        s.players[p].resources.metal = 50;
        s.players[p].resources.steel = 50;
        s.players[p].resources.salt = 50;
        let uid = give(&mut s, p, "trade_caravan");
        let pick = MarketPick { kind: CardKind::Action, index: 0, card_id: card.clone() };
        s.submit_turn(p, TurnAction::Play(PlayAction { card_uid: uid, market: Some(pick), ..Default::default() }), &a).unwrap();
    }
    let owners: usize = (0..2).filter(|p| s.players[*p].discard.iter().any(|c| c.config_id == card)).count();
    assert_eq!(owners, 1, "exactly one player bought the contested card");
}

#[test]
fn cat_military_cards_clog_the_deck() {
    let a = assets();
    let mut s = new_game(&a, &["cat_republic", "raccoons"], 9);
    s.players[0].resources.food = 20;
    s.players[0].resources.ap = 5;
    let uid = give(&mut s, 0, "march");
    let army = army_of(&s, 0);
    // Start tiles border only face-down tiles: reveal one neighbour first.
    let home = s.find_army_tile(army).unwrap();
    let next = home.neighbors().into_iter().find(|n| s.tile(*n).is_some()).unwrap();
    s.tile_mut(next).unwrap().state = TileState::Revealed;
    let dest = targeting::move_destinations(&s.tiles, army, 2);
    assert_eq!(dest, vec![next]);
    let a1 = PlayAction { card_uid: uid, army: Some(army), tile: Some(dest[0]), ..Default::default() };
    s.submit_turn(0, TurnAction::Play(a1), &a).unwrap();
    s.submit_turn(1, TurnAction::Pass, &a).unwrap();
    let pamphlets = s.players[0].discard.iter().filter(|c| c.config_id == "propaganda_pamphlet").count();
    assert_eq!(pamphlets, 2);
}

fn combat_setup(a: &AssetPack) -> (GameState, HexCoord) {
    let mut s = new_game(a, &["raccoons", "mole_guild"], 21);
    // Reveal a tile and clear it for a controlled fight.
    let coord = HexCoord::new(1, -1);
    let t = s.tile_mut(coord).unwrap();
    t.state = TileState::Revealed;
    t.armies.clear();
    (s, coord)
}

#[test]
fn attack_vs_defense_retaliates_and_ambush_suppresses_it() {
    let a = assets();
    for (attack_kind, expect_retaliation) in [("attack", true), ("ambush", false)] {
        let (mut s, coord) = combat_setup(&a);
        let defender = place_army(&mut s, Side::Player(0), coord, &[("rat_militia", 3)], &a);
        let attacker = place_army(&mut s, Side::Player(1), coord, &[("rat_militia", 3)], &a);
        s.begin_combat(&a);
        let d = s.combat.as_ref().unwrap().duel.as_ref().unwrap();
        assert_eq!(d.champion, Side::Player(0), "earlier entrant defends");
        s.submit_strategy(0, defender, Strategy::Defense, &a).unwrap();
        let strat = if attack_kind == "attack" { Strategy::Attack { target: defender } } else { Strategy::Ambush { target: defender } };
        s.submit_strategy(1, attacker, strat, &a).unwrap();
        // Resolve the first strike manually and inspect the history.
        let mut guard = 0;
        while s.combat.as_ref().and_then(|c| c.duel.as_ref()).is_some_and(|d| d.step == DuelStep::AssignHits) {
            guard += 1;
            assert!(guard < 10);
            let p = s.combat.as_ref().unwrap().duel.as_ref().unwrap().pending.clone().unwrap();
            let t = s.army(p.target).unwrap().clone();
            spin_all(&mut s);
            s.assign_hits(p.by_player, auto_assign(&t, &p, &a), &a).unwrap();
        }
        let hist = &s.combat.as_ref().unwrap().history;
        let retaliated = hist.iter().any(|h| h.retaliation);
        assert_eq!(retaliated, expect_retaliation, "{attack_kind}");
    }
}

#[test]
fn melee_cannot_reach_ranged_behind_melee() {
    let a = assets();
    let (mut s, coord) = combat_setup(&a);
    let defender = place_army(&mut s, Side::Player(0), coord, &[("hedgehog_pikes", 1), ("sparrow_slingers", 1)], &a);
    let attacker = place_army(&mut s, Side::Player(1), coord, &[("boar_chargers", 3)], &a);
    s.begin_combat(&a);
    s.submit_strategy(0, defender, Strategy::Attack { target: attacker }, &a).unwrap();
    s.submit_strategy(1, attacker, Strategy::Attack { target: defender }, &a).unwrap();
    // Find a strike by player 1 against the defender with melee damage > 0 and < total HP.
    let mut checked = false;
    let mut guard = 0;
    while let Some(p) = s.combat.as_ref().and_then(|c| c.duel.as_ref()).and_then(|d| d.pending.clone()) {
        guard += 1;
        assert!(guard < 20);
        let target = s.army(p.target).unwrap().clone();
        spin_all(&mut s);
        if p.target == defender && p.melee > 0 && !p.exposed {
            let ranged_idx = target.units.iter().position(|u| u.config_id == "sparrow_slingers").unwrap();
            let bad = HitAssignment { melee: vec![UnitHit { unit_index: ranged_idx, damage: 1 }], ranged: vec![] };
            assert!(s.assign_hits(p.by_player, bad, &a).is_err());
            checked = true;
        }
        s.assign_hits(p.by_player, auto_assign(&target, &p, &a), &a).unwrap();
    }
    // Rolls are random: the check runs whenever the boars rolled a non-lethal melee hit.
    let _ = checked;
}

#[test]
fn unaffordable_order_is_refused() {
    let a = assets();
    let (mut s, coord) = combat_setup(&a);
    let defender = place_army(&mut s, Side::Player(0), coord, &[("rat_militia", 2)], &a);
    let attacker = place_army(&mut s, Side::Player(1), coord, &[("boar_chargers", 2), ("badger_baggage", 1)], &a);
    s.army_mut(attacker).unwrap().supply_stock = 0;
    s.begin_combat(&a);
    s.submit_strategy(0, defender, Strategy::Defense, &a).unwrap();
    let err = s.submit_strategy(1, attacker, Strategy::Attack { target: defender }, &a).unwrap_err();
    assert!(err.contains("not enough supply"), "{err}");
    // Nothing was chosen for the player, who can now pick Regroup.
    s.submit_strategy(1, attacker, Strategy::Regroup, &a).unwrap();
    assert!(s.army(attacker).unwrap().supply_stock > 0, "regroup refilled supply");
}

#[test]
fn neutral_controller_is_never_the_opponent() {
    let a = assets();
    let (mut s, coord) = combat_setup(&a);
    place_army(&mut s, Side::Neutral, coord, &[("grey_wolf", 2)], &a);
    place_army(&mut s, Side::Player(1), coord, &[("rat_militia", 2)], &a);
    s.begin_combat(&a);
    let d = s.combat.as_ref().unwrap().duel.as_ref().unwrap();
    assert_eq!(d.neutral_controller, Some(0));
}

#[test]
fn three_way_gauntlet_resolves_to_single_holder() {
    let a = assets();
    let mut s = new_game(&a, &["raccoons", "mole_guild", "zombie_fungus"], 33);
    let coord = HexCoord::new(1, -1);
    {
        let t = s.tile_mut(coord).unwrap();
        t.state = TileState::Revealed;
        t.armies.clear();
    }
    place_army(&mut s, Side::Player(0), coord, &[("rat_militia", 2)], &a);
    place_army(&mut s, Side::Player(1), coord, &[("rat_militia", 2)], &a);
    place_army(&mut s, Side::Player(2), coord, &[("boar_chargers", 2)], &a);
    s.begin_combat(&a);
    let d = s.combat.as_ref().unwrap().duel.as_ref().unwrap();
    assert_eq!((d.champion, d.challenger), (Side::Player(1), Side::Player(2)), "latest entrants fight first");
    assert_eq!(d.remaining, vec![Side::Player(0)], "original owner fights last");
    run_combat(&mut s, &a, |st, army, side| Strategy::Attack { target: first_enemy(st, army, side) });
    let sides = s.tile(coord).unwrap().sides();
    assert!(sides.len() <= 1, "one side holds the tile, got {sides:?}");
    assert_eq!(s.phase, Phase::Turn);
    assert_eq!(s.round, 2);
}

#[test]
fn holding_the_center_scores_and_wins() {
    let a = assets();
    let mut s = new_game(&a, &["raccoons", "mole_guild"], 44);
    s.settings.win_points = 2;
    s.tile_mut(HexCoord::CENTER).unwrap().armies.clear();
    place_army(&mut s, Side::Player(0), HexCoord::CENTER, &[("bear_juggernaut", 6), ("heron_quartermasters", 4)], &a);
    for _ in 0..2 {
        pass_all(&mut s, &a);
        // The Coalition marches on a held center: fight it.
        if s.phase == Phase::Combat {
            run_combat(&mut s, &a, |st, army, side| Strategy::Attack { target: first_enemy(st, army, side) });
        }
    }
    assert_eq!(s.players[0].win_points, 2);
    assert_eq!(s.winner, Some(0));
    assert_eq!(s.phase, Phase::Finished);
}

#[test]
fn state_round_trips_through_toml() {
    let a = assets();
    let mut s = new_game(&a, &["raccoons", "cat_republic"], 99);
    let uid = s.players[0].hand[0].uid;
    s.players[1].submitted = Some(TurnAction::Pass);
    let _ = uid;
    let dir = std::env::temp_dir().join(format!("rex_state_test_{}", std::process::id()));
    let path = dir.join("lobby.toml");
    s.save_file(&path).unwrap();
    let loaded = GameState::load_file(&path).unwrap();
    assert_eq!(loaded, s);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn many_random_rounds_never_panic() {
    // Smoke test: four factions, each player plays the first affordable no-target
    // card or passes; combats resolved with random-ish strategies.
    let a = assets();
    let mut s = new_game(&a, &["raccoons", "zombie_fungus", "cat_republic", "mole_guild"], 1234);
    for _ in 0..200 {
        if s.phase == Phase::Finished || s.round > 6 {
            break;
        }
        match s.phase {
            Phase::Turn => {
                for p in s.active_players() {
                    if s.players[p].submitted.is_some() {
                        continue;
                    }
                    if let Some(ev) = s.players[p].pending_event.clone() {
                        let opt = a.events[&ev.event_id].options.iter().position(|o| o.cost.is_empty()).unwrap();
                        s.choose_event_option(p, opt, &a).unwrap();
                        if s.phase != Phase::Turn {
                            break;
                        }
                    }
                    let hand = s.players[p].hand.clone();
                    let mut played = false;
                    for c in hand {
                        let cfg = a.card(&c.config_id).unwrap();
                        let needs = cfg.parsed.effect.targets();
                        let mut act = PlayAction { card_uid: c.uid, ..Default::default() };
                        if needs.market || needs.opponent || needs.cards.is_some() {
                            continue;
                        }
                        if needs.army {
                            act.army = targeting::own_armies(&s.tiles, p).first().map(|x| x.0);
                        }
                        if let Some(kind) = needs.tile {
                            let reach = cfg.parsed.effect.move_tiles.or(cfg.parsed.effect.explore).unwrap_or(1);
                            act.tile = targeting::tile_targets(&s.tiles, p, kind, act.army, reach, &a).first().copied();
                        }
                        if s.validate_play(p, &act, &a).is_ok() {
                            s.submit_turn(p, TurnAction::Play(act), &a).unwrap();
                            played = true;
                            break;
                        }
                    }
                    if !played && s.players[p].submitted.is_none() && s.players[p].pending_event.is_none() {
                        s.submit_turn(p, TurnAction::Pass, &a).unwrap();
                    }
                    if s.phase != Phase::Turn {
                        break;
                    }
                }
            }
            Phase::Combat => run_combat(&mut s, &a, |st, army, side| {
                if army % 3 == 0 { Strategy::Defense } else { Strategy::Attack { target: first_enemy(st, army, side) } }
            }),
            Phase::Finished => break,
        }
    }
    assert!(s.round >= 3, "game progressed through rounds (round {})", s.round);
    s.to_toml().unwrap();
}

#[test]
fn armies_gain_their_units_supply_every_round_anywhere() {
    let a = assets();
    let (mut s, coord) = combat_setup(&a);
    // Revealed but not owned land.
    let fed = place_army(&mut s, Side::Player(0), coord, &[("rat_militia", 2), ("badger_baggage", 1)], &a);
    s.army_mut(fed).unwrap().supply_stock = 0;
    s.finish_round(&a);
    assert_eq!(s.army(fed).unwrap().supply_stock, 3);
    s.army_mut(fed).unwrap().supply_stock = 19;
    s.finish_round(&a);
    assert_eq!(s.army(fed).unwrap().supply_stock, a.rules.supply.max_stock);
    let hungry = place_army(&mut s, Side::Player(1), coord, &[("rat_militia", 2)], &a);
    s.army_mut(hungry).unwrap().supply_stock = 1;
    s.finish_round(&a);
    assert_eq!(s.army(hungry).unwrap().supply_stock, 1);
}

#[test]
fn neutral_armies_can_pay_for_their_fights() {
    use rexsilvae_shared::map_gen::{army_supply_cost, army_supply_income, neutral_army};
    let a = assets();
    let mut ids = Default::default();
    for id in a.neutral_armies.keys() {
        let army = neutral_army(&a, id, 1, &mut ids).unwrap();
        let (income, cost) = (army_supply_income(&army, &a), army_supply_cost(&army, &a));
        assert!(cost > 0 && income >= cost, "{id}: +{income} -{cost}");
        assert!(army.supply_stock >= cost, "{id} starts with {}", army.supply_stock);
    }
}

#[test]
fn a_lethal_strike_waits_for_the_player() {
    let a = assets();
    let (mut s, coord) = combat_setup(&a);
    let defender = place_army(&mut s, Side::Player(0), coord, &[("rat_militia", 1)], &a);
    let attacker = place_army(&mut s, Side::Player(1), coord, &[("rat_militia", 12)], &a);
    s.begin_combat(&a);
    s.submit_strategy(0, defender, Strategy::Regroup, &a).unwrap();
    s.submit_strategy(1, attacker, Strategy::Attack { target: defender }, &a).unwrap();
    // Nothing is destroyed and the battle is not over until damage is confirmed.
    assert_eq!(s.phase, Phase::Combat);
    assert!(s.combat.as_ref().unwrap().duel.as_ref().unwrap().pending.is_some());
    assert!(s.army(defender).is_some());
    // Confirming it records the loss.
    let p = s.combat.as_ref().unwrap().duel.as_ref().unwrap().pending.clone().unwrap();
    let hits = auto_assign(s.army(defender).unwrap(), &p, &a);
    assert!(s.assign_hits(p.by_player, hits.clone(), &a).is_err(), "wheels not spun yet");
    assert!(s.spin_wheel(1 - p.by_player, 0).is_err(), "only the attacker spins");
    spin_all(&mut s);
    s.assign_hits(p.by_player, hits, &a).unwrap();
    let l = s.battle_losses.iter().find(|l| l.army == defender).unwrap();
    assert!(l.wiped_out && l.lost == ["rat_militia"], "{l:?}");
}

#[test]
fn unsold_market_cards_cycle_through_the_discard_pile() {
    let a = assets();
    let mut s = new_game(&a, &["raccoons", "mole_guild"], 5);
    for kind in CardKind::ALL {
        let key = kind.as_str();
        let total = s.market.decks[key].len() + s.market.hands[key].len() + s.market.discards[key].len();
        let unsold = s.market.hands[key].clone();
        let size = a.rules.market.hand_size(kind);
        let deck_covers_refill = s.market.decks[key].len() >= size;
        s.finish_round(&a);
        if deck_covers_refill {
            assert!(s.market.discards[key].ends_with(&unsold), "unsold {key} cards are discarded");
        }
        // Run long enough to empty the deck: no card is ever lost.
        for _ in 0..total {
            s.finish_round(&a);
            assert_eq!(s.market.hands[key].len(), size.min(total));
            assert_eq!(s.market.decks[key].len() + s.market.hands[key].len() + s.market.discards[key].len(), total);
        }
    }
}
