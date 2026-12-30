//! Combat (spec 9.2–9.4): reverse-entry gauntlet of 1v1 duels, up to N combat
//! rounds each, secret strategies, Ambush/Attack/Defense/Regroup/Retreat,
//! human-controlled neutrals and player-assigned hits.

use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::assets::AssetPack;
use crate::map_gen::{add_supply, army_supply_cost, army_supply_income};
use crate::state::GameState;
use crate::targeting;
use crate::types::{Army, HexCoord, NotificationKind, Phase, Side, Strategy, UnitClass};

/// What one army lost in this round's battles, kept after they end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArmyLosses {
    pub army: u64,
    pub side: Side,
    pub index: u32,
    /// Config ids of the units lost, one entry each.
    pub lost: Vec<String>,
    /// Nothing is left of the army.
    pub wiped_out: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CombatState {
    /// Tiles still waiting for their fight.
    pub queue: Vec<HexCoord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duel: Option<Duel>,
    pub log: Vec<String>,
    /// Most recent strikes (public: wheels are spun in the open).
    pub history: Vec<StrikeRecord>,
    /// Strikes made so far, to tell them apart.
    #[serde(default)]
    pub strikes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DuelStep {
    Strategies,
    Strikes,
    AssignHits,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArmyOrder {
    pub army: u64,
    pub side: Side,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<Strategy>,
    pub revealed: bool,
    pub forced_regroup: bool,
    pub paid: bool,
    pub acted: bool,
    pub retaliated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Duel {
    pub tile: HexCoord,
    /// Earlier entrant (defends, acts first).
    pub champion: Side,
    /// Later entrant / survivor carried through the gauntlet.
    pub challenger: Side,
    /// Earlier entrants still to be faced, next first; original owner last.
    pub remaining: Vec<Side>,
    pub round: u32,
    pub step: DuelStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neutral_controller: Option<usize>,
    pub orders: Vec<ArmyOrder>,
    pub queue: Vec<u64>,
    pub cursor: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<PendingStrike>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DieRoll {
    pub dice_id: String,
    pub face: usize,
    pub stars: i32,
    pub melee: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingStrike {
    #[serde(default)]
    pub id: u64,
    pub attacker: u64,
    pub target: u64,
    /// Player who assigns the damage (attacker's controller).
    pub by_player: usize,
    pub melee: i32,
    pub ranged: i32,
    pub dice: Vec<DieRoll>,
    /// Which of `dice` the attacker has spun; damage waits for all of them.
    #[serde(default)]
    pub spun: Vec<bool>,
    pub retaliation: bool,
    /// Target is regrouping: melee may hit its ranged units.
    pub exposed: bool,
}

impl PendingStrike {
    pub fn is_spun(&self, wheel: usize) -> bool {
        self.spun.get(wheel) == Some(&true)
    }
    pub fn all_spun(&self) -> bool {
        (0..self.dice.len()).all(|i| self.is_spun(i))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrikeRecord {
    #[serde(default)]
    pub id: u64,
    pub combat_round: u32,
    pub attacker: u64,
    pub attacker_label: String,
    pub target: u64,
    pub target_label: String,
    pub strategy: String,
    pub dice: Vec<DieRoll>,
    pub melee: i32,
    pub ranged: i32,
    pub retaliation: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitHit {
    pub unit_index: usize,
    pub damage: i32,
}

/// Damage distribution for the pending strike: melee first, then ranged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HitAssignment {
    pub melee: Vec<UnitHit>,
    pub ranged: Vec<UnitHit>,
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderView {
    pub army: u64,
    pub side: Side,
    /// Visible once revealed, or always for armies you control.
    pub strategy: Option<Strategy>,
    pub chosen: bool,
    pub revealed: bool,
    pub forced_regroup: bool,
    pub acted: bool,
    pub mine: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CombatView {
    pub tile: HexCoord,
    pub upcoming: Vec<HexCoord>,
    pub round: u32,
    pub max_rounds: u32,
    pub champion: Side,
    pub challenger: Side,
    pub remaining: Vec<Side>,
    pub step: DuelStep,
    pub neutral_controller: Option<usize>,
    pub orders: Vec<OrderView>,
    pub queue: Vec<u64>,
    pub cursor: usize,
    pub pending: Option<PendingStrike>,
    pub awaiting_me: Vec<u64>,
    pub i_assign: bool,
    pub history: Vec<StrikeRecord>,
    pub log: Vec<String>,
}

impl CombatState {
    pub fn view_for(&self, player: usize, state: &GameState) -> CombatView {
        let duel = self.duel.as_ref();
        let controls = |side: Side| match side {
            Side::Player(p) => p == player,
            Side::Neutral => duel.and_then(|d| d.neutral_controller) == Some(player),
        };
        let orders: Vec<OrderView> = duel
            .map(|d| {
                d.orders
                    .iter()
                    .map(|o| {
                        let mine = controls(o.side);
                        OrderView {
                            army: o.army,
                            side: o.side,
                            strategy: if o.revealed || mine { o.strategy } else { None },
                            chosen: o.strategy.is_some(),
                            revealed: o.revealed,
                            forced_regroup: o.forced_regroup,
                            acted: o.acted,
                            mine,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let awaiting_me = duel
            .filter(|d| d.step == DuelStep::Strategies)
            .map(|d| d.orders.iter().filter(|o| o.strategy.is_none() && controls(o.side)).map(|o| o.army).collect())
            .unwrap_or_default();
        CombatView {
            tile: duel.map(|d| d.tile).unwrap_or(HexCoord::CENTER),
            upcoming: self.queue.clone(),
            round: duel.map(|d| d.round).unwrap_or(0),
            max_rounds: state.settings.max_combat_rounds,
            champion: duel.map(|d| d.champion).unwrap_or(Side::Neutral),
            challenger: duel.map(|d| d.challenger).unwrap_or(Side::Neutral),
            remaining: duel.map(|d| d.remaining.clone()).unwrap_or_default(),
            step: duel.map(|d| d.step).unwrap_or(DuelStep::Strikes),
            neutral_controller: duel.and_then(|d| d.neutral_controller),
            orders,
            queue: duel.map(|d| d.queue.clone()).unwrap_or_default(),
            cursor: duel.map(|d| d.cursor).unwrap_or(0),
            pending: duel.and_then(|d| d.pending.clone()),
            awaiting_me,
            i_assign: duel.and_then(|d| d.pending.as_ref()).is_some_and(|p| p.by_player == player),
            history: self.history.iter().rev().take(12).rev().cloned().collect(),
            log: self.log.iter().rev().take(40).rev().cloned().collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// Hit assignment helpers (shared with the client for previews / auto-assign)
// ---------------------------------------------------------------------------

fn is_ranged(assets: &AssetPack, id: &str) -> bool {
    assets.unit_class(id).is_ranged()
}

/// Sequentially validate `hits` against `army` (mutating the clone), enforcing
/// that melee cannot reach ranged units while a melee unit lives (unless exposed).
fn apply_hits_checked(army: &mut Army, hits: &[UnitHit], melee: bool, exposed: bool, assets: &AssetPack) -> Result<i32, String> {
    let mut applied = 0;
    for h in hits {
        if h.damage <= 0 {
            return Err("damage entries must be positive".into());
        }
        let shield = melee
            && !exposed
            && army.units.iter().any(|u| u.hp > 0 && !is_ranged(assets, &u.config_id));
        let unit = army.units.get_mut(h.unit_index).ok_or("target unit not found")?;
        if unit.hp <= 0 {
            return Err("that unit is already destroyed".into());
        }
        if h.damage > unit.hp {
            return Err("excess damage on a unit is lost — assign at most its remaining HP".into());
        }
        if shield && is_ranged(assets, &unit.config_id) {
            return Err("melee hits cannot reach ranged units while a melee unit stands".into());
        }
        unit.hp -= h.damage;
        applied += h.damage;
    }
    Ok(applied)
}

fn living_hp(army: &Army) -> i32 {
    army.units.iter().map(|u| u.hp.max(0)).sum()
}

/// Validate a full assignment for `pending` on `target`, returning the damaged army.
pub fn check_assignment(target: &Army, pending: &PendingStrike, a: &HitAssignment, assets: &AssetPack) -> Result<Army, String> {
    let mut army = target.clone();
    let need_melee = pending.melee.min(living_hp(&army));
    let got = apply_hits_checked(&mut army, &a.melee, true, pending.exposed, assets)?;
    if got != need_melee {
        return Err(format!("assign exactly {need_melee} melee damage (assigned {got})"));
    }
    let need_ranged = pending.ranged.min(living_hp(&army));
    let got = apply_hits_checked(&mut army, &a.ranged, false, pending.exposed, assets)?;
    if got != need_ranged {
        return Err(format!("assign exactly {need_ranged} ranged damage (assigned {got})"));
    }
    Ok(army)
}

/// Greedy assignment: finish off the weakest legal targets first. Ranged damage
/// prefers ranged/supply units (the back line).
pub fn auto_assign(target: &Army, pending: &PendingStrike, assets: &AssetPack) -> HitAssignment {
    let mut army = target.clone();
    let mut out = HitAssignment::default();
    for (melee, total) in [(true, pending.melee), (false, pending.ranged)] {
        let mut left = total;
        while left > 0 {
            let shield = melee && !pending.exposed && army.units.iter().any(|u| u.hp > 0 && !is_ranged(assets, &u.config_id));
            let candidates = army
                .units
                .iter()
                .enumerate()
                .filter(|(_, u)| u.hp > 0 && !(shield && is_ranged(assets, &u.config_id)));
            let pick = if melee {
                candidates.min_by_key(|(_, u)| u.hp)
            } else {
                candidates.min_by_key(|(_, u)| (!is_ranged(assets, &u.config_id), u.hp))
            };
            let Some((i, u)) = pick else { break };
            let d = left.min(u.hp);
            army.units[i].hp -= d;
            left -= d;
            let list = if melee { &mut out.melee } else { &mut out.ranged };
            match list.iter_mut().find(|h| h.unit_index == i) {
                Some(h) => h.damage += d,
                None => list.push(UnitHit { unit_index: i, damage: d }),
            }
        }
    }
    out
}

/// True when the damage can only go one way (the client fills it in, and the
/// player just confirms).
pub fn forced_assignment(target: &Army, pending: &PendingStrike) -> bool {
    let living = target.units.iter().filter(|u| u.hp > 0).count();
    living <= 1 || pending.melee + pending.ranged >= living_hp(target)
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

impl GameState {
    fn cs(&mut self) -> &mut CombatState {
        self.combat.as_mut().expect("combat state")
    }
    fn duel(&self) -> Option<&Duel> {
        self.combat.as_ref().and_then(|c| c.duel.as_ref())
    }
    fn duel_mut(&mut self) -> Option<&mut Duel> {
        self.combat.as_mut().and_then(|c| c.duel.as_mut())
    }

    fn clog(&mut self, msg: String) {
        if let Some(cs) = self.combat.as_mut() {
            cs.log.push(msg.clone());
            if cs.log.len() > 300 {
                cs.log.drain(0..100);
            }
        }
        self.log.push(format!("[R{} combat] {msg}", self.round));
    }

    fn army_label(&self, id: u64) -> String {
        self.army(id)
            .map(|a| match a.owner {
                Side::Player(p) => format!("{}'s army {}", self.players[p].name, a.index),
                Side::Neutral => format!("Neutral army {}", a.index),
            })
            .unwrap_or_else(|| format!("army #{id}"))
    }

    /// Start combat for every tile with 2+ sides (spec 9.1 step 4).
    pub fn begin_combat(&mut self, assets: &AssetPack) {
        let queue: Vec<HexCoord> = self.tiles.values().filter(|t| t.sides().len() >= 2).map(|t| t.coord).collect();
        self.combat = Some(CombatState { queue, duel: None, log: vec![], history: vec![], strikes: 0 });
        self.battle_losses.clear();
        self.phase = Phase::Combat;
        self.next_fight(assets);
    }

    fn next_fight(&mut self, assets: &AssetPack) {
        loop {
            let Some(coord) = ({
                let cs = self.cs();
                if cs.queue.is_empty() { None } else { Some(cs.queue.remove(0)) }
            }) else {
                self.finish_round(assets);
                return;
            };
            let Some(tile) = self.tile(coord) else { continue };
            // Each side's entry = its earliest army; latest entrants fight first.
            let mut sides: Vec<(Side, u64)> = Vec::new();
            for a in tile.armies.iter().filter(|a| a.is_alive()) {
                match sides.iter_mut().find(|(s, _)| *s == a.owner) {
                    Some((_, e)) => *e = (*e).min(a.entry_order),
                    None => sides.push((a.owner, a.entry_order)),
                }
            }
            if sides.len() < 2 {
                continue;
            }
            sides.sort_by_key(|(_, e)| std::cmp::Reverse(*e));
            let order: Vec<Side> = sides.into_iter().map(|(s, _)| s).collect();
            let challenger = order[0];
            let champion = order[1];
            let remaining = order[2..].to_vec();
            self.start_duel(coord, champion, challenger, remaining, assets);
            return;
        }
    }

    fn start_duel(&mut self, tile: HexCoord, champion: Side, challenger: Side, remaining: Vec<Side>, assets: &AssetPack) {
        let neutral_controller = if champion == Side::Neutral || challenger == Side::Neutral {
            self.pick_neutral_controller(champion, challenger)
        } else {
            None
        };
        for s in [champion, challenger] {
            if let Side::Player(p) = s {
                self.players[p].combats_this_round += 1;
            }
        }
        self.cs().duel = Some(Duel {
            tile,
            champion,
            challenger,
            remaining,
            round: 1,
            step: DuelStep::Strategies,
            neutral_controller,
            orders: vec![],
            queue: vec![],
            cursor: 0,
            pending: None,
        });
        let side_name = |s: Side, st: &GameState| match s {
            Side::Player(p) => st.players[p].name.clone(),
            Side::Neutral => "the neutral forces".to_string(),
        };
        let msg = format!("Battle at {tile}: {} (defending) against {}", side_name(champion, self), side_name(challenger, self));
        self.clog(msg.clone());
        self.notify(None, NotificationKind::Warning, msg);
        if let Some(c) = neutral_controller {
            self.notify(Some(c), NotificationKind::Info, format!("You command the neutral forces at {tile}"));
        }
        self.prepare_round(assets);
    }

    /// Random human other than the opposing player, avoiding an immediate repeat.
    fn pick_neutral_controller(&mut self, a: Side, b: Side) -> Option<usize> {
        let opposing: Vec<usize> = [a, b].iter().filter_map(|s| s.player_index()).collect();
        let mut candidates: Vec<usize> = (0..self.players.len()).filter(|p| !opposing.contains(p)).collect();
        if candidates.len() > 1 {
            if let Some(prev) = self.last_neutral_controller {
                candidates.retain(|c| *c != prev);
            }
        }
        if candidates.is_empty() {
            // Solo test games: nobody else can play the neutrals.
            candidates = opposing;
        }
        if candidates.is_empty() {
            return None;
        }
        let pick = candidates[self.rng().gen_range(0..candidates.len())];
        self.last_neutral_controller = Some(pick);
        Some(pick)
    }

    fn prepare_round(&mut self, _assets: &AssetPack) {
        let Some(d) = self.duel() else { return };
        let (coord, champion, challenger) = (d.tile, d.champion, d.challenger);
        let tile = self.tile(coord).unwrap();
        let mut armies: Vec<&Army> = tile
            .armies
            .iter()
            .filter(|a| a.is_alive() && (a.owner == champion || a.owner == challenger))
            .collect();
        armies.sort_by_key(|a| (a.owner != champion, a.entry_order));
        let orders: Vec<ArmyOrder> = armies
            .iter()
            .map(|a| ArmyOrder {
                army: a.id,
                side: a.owner,
                strategy: None,
                revealed: false,
                forced_regroup: false,
                paid: false,
                acted: false,
                retaliated: false,
            })
            .collect();
        let joining: Vec<ArmyLosses> = armies
            .iter()
            .filter(|a| !self.battle_losses.iter().any(|l| l.army == a.id))
            .map(|a| ArmyLosses { army: a.id, side: a.owner, index: a.index, lost: vec![], wiped_out: false })
            .collect();
        self.battle_losses.extend(joining);
        let d = self.duel_mut().unwrap();
        d.orders = orders;
        d.queue.clear();
        d.cursor = 0;
        d.pending = None;
        d.step = DuelStep::Strategies;
        let round = d.round;
        self.clog(format!("Combat round {round}: choose strategies"));
    }

    /// Submit a secret strategy for one army in the current combat round.
    pub fn submit_strategy(&mut self, player: usize, army_id: u64, strategy: Strategy, assets: &AssetPack) -> Result<(), String> {
        let d = self.duel().ok_or("no battle is running")?;
        if d.step != DuelStep::Strategies {
            return Err("strategies are locked in for this combat round".into());
        }
        let order = d.orders.iter().find(|o| o.army == army_id).ok_or("that army is not in this battle")?;
        if order.strategy.is_some() {
            return Err("that army already has orders".into());
        }
        let side = order.side;
        if self.controller_of(side) != Some(player) {
            return Err("you do not command that army".into());
        }
        let enemy = if side == d.champion { d.challenger } else { d.champion };
        match strategy {
            Strategy::Attack { target } | Strategy::Ambush { target } => {
                let ok = d.orders.iter().any(|o| o.army == target && o.side == enemy);
                if !ok {
                    return Err("choose an enemy army in this battle as the target".into());
                }
            }
            Strategy::Retreat { to } => {
                if !targeting::retreat_targets(&self.tiles, side, d.tile).contains(&to) {
                    return Err("retreat needs an adjacent revealed tile without enemies".into());
                }
            }
            _ => {}
        }
        let d = self.duel_mut().unwrap();
        d.orders.iter_mut().find(|o| o.army == army_id).unwrap().strategy = Some(strategy);
        if d.orders.iter().all(|o| o.strategy.is_some()) {
            self.reveal_and_run(assets);
        }
        Ok(())
    }

    fn reveal_and_run(&mut self, assets: &AssetPack) {
        let d = self.duel().unwrap().clone();
        let mut orders = d.orders.clone();
        let mut msgs = Vec::new();
        for o in &mut orders {
            let strategy = o.strategy.unwrap();
            let army = self.army(o.army).unwrap();
            let cost = strategy.supply_cost(army_supply_cost(army, assets));
            if army.supply_stock < cost {
                o.strategy = Some(Strategy::Regroup);
                o.forced_regroup = true;
                o.revealed = true;
                msgs.push(format!("{} lacks supplies ({}/{cost}) and must Regroup", self.army_label(o.army), army.supply_stock));
            }
        }
        // Retreats leave before any strike.
        for o in &mut orders {
            if let Some(Strategy::Retreat { to }) = o.strategy {
                o.revealed = true;
                o.acted = true;
                msgs.push(format!("{} retreats to {to}", self.army_label(o.army)));
                self.relocate_army(o.army, to);
            }
        }
        // Queue: defenders first by entry order (orders are already sorted that
        // way); Ambushes pre-empt for damage ordering.
        let mut queue: Vec<u64> = orders.iter().filter(|o| matches!(o.strategy, Some(Strategy::Ambush { .. }))).map(|o| o.army).collect();
        queue.extend(orders.iter().filter(|o| !matches!(o.strategy, Some(Strategy::Ambush { .. }))).map(|o| o.army));
        for m in msgs {
            self.clog(m.clone());
            self.notify(None, NotificationKind::Info, m);
        }
        let d = self.duel_mut().unwrap();
        d.orders = orders;
        d.queue = queue;
        d.cursor = 0;
        d.step = DuelStep::Strikes;
        self.advance(assets);
    }

    fn order_mut(&mut self, army: u64) -> Option<&mut ArmyOrder> {
        self.duel_mut().and_then(|d| d.orders.iter_mut().find(|o| o.army == army))
    }

    fn pay_supply(&mut self, army_id: u64, strategy: Strategy, assets: &AssetPack) {
        let Some(army) = self.army(army_id) else { return };
        let cost = strategy.supply_cost(army_supply_cost(army, assets));
        if let Some(a) = self.army_mut(army_id) {
            a.supply_stock = (a.supply_stock - cost).max(0);
        }
        if let Some(o) = self.order_mut(army_id) {
            o.paid = true;
        }
    }

    /// Regrouping gains one extra round of the army's supply income.
    fn regroup(&mut self, army_id: u64, assets: &AssetPack) {
        let Some(army) = self.army(army_id) else { return };
        let gain = army_supply_income(army, assets);
        let a = self.army_mut(army_id).unwrap();
        add_supply(a, gain, assets);
        let stock = a.supply_stock;
        let label = self.army_label(army_id);
        self.clog(format!("{label} regroups (supply {stock})"));
    }

    /// Run activations until someone must assign hits or the round ends.
    fn advance(&mut self, assets: &AssetPack) {
        loop {
            let Some(d) = self.duel() else { return };
            if d.pending.is_some() || d.step == DuelStep::Strategies {
                return;
            }
            if d.cursor >= d.queue.len() {
                self.end_combat_round(assets);
                return;
            }
            let id = d.queue[d.cursor];
            let (champion, challenger, tile) = (d.champion, d.challenger, d.tile);
            self.duel_mut().unwrap().cursor += 1;
            let Some(order) = self.duel().unwrap().orders.iter().find(|o| o.army == id).cloned() else { continue };
            let alive_here = self.tile(tile).is_some_and(|t| t.armies.iter().any(|a| a.id == id && a.is_alive()));
            if order.acted || !alive_here {
                continue;
            }
            if let Some(o) = self.order_mut(id) {
                o.revealed = true;
                o.acted = true;
            }
            let strategy = order.strategy.unwrap_or(Strategy::Regroup);
            match strategy {
                Strategy::Retreat { .. } => {}
                Strategy::Regroup => self.regroup(id, assets),
                Strategy::Defense => {
                    if !order.paid {
                        self.pay_supply(id, strategy, assets);
                    }
                    let label = self.army_label(id);
                    self.clog(format!("{label} holds a defensive line"));
                }
                Strategy::Attack { target } | Strategy::Ambush { target } => {
                    let enemy = if order.side == champion { challenger } else { champion };
                    let target = self.resolve_target(tile, target, enemy);
                    let Some(target) = target else {
                        let label = self.army_label(id);
                        self.clog(format!("{label} finds no enemy to strike"));
                        continue;
                    };
                    self.pay_supply(id, strategy, assets);
                    if let Some(o) = self.order_mut(target) {
                        o.revealed = true;
                    }
                    self.roll_strike(id, target, strategy, false, assets);
                    self.skip_if_unarmed(assets);
                }
            }
        }
    }

    fn resolve_target(&self, tile: HexCoord, wanted: u64, enemy: Side) -> Option<u64> {
        let t = self.tile(tile)?;
        if t.armies.iter().any(|a| a.id == wanted && a.is_alive() && a.owner == enemy) {
            return Some(wanted);
        }
        t.armies.iter().find(|a| a.owner == enemy && a.is_alive()).map(|a| a.id)
    }

    fn roll_strike(&mut self, attacker: u64, target: u64, strategy: Strategy, retaliation: bool, assets: &AssetPack) {
        let Some(army) = self.army(attacker).cloned() else { return };
        let exposed = self
            .duel()
            .and_then(|d| d.orders.iter().find(|o| o.army == target))
            .is_some_and(|o| o.strategy == Some(Strategy::Regroup));
        let mut dice = Vec::new();
        let (mut melee, mut ranged) = (0, 0);
        let mut rng = self.rng();
        for is_melee in [true, false] {
            for u in army.units.iter().filter(|u| u.hp > 0) {
                let Some(cfg) = assets.unit(&u.config_id) else { continue };
                let map = if is_melee { &cfg.stats.melee_dice } else { &cfg.stats.ranged_dice };
                for (die, count) in map {
                    let Some(dc) = assets.dice.get(die) else { continue };
                    let faces = dc.faces();
                    if faces.is_empty() {
                        continue;
                    }
                    for _ in 0..*count {
                        let face = rng.gen_range(0..faces.len());
                        let stars = faces[face];
                        if is_melee { melee += stars } else { ranged += stars }
                        dice.push(DieRoll { dice_id: die.clone(), face, stars, melee: is_melee });
                    }
                }
            }
        }
        let by_player = self.controller_of(army.owner).unwrap_or(0);
        let id = {
            let cs = self.cs();
            cs.strikes += 1;
            cs.strikes
        };
        let record = StrikeRecord {
            id,
            combat_round: self.duel().map(|d| d.round).unwrap_or(0),
            attacker,
            attacker_label: self.army_label(attacker),
            target,
            target_label: self.army_label(target),
            strategy: if retaliation { "Retaliation".into() } else { strategy.name().into() },
            dice: dice.clone(),
            melee,
            ranged,
            retaliation,
        };
        let cs = self.cs();
        cs.history.push(record);
        if cs.history.len() > 40 {
            cs.history.drain(0..10);
        }
        let d = self.duel_mut().unwrap();
        d.step = DuelStep::AssignHits;
        let spun = vec![false; dice.len()];
        d.pending = Some(PendingStrike { id, attacker, target, by_player, melee, ranged, dice, spun, retaliation, exposed });
    }

    /// A strike with no wheels to spin needs no confirmation.
    fn skip_if_unarmed(&mut self, assets: &AssetPack) {
        let Some(p) = self.duel().and_then(|d| d.pending.clone()) else { return };
        if p.dice.is_empty() {
            let _ = self.apply_assignment(p.by_player, HitAssignment::default(), assets);
        }
    }

    /// The attacker's controller spins one wheel of the pending strike. Its
    /// outcome is already rolled; spinning is what shows it to the table.
    pub fn spin_wheel(&mut self, player: usize, wheel: usize) -> Result<(), String> {
        let p = self.duel_mut().and_then(|d| d.pending.as_mut()).ok_or("no wheel to spin")?;
        if p.by_player != player {
            return Err("it is not your strike".into());
        }
        if wheel >= p.dice.len() {
            return Err("there is no such wheel".into());
        }
        // A repeated click is harmless.
        if p.is_spun(wheel) {
            return Ok(());
        }
        p.spun.resize(p.dice.len(), false);
        p.spun[wheel] = true;
        if p.all_spun() {
            let id = p.id;
            let record = self.cs().history.iter().rev().find(|r| r.id == id).cloned();
            if let Some(r) = record {
                let verb = if r.retaliation { "retaliates against" } else if r.strategy == "Ambush" { "ambushes" } else { "attacks" };
                self.clog(format!("{} {verb} {}: {} melee + {} ranged", r.attacker_label, r.target_label, r.melee, r.ranged));
            }
        }
        Ok(())
    }

    /// The attacker's controller distributes the rolled damage.
    pub fn assign_hits(&mut self, player: usize, assignment: HitAssignment, assets: &AssetPack) -> Result<(), String> {
        let p = self.duel().and_then(|d| d.pending.clone()).ok_or("no damage to assign")?;
        if p.by_player != player {
            return Err("it is not your strike to assign".into());
        }
        if !p.all_spun() {
            return Err("spin every wheel first".into());
        }
        self.apply_assignment(player, assignment, assets)
    }

    fn apply_assignment(&mut self, _player: usize, assignment: HitAssignment, assets: &AssetPack) -> Result<(), String> {
        let p = self.duel().and_then(|d| d.pending.clone()).ok_or("no damage to assign")?;
        let target = self.army(p.target).cloned().ok_or("target army vanished")?;
        let damaged = check_assignment(&target, &p, &assignment, assets)?;
        // Named now: a wiped out army can no longer be looked up.
        let label = self.army_label(p.target);
        let lost: Vec<String> = damaged.units.iter().filter(|u| u.hp <= 0).map(|u| u.config_id.clone()).collect();
        let wiped_out = damaged.units.iter().all(|u| u.hp <= 0);
        self.record_losses(p.target, &lost, wiped_out);
        let lost = lost.iter().map(|id| assets.unit(id).map(|c| c.required.title.as_str()).unwrap_or(id)).collect::<Vec<_>>().join(", ");
        // Apply and remove destroyed units.
        let tile = self.find_army_tile(p.target).unwrap();
        {
            let t = self.tile_mut(tile).unwrap();
            if let Some(a) = t.armies.iter_mut().find(|a| a.id == p.target) {
                a.units = damaged.units.into_iter().filter(|u| u.hp > 0).collect();
            }
            t.armies.retain(|a| !a.units.is_empty());
        }
        if !lost.is_empty() {
            self.clog(format!("{label} loses {lost}"));
        }
        if self.army(p.target).is_none() {
            self.clog(format!("{label} is destroyed"));
        }
        let d = self.duel_mut().unwrap();
        d.pending = None;
        d.step = DuelStep::Strikes;

        // Defense retaliates once per combat round — unless it was ambushed.
        if !p.retaliation {
            let attacker_strategy = self.duel().and_then(|d| d.orders.iter().find(|o| o.army == p.attacker)).and_then(|o| o.strategy);
            let target_order = self.duel().and_then(|d| d.orders.iter().find(|o| o.army == p.target)).cloned();
            let target_alive = self.army(p.target).is_some_and(|a| a.is_alive());
            let attacker_alive = self.army(p.attacker).is_some_and(|a| a.is_alive());
            if let (Some(Strategy::Attack { .. }), Some(o)) = (attacker_strategy, target_order) {
                if o.strategy == Some(Strategy::Defense) && !o.retaliated && target_alive && attacker_alive {
                    if !o.paid {
                        self.pay_supply(p.target, Strategy::Defense, assets);
                    }
                    if let Some(order) = self.order_mut(p.target) {
                        order.retaliated = true;
                        order.revealed = true;
                    }
                    self.roll_strike(p.target, p.attacker, Strategy::Defense, true, assets);
                    self.skip_if_unarmed(assets);
                    if self.duel().is_some_and(|d| d.pending.is_some()) {
                        return Ok(());
                    }
                }
            }
        }
        self.advance(assets);
        Ok(())
    }

    fn side_alive(&self, tile: HexCoord, side: Side) -> bool {
        self.tile(tile).is_some_and(|t| t.armies.iter().any(|a| a.owner == side && a.is_alive()))
    }

    fn end_combat_round(&mut self, assets: &AssetPack) {
        let d = self.duel().unwrap();
        let (tile, champion, challenger, round) = (d.tile, d.champion, d.challenger, d.round);
        let max = self.settings.max_combat_rounds;
        let champ_alive = self.side_alive(tile, champion);
        let chall_alive = self.side_alive(tile, challenger);
        if !champ_alive || !chall_alive || round >= max {
            self.finish_duel(assets);
        } else {
            self.duel_mut().unwrap().round += 1;
            self.prepare_round(assets);
        }
    }

    fn finish_duel(&mut self, assets: &AssetPack) {
        let d = self.duel().unwrap().clone();
        let champ_alive = self.side_alive(d.tile, d.champion);
        let chall_alive = self.side_alive(d.tile, d.challenger);
        // Timeout: the defender holds the field.
        let winner = match (champ_alive, chall_alive) {
            (true, _) => Some(d.champion),
            (false, true) => Some(d.challenger),
            (false, false) => None,
        };
        let name = |s: Side, st: &GameState| match s {
            Side::Player(p) => st.players[p].name.clone(),
            Side::Neutral => "The neutral forces".into(),
        };
        for loser in [d.champion, d.challenger] {
            if Some(loser) != winner {
                self.withdraw_side(d.tile, loser);
            }
        }
        let msg = match winner {
            Some(w) => format!("{} holds {}", name(w, self), d.tile),
            None => format!("Both sides were wiped out at {}", d.tile),
        };
        self.clog(msg.clone());
        self.notify(None, NotificationKind::Success, msg);

        let mut remaining = d.remaining.clone();
        remaining.retain(|s| self.side_alive(d.tile, *s));
        match (winner, remaining.is_empty()) {
            (_, true) => {
                self.cs().duel = None;
                self.next_fight(assets);
            }
            (Some(w), false) => {
                let next = remaining.remove(0);
                self.start_duel(d.tile, next, w, remaining, assets);
            }
            (None, false) => {
                if remaining.len() >= 2 {
                    let challenger = remaining.remove(0);
                    let champion = remaining.remove(0);
                    self.start_duel(d.tile, champion, challenger, remaining, assets);
                } else {
                    self.cs().duel = None;
                    self.next_fight(assets);
                }
            }
        }
    }

    /// Losers leave: players retreat with survivors (or are destroyed if cornered),
    /// neutral armies scatter.
    fn withdraw_side(&mut self, tile: HexCoord, side: Side) {
        let ids: Vec<u64> = self
            .tile(tile)
            .map(|t| t.armies.iter().filter(|a| a.owner == side).map(|a| a.id).collect())
            .unwrap_or_default();
        for id in ids {
            let alive = self.army(id).is_some_and(|a| a.is_alive());
            let dest = targeting::retreat_targets(&self.tiles, side, tile).first().copied();
            match (side, alive, dest) {
                (Side::Player(_), true, Some(to)) => {
                    let label = self.army_label(id);
                    self.clog(format!("{label} falls back to {to}"));
                    self.relocate_army(id, to);
                }
                _ => {
                    let label = self.army_label(id);
                    if alive {
                        self.clog(format!("{label} scatters"));
                        // Survivors with nowhere to go are lost too.
                        let rest: Vec<String> = self.army(id).map(|a| a.units.iter().map(|u| u.config_id.clone()).collect()).unwrap_or_default();
                        self.record_losses(id, &rest, true);
                    }
                    if let Some(t) = self.tile_mut(tile) {
                        t.armies.retain(|a| a.id != id);
                    }
                }
            }
        }
    }

    fn record_losses(&mut self, army: u64, units: &[String], wiped_out: bool) {
        if let Some(l) = self.battle_losses.iter_mut().find(|l| l.army == army) {
            l.lost.extend_from_slice(units);
            l.wiped_out |= wiped_out;
        }
    }

    fn relocate_army(&mut self, army_id: u64, to: HexCoord) {
        let Some(from) = self.find_army_tile(army_id) else { return };
        let t = self.tile_mut(from).unwrap();
        let Some(i) = t.armies.iter().position(|a| a.id == army_id) else { return };
        let mut army = t.armies.remove(i);
        army.entry_order = self.ids.entry();
        if let Some(dest) = self.tile_mut(to) {
            dest.armies.push(army);
        }
    }
}

/// Units of an army by class for the two-row plate (ranged row, melee row).
pub fn split_rows<'a>(army: &'a Army, assets: &AssetPack) -> (Vec<(usize, &'a crate::types::UnitInstance)>, Vec<(usize, &'a crate::types::UnitInstance)>) {
    let mut ranged = Vec::new();
    let mut melee = Vec::new();
    for (i, u) in army.units.iter().enumerate() {
        if assets.unit_class(&u.config_id) == UnitClass::Melee {
            melee.push((i, u));
        } else {
            ranged.push((i, u));
        }
    }
    (ranged, melee)
}
