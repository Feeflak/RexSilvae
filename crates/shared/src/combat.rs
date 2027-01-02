//! Combat (spec 6): a reverse-entry gauntlet of duels between the heroes of two
//! sides. Every combat round all heroes get secret orders, then act in order of
//! initiative. There is no round cap; heroes may retreat after a few rounds.

use std::collections::VecDeque;

use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::assets::{ActionSpec, AssetPack, HeroStats, TargetKind};
use crate::state::GameState;
use crate::targeting;
use crate::types::{Effect, Effects, Hero, HexCoord, NotificationKind, Phase, Side, Slot};

/// How one hero came out of this round's battles, kept after they end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BattleRecord {
    pub hero: u64,
    pub side: Side,
    pub index: u32,
    pub config_id: String,
    pub hp_before: i32,
    /// HP now; 0 = fallen.
    pub hp_after: i32,
    pub retreated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CombatState {
    /// Tiles still waiting for their fight.
    pub queue: Vec<HexCoord>,
    /// Strikes rolled so far, to tell them apart.
    pub strikes: u64,
    pub log: Vec<String>,
    /// Most recent rolls (public: wheels are spun in the open).
    pub history: Vec<StrikeRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duel: Option<Duel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DuelStep {
    /// Secret orders are being given.
    Orders,
    /// Orders are being carried out.
    Resolve,
    /// An attacker spins the wheels.
    Spin,
    /// A defender picks the item that takes a lethal hit.
    Absorb,
}

/// Where an action comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ActionSource {
    /// The hero's own action.
    Base { index: usize },
    /// An action of an equipped item.
    Item { uid: u64, index: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedAction {
    pub source: ActionSource,
    /// Chosen heroes; empty for actions that need none.
    #[serde(default)]
    pub targets: Vec<u64>,
    /// Item to repair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    Wait,
    Retreat { to: HexCoord },
    /// One action, or two when one of them allows a second.
    Act { actions: Vec<PlannedAction> },
}

/// Defensive stance, held until the end of the combat round.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<u64>,
    pub parry: bool,
    pub parry_damage: i32,
    pub retaliate: i32,
    pub retaliate_apply: Effects,
}

/// A hero in the current duel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fighter {
    pub hero: u64,
    pub side: Side,
    pub revealed: bool,
    pub acted: bool,
    /// Planned actions already carried out (reactions may come early).
    #[serde(default)]
    pub done: Vec<bool>,
    #[serde(default)]
    pub effects: Effects,
    #[serde(default)]
    pub stance: Stance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Order>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Duel {
    pub tile: HexCoord,
    /// Earlier entrant (acts first on equal initiative).
    pub champion: Side,
    /// Later entrant / survivor carried through the gauntlet.
    pub challenger: Side,
    /// Earlier entrants still to be faced, next first; original owner last.
    pub remaining: Vec<Side>,
    pub round: u32,
    pub step: DuelStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neutral_controller: Option<usize>,
    /// Heroes in the order they act this round.
    pub queue: Vec<u64>,
    pub cursor: usize,
    pub fighters: Vec<Fighter>,
    /// What is left to carry out of the current action.
    #[serde(default)]
    work: VecDeque<Work>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strike: Option<PendingStrike>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absorb: Option<PendingAbsorb>,
}

/// One wheel: `hits` winning fields, the others blank. Fields below `hits` win.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roll {
    pub target: u64,
    /// What the wheel decides: the attack itself, or an effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<Effect>,
    pub hits: i32,
    pub blanks: i32,
    pub field: i32,
}

impl Roll {
    pub fn success(&self) -> bool {
        self.field < self.hits
    }
}

/// Wheels waiting to be spun.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingStrike {
    pub id: u64,
    pub attacker: u64,
    /// Player who spins (the attacker's controller).
    pub by_player: usize,
    pub spun: Vec<bool>,
    pub rolls: Vec<Roll>,
}

impl PendingStrike {
    pub fn is_spun(&self, wheel: usize) -> bool {
        self.spun.get(wheel) == Some(&true)
    }
    pub fn all_spun(&self) -> bool {
        (0..self.rolls.len()).all(|i| self.is_spun(i))
    }
}

/// A hit the hero cannot survive without giving up durability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingAbsorb {
    pub hero: u64,
    pub by_player: usize,
    pub damage: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrikeRecord {
    pub id: u64,
    pub title: String,
    pub rolls: Vec<Roll>,
}

/// Points at an action in the assets, so it can be looked up even after the
/// hero or the item is gone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SpecRef {
    item: bool,
    config_id: String,
    index: usize,
}

impl SpecRef {
    fn get<'a>(&self, assets: &'a AssetPack) -> Option<&'a ActionSpec> {
        let actions = if self.item { &assets.item(&self.config_id)?.actions } else { &assets.hero(&self.config_id)?.actions };
        actions.get(self.index)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Work {
    /// Carry out a hero's n-th planned action.
    Act { hero: u64, index: usize },
    /// A hostile action reaches its targets. `rolls` are filled in once the
    /// wheels have been spun, in the order `wheels` lists them.
    Strike { attacker: u64, targets: Vec<u64>, spec: SpecRef, rolls: Vec<Roll> },
    Damage { target: u64, amount: i32, ignore_defense: bool, heal: Option<u64>, leech: i32 },
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FighterView {
    pub hero: u64,
    pub side: Side,
    pub effects: Effects,
    /// Visible once revealed, or always for heroes you command.
    pub order: Option<Order>,
    pub chosen: bool,
    pub acted: bool,
    pub mine: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CombatView {
    pub tile: HexCoord,
    pub round: u32,
    pub champion: Side,
    pub challenger: Side,
    pub remaining: Vec<Side>,
    pub step: DuelStep,
    pub neutral_controller: Option<usize>,
    pub fighters: Vec<FighterView>,
    /// Hero acting right now.
    pub active: Option<u64>,
    pub strike: Option<PendingStrike>,
    pub absorb: Option<PendingAbsorb>,
    /// Heroes waiting for my orders.
    pub awaiting_me: Vec<u64>,
    /// I spin the current strike's wheels.
    pub i_spin: bool,
    /// I choose the item for the current lethal hit.
    pub i_absorb: bool,
    pub history: Vec<StrikeRecord>,
    pub log: Vec<String>,
}

impl CombatState {
    /// `None` between two fights.
    pub fn view_for(&self, player: usize) -> Option<CombatView> {
        let d = self.duel.as_ref()?;
        let controls = |side: Side| match side {
            Side::Player(p) => p == player,
            Side::Neutral => d.neutral_controller == Some(player),
        };
        Some(CombatView {
            tile: d.tile,
            round: d.round,
            champion: d.champion,
            challenger: d.challenger,
            remaining: d.remaining.clone(),
            step: d.step,
            neutral_controller: d.neutral_controller,
            fighters: d
                .fighters
                .iter()
                .map(|f| FighterView {
                    hero: f.hero,
                    side: f.side,
                    effects: f.effects.clone(),
                    order: f.order.clone().filter(|_| f.revealed || controls(f.side)),
                    chosen: f.order.is_some(),
                    acted: f.acted,
                    mine: controls(f.side),
                })
                .collect(),
            active: d.cursor.checked_sub(1).and_then(|i| d.queue.get(i)).copied().filter(|_| d.step != DuelStep::Orders),
            strike: d.strike.clone(),
            absorb: d.absorb.clone(),
            awaiting_me: if d.step == DuelStep::Orders {
                d.fighters.iter().filter(|f| f.order.is_none() && controls(f.side)).map(|f| f.hero).collect()
            } else {
                vec![]
            },
            i_spin: d.strike.as_ref().is_some_and(|s| s.by_player == player),
            i_absorb: d.absorb.as_ref().is_some_and(|a| a.by_player == player),
            history: self.history.iter().rev().take(6).rev().cloned().collect(),
            log: self.log.iter().rev().take(40).rev().cloned().collect(),
        })
    }
}

// ---------------------------------------------------------------------------
// Rules shared with the client
// ---------------------------------------------------------------------------

/// A hero's stats including its unbroken items. `hp` is the maximum.
pub fn stats(hero: &Hero, assets: &AssetPack) -> HeroStats {
    let mut s = assets.hero(&hero.config_id).map(|h| h.stats.clone()).unwrap_or_default();
    for bonus in hero.items.iter().filter(|i| i.uses > 0).filter_map(|i| assets.item(&i.config_id)).map(|i| &i.bonus) {
        s.hp += bonus.hp;
        s.initiative += bonus.initiative;
        s.regen += bonus.regen;
    }
    s.hp = s.hp.max(1);
    s
}

/// The action behind a source, if the hero has it and its item is not broken.
pub fn find_action<'a>(hero: &Hero, source: ActionSource, assets: &'a AssetPack) -> Option<&'a ActionSpec> {
    match source {
        ActionSource::Base { index } => assets.hero(&hero.config_id)?.actions.get(index),
        ActionSource::Item { uid, index } => {
            let item = hero.item(uid).filter(|i| i.uses > 0)?;
            assets.item(&item.config_id)?.actions.get(index)
        }
    }
}

/// Everything a hero could do now.
pub fn available_actions<'a>(hero: &Hero, assets: &'a AssetPack) -> Vec<(ActionSource, &'a ActionSpec)> {
    let base = assets.hero(&hero.config_id).map(|h| h.actions.as_slice()).unwrap_or_default();
    let mut out: Vec<_> = base.iter().enumerate().map(|(index, a)| (ActionSource::Base { index }, a)).collect();
    for item in hero.items.iter().filter(|i| i.uses > 0) {
        let actions = assets.item(&item.config_id).map(|i| i.actions.as_slice()).unwrap_or_default();
        out.extend(actions.iter().enumerate().map(|(index, a)| (ActionSource::Item { uid: item.uid, index }, a)));
    }
    out
}

/// Heroes an action of `user` may be aimed at. `fighters` are (hero, side).
pub fn action_targets(fighters: &[(u64, Side)], user: u64, spec: &ActionSpec) -> Vec<u64> {
    let Some(side) = fighters.iter().find(|(h, _)| *h == user).map(|(_, s)| *s) else { return vec![] };
    fighters
        .iter()
        .filter(|(h, s)| match spec.target {
            TargetKind::Oneself | TargetKind::Team => false,
            TargetKind::Ally => *s == side && *h != user,
            TargetKind::Friend => *s == side,
            TargetKind::Enemy => *s != side,
        })
        .map(|(h, _)| *h)
        .collect()
}

/// May this item be mended by a toolbox?
pub fn repairable(item: &crate::types::ItemInstance, assets: &AssetPack) -> bool {
    assets.item(&item.config_id).is_some_and(|c| c.required.slot != Slot::Utility && item.uses < c.required.uses)
}

/// Blank fields on an attack's wheel once both heroes' effects count.
pub fn attack_blanks(base: i32, attacker: &Effects, target: &Effects) -> i32 {
    let cursed = if attacker.get(Effect::Curse) > 0 { 2 } else { 0 };
    let marked = if target.get(Effect::Marked) > 0 { 2 } else { 0 };
    (base + attacker.get(Effect::Oily) + attacker.get(Effect::Stunned) + cursed - marked).max(0)
}

/// The wheels an action spins for one target: `None` for the hit itself, then
/// one per effect that needs its own roll, as `[hit fields, blank fields]`.
fn wheels(spec: &ActionSpec, target: Option<&Hero>, assets: &AssetPack) -> Vec<(Option<Effect>, [i32; 2])> {
    let resist = target.and_then(|h| assets.hero(&h.config_id)).map(|h| &h.modifiers.resist);
    let extra = |e: &Effect| resist.and_then(|r| r.get(e)).copied();
    let mut out: Vec<_> = spec.hit.iter().map(|h| (None, *h)).collect();
    // Resisted effects get a wheel based on the attack's.
    out.extend(spec.apply.keys().filter_map(|e| {
        let [hits, blanks] = spec.hit.unwrap_or([2, 0]);
        extra(e).map(|n| (Some(*e), [hits, blanks + n]))
    }));
    out.extend(spec.chance.iter().map(|c| (Some(c.effect), [c.hit[0], c.hit[1] + extra(&c.effect).unwrap_or(0)])));
    out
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
    fn fighter(&self, hero: u64) -> Option<&Fighter> {
        self.duel().and_then(|d| d.fighters.iter().find(|f| f.hero == hero))
    }
    fn fighter_mut(&mut self, hero: u64) -> Option<&mut Fighter> {
        self.duel_mut().and_then(|d| d.fighters.iter_mut().find(|f| f.hero == hero))
    }
    fn effects(&self, hero: u64) -> Effects {
        self.fighter(hero).map(|f| f.effects.clone()).unwrap_or_default()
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

    /// "Ada's Rogue" / "Grey Wolf 3".
    pub fn hero_label(&self, id: u64, assets: &AssetPack) -> String {
        let Some(h) = self.hero(id) else { return "a fallen hero".into() };
        let title = assets.hero_title(&h.config_id);
        match h.owner {
            Side::Player(p) => format!("{}'s {title}", self.players[p].name),
            Side::Neutral => format!("{title} {}", h.index),
        }
    }

    fn side_name(&self, s: Side) -> String {
        match s {
            Side::Player(p) => self.players[p].name.clone(),
            Side::Neutral => "The neutral forces".into(),
        }
    }

    /// Start combat on every tile with two or more sides.
    pub fn begin_combat(&mut self, assets: &AssetPack) {
        let queue: Vec<HexCoord> = self.tiles.values().filter(|t| t.sides().len() >= 2).map(|t| t.coord).collect();
        self.combat = Some(CombatState { queue, duel: None, log: vec![], history: vec![], strikes: 0 });
        self.battle_report.clear();
        self.phase = Phase::Combat;
        self.next_fight(assets);
    }

    fn next_fight(&mut self, assets: &AssetPack) {
        loop {
            let cs = self.cs();
            if cs.queue.is_empty() {
                self.finish_round(assets);
                return;
            }
            let coord = cs.queue.remove(0);
            let Some(tile) = self.tile(coord) else { continue };
            // Each side's entry = its earliest hero; latest entrants fight first.
            let mut sides: Vec<(Side, u64)> = Vec::new();
            for h in &tile.heroes {
                match sides.iter_mut().find(|(s, _)| *s == h.owner) {
                    Some((_, e)) => *e = (*e).min(h.entry_order),
                    None => sides.push((h.owner, h.entry_order)),
                }
            }
            if sides.len() < 2 {
                continue;
            }
            sides.sort_by_key(|(_, e)| std::cmp::Reverse(*e));
            let order: Vec<Side> = sides.into_iter().map(|(s, _)| s).collect();
            self.start_duel(coord, order[1], order[0], order[2..].to_vec(), assets);
            return;
        }
    }

    fn start_duel(&mut self, tile: HexCoord, champion: Side, challenger: Side, remaining: Vec<Side>, assets: &AssetPack) {
        let neutral_controller = if [champion, challenger].contains(&Side::Neutral) {
            self.pick_neutral_controller(champion, challenger)
        } else {
            None
        };
        for p in [champion, challenger].into_iter().filter_map(Side::player_index) {
            self.players[p].combats_this_round += 1;
        }
        let heroes: Vec<Hero> =
            self.tile(tile).map(|t| t.heroes.iter().filter(|h| [champion, challenger].contains(&h.owner)).cloned().collect()).unwrap_or_default();
        for h in &heroes {
            if !self.battle_report.iter().any(|r| r.hero == h.id) {
                self.battle_report.push(BattleRecord {
                    hero: h.id,
                    side: h.owner,
                    index: h.index,
                    config_id: h.config_id.clone(),
                    hp_before: h.hp,
                    hp_after: h.hp,
                    retreated: false,
                });
            }
        }
        self.cs().duel = Some(Duel {
            tile,
            champion,
            challenger,
            remaining,
            round: 0,
            step: DuelStep::Orders,
            neutral_controller,
            queue: vec![],
            cursor: 0,
            // Effects start clean in every battle.
            fighters: heroes
                .iter()
                .map(|h| Fighter {
                    hero: h.id,
                    side: h.owner,
                    revealed: false,
                    acted: false,
                    done: vec![],
                    effects: Effects::default(),
                    stance: Stance::default(),
                    order: None,
                })
                .collect(),
            work: VecDeque::new(),
            strike: None,
            absorb: None,
        });
        let msg = format!("Battle at {tile}: {} (defending) against {}", self.side_name(champion), self.side_name(challenger));
        self.clog(msg.clone());
        self.notify(None, NotificationKind::Warning, msg);
        if let Some(c) = neutral_controller {
            self.notify(Some(c), NotificationKind::Info, format!("You command the neutral forces at {tile}"));
        }
        self.next_combat_round(assets);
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

    /// Collect orders for the next combat round.
    fn next_combat_round(&mut self, assets: &AssetPack) {
        let Some(d) = self.duel() else { return };
        let champion = d.champion;
        // Initiative, then the defender, then whoever arrived first.
        let mut order: Vec<(i32, bool, u64, u64)> = d
            .fighters
            .iter()
            .filter_map(|f| {
                let h = self.hero(f.hero)?;
                let initiative = stats(h, assets).initiative - f.effects.get(Effect::Daze);
                Some((-initiative, f.side != champion, h.entry_order, f.hero))
            })
            .collect();
        order.sort();
        let d = self.duel_mut().unwrap();
        d.round += 1;
        d.step = DuelStep::Orders;
        d.cursor = 0;
        d.queue = order.iter().map(|o| o.3).collect();
        let queue = d.queue.clone();
        d.fighters.sort_by_key(|f| queue.iter().position(|q| *q == f.hero));
        for f in &mut d.fighters {
            f.order = None;
            f.revealed = false;
            f.acted = false;
            f.done.clear();
            f.stance = Stance::default();
        }
        let round = d.round;
        self.clog(format!("Combat round {round}"));
    }

    /// Rounds still to fight before a hero may retreat (0 = now).
    pub fn rounds_until_retreat(round: u32, assets: &AssetPack) -> u32 {
        (assets.rules.combat.retreat_after + 1).saturating_sub(round)
    }

    fn check_order(&self, hero_id: u64, order: &Order, assets: &AssetPack) -> Result<(), String> {
        let d = self.duel().ok_or("no battle is running")?;
        let hero = self.hero(hero_id).ok_or("that hero is gone")?;
        let actions = match order {
            Order::Wait => return Ok(()),
            Order::Retreat { to } => {
                let wait = Self::rounds_until_retreat(d.round, assets);
                if wait > 0 {
                    return Err(format!("you can only retreat after {} combat rounds", assets.rules.combat.retreat_after));
                }
                if !targeting::retreat_targets(&self.tiles, hero.owner, d.tile).contains(to) {
                    return Err("retreat needs an adjacent tile without enemies".into());
                }
                return Ok(());
            }
            Order::Act { actions } => actions,
        };
        let fighters: Vec<(u64, Side)> = d.fighters.iter().map(|f| (f.hero, f.side)).collect();
        let mut specs = Vec::new();
        for a in actions {
            let spec = find_action(hero, a.source, assets).ok_or("that action is not available")?;
            let legal = action_targets(&fighters, hero_id, spec);
            let mut unique = a.targets.clone();
            unique.sort();
            unique.dedup();
            if unique.len() != a.targets.len() {
                return Err(format!("{}: a hero was chosen twice", spec.name));
            }
            if spec.needs_target() {
                if a.targets.is_empty() || a.targets.len() > spec.max_targets() {
                    return Err(format!("{}: choose 1 to {} targets", spec.name, spec.max_targets()));
                }
                if !a.targets.iter().all(|t| legal.contains(t)) {
                    return Err(format!("{} cannot be used on that hero", spec.name));
                }
            } else if !a.targets.is_empty() {
                return Err(format!("{} needs no target", spec.name));
            }
            if spec.repair > 0 {
                let uid = a.repair.ok_or("choose an item to repair")?;
                let holder = if spec.needs_target() { a.targets.first().copied().unwrap_or(hero_id) } else { hero_id };
                let item = self.hero(holder).and_then(|h| h.item(uid)).ok_or("that hero does not carry that item")?;
                if !repairable(item, assets) {
                    return Err("only a worn primary, secondary or armor can be repaired".into());
                }
            }
            specs.push(spec);
        }
        match specs.len() {
            0 => Err("choose an action".into()),
            1 => Ok(()),
            2 if actions[0].source == actions[1].source => Err("choose two different actions".into()),
            2 if specs.iter().any(|s| s.second_action) => Ok(()),
            _ => Err("only some items allow a second action".into()),
        }
    }

    /// Give one hero its secret order for the current combat round.
    pub fn submit_order(&mut self, player: usize, hero: u64, order: Order, assets: &AssetPack) -> Result<(), String> {
        let d = self.duel().ok_or("no battle is running")?;
        if d.step != DuelStep::Orders {
            return Err("orders are locked in for this combat round".into());
        }
        let f = d.fighters.iter().find(|f| f.hero == hero).ok_or("that hero is not in this battle")?;
        if self.controller_of(f.side) != Some(player) {
            return Err("you do not command that hero".into());
        }
        if f.order.is_some() {
            return Err("that hero already has orders".into());
        }
        self.check_order(hero, &order, assets)?;
        let f = self.fighter_mut(hero).unwrap();
        f.done = vec![false; if let Order::Act { actions } = &order { actions.len() } else { 0 }];
        f.order = Some(order);
        let d = self.duel_mut().unwrap();
        if d.fighters.iter().all(|f| f.order.is_some()) {
            d.step = DuelStep::Resolve;
            self.advance(assets);
        }
        Ok(())
    }

    fn side_alive(&self, tile: HexCoord, side: Side) -> bool {
        self.tile(tile).is_some_and(|t| t.heroes.iter().any(|h| h.owner == side))
    }

    /// Carry out orders until a player has to do something.
    fn advance(&mut self, assets: &AssetPack) {
        loop {
            let Some(d) = self.duel_mut() else { return };
            if d.step == DuelStep::Orders || d.strike.is_some() || d.absorb.is_some() {
                return;
            }
            if let Some(w) = d.work.pop_front() {
                self.work(w, assets);
                continue;
            }
            let (tile, champion, challenger) = (d.tile, d.champion, d.challenger);
            if !self.side_alive(tile, champion) || !self.side_alive(tile, challenger) {
                self.finish_duel(assets);
                return;
            }
            let d = self.duel_mut().unwrap();
            let Some(&hero) = d.queue.get(d.cursor) else {
                self.end_combat_round(assets);
                continue;
            };
            d.cursor += 1;
            let Some(f) = d.fighters.iter_mut().find(|f| f.hero == hero) else { continue };
            f.revealed = true;
            f.acted = true;
            match f.order.clone() {
                Some(Order::Retreat { to }) => self.retreat(hero, to, assets),
                Some(Order::Act { actions }) => {
                    d.work.extend((0..actions.len()).map(|index| Work::Act { hero, index }));
                }
                Some(Order::Wait) | None => {
                    let label = self.hero_label(hero, assets);
                    self.clog(format!("{label} waits"));
                }
            }
        }
    }

    fn retreat(&mut self, hero: u64, to: HexCoord, assets: &AssetPack) {
        let label = self.hero_label(hero, assets);
        let from = self.find_hero_tile(hero).unwrap_or(to);
        let side = self.hero(hero).map(|h| h.owner).unwrap_or(Side::Neutral);
        if !targeting::retreat_targets(&self.tiles, side, from).contains(&to) {
            self.clog(format!("{label} finds the way out blocked"));
            return;
        }
        self.relocate_hero(hero, to);
        if let Some(h) = self.hero_mut(hero) {
            h.retreated = true;
        }
        if let Some(r) = self.battle_report.iter_mut().find(|r| r.hero == hero) {
            r.retreated = true;
        }
        self.drop_fighter(hero);
        let msg = format!("{label} retreats to {to}");
        self.clog(msg.clone());
        self.notify(None, NotificationKind::Info, msg);
    }

    fn drop_fighter(&mut self, hero: u64) {
        if let Some(d) = self.duel_mut() {
            d.fighters.retain(|f| f.hero != hero);
        }
    }

    fn work(&mut self, w: Work, assets: &AssetPack) {
        match w {
            Work::Act { hero, index } => self.act(hero, index, assets),
            Work::Strike { attacker, mut targets, spec, rolls } => {
                if targets.is_empty() {
                    return;
                }
                let target = targets.remove(0);
                let Some(action) = spec.get(assets) else { return };
                let (mine, rest) = rolls.split_at(wheels(action, self.hero(target), assets).len().min(rolls.len()));
                let (mine, rest) = (mine.to_vec(), rest.to_vec());
                self.push_work(vec![Work::Strike { attacker, targets, spec, rolls: rest }]);
                self.land(attacker, target, action, &mine, assets);
            }
            Work::Damage { target, amount, ignore_defense, heal, leech } => self.damage(target, amount, ignore_defense, heal, leech, assets),
        }
    }

    fn push_work(&mut self, steps: Vec<Work>) {
        if let Some(d) = self.duel_mut() {
            for w in steps.into_iter().rev() {
                d.work.push_front(w);
            }
        }
    }

    /// Carry out one planned action, unless it already happened as a reaction.
    fn act(&mut self, hero_id: u64, index: usize, assets: &AssetPack) {
        let Some(f) = self.fighter_mut(hero_id) else { return };
        let Some(Order::Act { actions }) = &f.order else { return };
        let Some(plan) = actions.get(index).cloned() else { return };
        if std::mem::replace(&mut f.done[index], true) {
            return;
        }
        let side = f.side;
        let label = self.hero_label(hero_id, assets);
        let Some(hero) = self.hero_mut(hero_id) else { return };
        let Some(spec) = find_action(hero, plan.source, assets) else {
            self.clog(format!("{label}'s item is broken, so nothing happens"));
            return;
        };
        let spec_ref = match plan.source {
            ActionSource::Base { index } => SpecRef { item: false, config_id: hero.config_id.clone(), index },
            ActionSource::Item { uid, index } => {
                let item = hero.items.iter_mut().find(|i| i.uid == uid).unwrap();
                item.uses -= 1;
                SpecRef { item: true, config_id: item.config_id.clone(), index }
            }
        };
        self.clog(format!("{label}: {}", spec.name));
        self.clamp_hp(hero_id, assets);

        // What the action does to its user.
        if let Some(c) = &spec.consume {
            let points = self.fighter_mut(hero_id).map(|f| f.effects.take(c.effect)).unwrap_or(0);
            self.heal(hero_id, points * c.times, assets);
        }
        self.heal(hero_id, spec.heal_self, assets);
        let f = self.fighter_mut(hero_id).unwrap();
        for (e, n) in &spec.apply_self {
            f.effects.add(*e, *n);
        }
        if spec.guard {
            f.stance.guard = plan.targets.first().copied();
        }
        f.stance.parry |= spec.parry;
        f.stance.parry_damage = f.stance.parry_damage.max(spec.parry_damage);
        f.stance.retaliate += spec.retaliate;
        for (e, n) in &spec.retaliate_apply {
            f.stance.retaliate_apply.add(*e, *n);
        }
        let mut steps = Vec::new();
        if spec.self_damage > 0 {
            steps.push(Work::Damage { target: hero_id, amount: spec.self_damage, ignore_defense: true, heal: None, leech: 0 });
        }

        if spec.is_hostile() {
            self.attack(hero_id, side, &plan, spec, &spec_ref, assets);
        } else {
            let targets: Vec<u64> = match spec.target {
                TargetKind::Oneself => vec![hero_id],
                TargetKind::Team => self.duel().unwrap().fighters.iter().filter(|f| f.side == side).map(|f| f.hero).collect(),
                _ => plan.targets.iter().copied().filter(|t| self.fighter(*t).is_some()).collect(),
            };
            for t in targets {
                steps.extend(self.support(t, spec, plan.repair, assets));
            }
        }
        self.push_work(steps);
    }

    /// Help one hero. Returns damage the cure causes, if any.
    fn support(&mut self, target: u64, spec: &ActionSpec, repair: Option<u64>, assets: &AssetPack) -> Option<Work> {
        let f = self.fighter_mut(target)?;
        for e in &spec.clear {
            f.effects.take(*e);
        }
        for (e, n) in &spec.reduce {
            f.effects.add(*e, -*n);
        }
        for (e, n) in &spec.apply {
            f.effects.add(*e, *n);
        }
        self.heal(target, if spec.heal_full { i32::MAX } else { spec.heal }, assets);
        if spec.repair > 0 {
            if let Some(item) = self.hero_mut(target).and_then(|h| h.items.iter_mut().find(|i| Some(i.uid) == repair)) {
                let max = assets.item(&item.config_id).map(|c| c.required.uses).unwrap_or(item.uses);
                item.uses = (item.uses + spec.repair).min(max);
            }
        }
        (spec.damage > 0).then_some(Work::Damage { target, amount: spec.damage, ignore_defense: true, heal: None, leech: 0 })
    }

    fn heal(&mut self, hero: u64, amount: i32, assets: &AssetPack) {
        if amount <= 0 {
            return;
        }
        let Some(h) = self.hero(hero) else { return };
        let max = stats(h, assets).hp;
        let h = self.hero_mut(hero).unwrap();
        h.hp = h.hp.saturating_add(amount).min(max).max(h.hp);
    }

    /// Breaking an item can lower the HP maximum.
    fn clamp_hp(&mut self, hero: u64, assets: &AssetPack) {
        let Some(h) = self.hero(hero) else { return };
        let max = stats(h, assets).hp;
        let h = self.hero_mut(hero).unwrap();
        h.hp = h.hp.min(max);
    }

    /// Use the defensive actions a hero has planned, now that it is attacked.
    fn react(&mut self, hero: u64, assets: &AssetPack) {
        let Some(h) = self.hero(hero).cloned() else { return };
        let Some(Order::Act { actions }) = self.fighter(hero).and_then(|f| f.order.clone()) else { return };
        for (i, a) in actions.iter().enumerate() {
            let done = self.fighter(hero).is_some_and(|f| f.done[i]);
            if !done && find_action(&h, a.source, assets).is_some_and(|s| s.is_reaction()) {
                self.act(hero, i, assets);
            }
        }
    }

    /// Aim a hostile action: bodyguards step in, defenders react, and the
    /// wheels are rolled.
    fn attack(&mut self, attacker: u64, side: Side, plan: &PlannedAction, spec: &ActionSpec, spec_ref: &SpecRef, assets: &AssetPack) {
        let enemies: Vec<u64> = self.duel().unwrap().fighters.iter().filter(|f| f.side != side).map(|f| f.hero).collect();
        let mut targets: Vec<u64> = plan.targets.iter().copied().filter(|t| enemies.contains(t)).collect();
        if targets.is_empty() {
            // Everyone aimed at is gone: strike whoever still stands.
            targets.extend(enemies.first());
        }
        let mut reached = Vec::new();
        let mut rolls = Vec::new();
        for aimed in targets {
            let mut target = aimed;
            if let Some(f) = self.fighter_mut(aimed) {
                f.revealed = true;
            }
            if spec.is_attack() {
                let guard = self.guard_of(aimed, assets);
                if let Some(g) = guard {
                    self.fighter_mut(g).unwrap().revealed = true;
                    self.react(g, assets);
                    if self.fighter(g).is_some_and(|f| f.stance.guard == Some(aimed)) {
                        let (a, b) = (self.hero_label(g, assets), self.hero_label(aimed, assets));
                        self.clog(format!("{a} steps in front of {b}"));
                        target = g;
                    }
                }
                self.react(target, assets);
            }
            let (ours, theirs) = (self.effects(attacker), self.effects(target));
            for (effect, [hits, blanks]) in wheels(spec, self.hero(target), assets) {
                let blanks = if effect.is_none() { attack_blanks(blanks, &ours, &theirs) } else { blanks };
                let field = self.rng().gen_range(0..(hits + blanks).max(1));
                rolls.push(Roll { target, effect, hits, blanks, field });
            }
            reached.push(target);
        }
        self.push_work(vec![Work::Strike { attacker, targets: reached, spec: spec_ref.clone(), rolls: vec![] }]);
        if rolls.is_empty() {
            return;
        }
        let title = format!("{}: {}", self.hero_label(attacker, assets), spec.name);
        let by_player = self.controller_of(side).unwrap_or(0);
        let cs = self.cs();
        cs.strikes += 1;
        let id = cs.strikes;
        cs.history.push(StrikeRecord { id, title, rolls: rolls.clone() });
        if cs.history.len() > 20 {
            cs.history.remove(0);
        }
        let d = self.duel_mut().unwrap();
        d.step = DuelStep::Spin;
        d.strike = Some(PendingStrike { id, attacker, by_player, spun: vec![false; rolls.len()], rolls });
    }

    /// The hero that has ordered itself to protect `hero`, if its guard holds.
    fn guard_of(&self, hero: u64, assets: &AssetPack) -> Option<u64> {
        self.duel()?
            .fighters
            .iter()
            .filter(|f| f.hero != hero)
            .find(|f| {
                let planned = match &f.order {
                    Some(Order::Act { actions }) => actions.iter().enumerate().any(|(i, a)| {
                        let spec = self.hero(f.hero).and_then(|h| find_action(h, a.source, assets));
                        !f.done[i] && a.targets.contains(&hero) && spec.is_some_and(|s| s.guard)
                    }),
                    _ => false,
                };
                f.stance.guard == Some(hero) || planned
            })
            .map(|f| f.hero)
    }

    /// The attacker's controller spins one wheel of the pending strike. Its
    /// outcome is already rolled; spinning is what shows it to the table.
    pub fn spin_wheel(&mut self, player: usize, wheel: usize) -> Result<(), String> {
        let s = self.duel_mut().and_then(|d| d.strike.as_mut()).ok_or("no wheel to spin")?;
        if s.by_player != player {
            return Err("it is not your strike".into());
        }
        // A repeated click is harmless.
        *s.spun.get_mut(wheel).ok_or("there is no such wheel")? = true;
        Ok(())
    }

    /// Apply the strike once its wheels have stopped.
    pub fn resolve_strike(&mut self, player: usize, assets: &AssetPack) -> Result<(), String> {
        let d = self.duel_mut().ok_or("no battle is running")?;
        let s = d.strike.as_ref().ok_or("no strike to resolve")?;
        if s.by_player != player {
            return Err("it is not your strike".into());
        }
        if !s.all_spun() {
            return Err("spin every wheel first".into());
        }
        let rolled = d.strike.take().map(|s| s.rolls).unwrap_or_default();
        for w in &mut d.work {
            if let Work::Strike { rolls, .. } = w {
                *rolls = rolled;
                break;
            }
        }
        d.step = DuelStep::Resolve;
        self.advance(assets);
        Ok(())
    }

    /// An attack reaches its target.
    fn land(&mut self, attacker: u64, target: u64, spec: &ActionSpec, rolls: &[Roll], assets: &AssetPack) {
        let Some(f) = self.fighter(target) else { return };
        let stance = f.stance.clone();
        // Effects without a wheel of their own come with the hit.
        let won = |e| rolls.iter().find(|r| r.effect == e).is_none_or(Roll::success);
        let hit = won(None);
        let mut effects = Effects::default();
        for (e, n) in &spec.apply {
            if won(Some(*e)) {
                effects.add(*e, *n);
            }
        }
        for c in spec.chance.iter().filter(|c| won(Some(c.effect))) {
            effects.add(c.effect, c.points);
        }
        let label = self.hero_label(target, assets);
        let attack = spec.is_attack();
        let parried = hit && attack && stance.parry && !spec.ignore_parry;
        let mut steps = Vec::new();
        if !hit {
            self.clog(format!("{} misses {label}", spec.name));
        } else if parried {
            self.clog(format!("{label} parries {}", spec.name));
            if stance.parry_damage > 0 {
                steps.push(Work::Damage { target, amount: stance.parry_damage, ignore_defense: true, heal: None, leech: 0 });
            }
        } else {
            let strength = self.effects(attacker).get(Effect::Strength);
            let f = self.fighter_mut(target).unwrap();
            let mut amount = spec.damage;
            if let Some(d) = &spec.damage_per {
                amount += d.times * f.effects.get(d.effect);
            }
            if let Some(d) = &spec.detonate {
                amount += d.times * f.effects.take(d.effect);
            }
            if attack && amount > 0 {
                amount += strength;
            }
            if spec.fire && f.effects.take(Effect::Oily) > 0 {
                amount *= 2;
            }
            for (e, n) in effects.iter() {
                f.effects.add(e, n);
            }
            if !effects.0.is_empty() {
                let list: Vec<String> = effects.iter().map(|(e, n)| format!("{n} {}", e.name())).collect();
                self.clog(format!("{label} gets {}", list.join(", ")));
            }
            if amount > 0 {
                steps.push(Work::Damage { target, amount, ignore_defense: spec.ignore_defense, heal: (spec.leech > 0).then_some(attacker), leech: spec.leech });
            }
        }
        // Parrying stances answer what they parry; others answer any attack.
        let answers = attack && !spec.ignore_retaliation && (!stance.parry || parried);
        if answers && (stance.retaliate > 0 || !stance.retaliate_apply.0.is_empty()) && self.fighter(attacker).is_some() {
            self.clog(format!("{label} retaliates"));
            let f = self.fighter_mut(attacker).unwrap();
            for (e, n) in stance.retaliate_apply.iter() {
                f.effects.add(e, n);
            }
            if stance.retaliate > 0 {
                steps.push(Work::Damage { target: attacker, amount: stance.retaliate, ignore_defense: false, heal: None, leech: 0 });
            }
        }
        self.push_work(steps);
    }

    fn damage(&mut self, target: u64, amount: i32, ignore_defense: bool, heal: Option<u64>, leech: i32, assets: &AssetPack) {
        let Some(f) = self.fighter_mut(target) else { return };
        let mut amount = amount;
        if !ignore_defense {
            let blocked = f.effects.get(Effect::Defense).min(amount);
            f.effects.add(Effect::Defense, -blocked);
            amount -= blocked;
        }
        let side = f.side;
        let label = self.hero_label(target, assets);
        if amount <= 0 {
            self.clog(format!("{label} blocks the hit"));
            return;
        }
        let Some(hero) = self.hero_mut(target) else { return };
        if amount >= hero.hp {
            // Not enough HP: an item has to take the hit.
            let usable: Vec<u64> = hero.items.iter().filter(|i| i.uses > 0).map(|i| i.uid).collect();
            match usable[..] {
                [] => {}
                [only] => return self.absorb(target, only, assets),
                _ => {
                    let by_player = self.controller_of(side).unwrap_or(0);
                    let d = self.duel_mut().unwrap();
                    d.step = DuelStep::Absorb;
                    d.absorb = Some(PendingAbsorb { hero: target, by_player, damage: amount });
                    return;
                }
            }
        }
        let hero = self.hero_mut(target).unwrap();
        let taken = amount.min(hero.hp);
        hero.hp -= taken;
        let dead = hero.hp <= 0;
        self.clog(format!("{label} loses {taken} HP"));
        if dead {
            self.fall(target, assets);
        }
        if let Some(h) = heal {
            self.heal(h, taken * leech / 100, assets);
        }
    }

    fn absorb(&mut self, hero: u64, item: u64, assets: &AssetPack) {
        let label = self.hero_label(hero, assets);
        let Some(i) = self.hero_mut(hero).and_then(|h| h.items.iter_mut().find(|i| i.uid == item)) else { return };
        i.uses -= 1;
        let (title, left) = (assets.item_title(&i.config_id).to_string(), i.uses);
        self.clamp_hp(hero, assets);
        self.clog(if left > 0 { format!("{label}'s {title} takes the hit ({left} uses left)") } else { format!("{label}'s {title} takes the hit and breaks") });
    }

    /// Choose the item that takes a lethal hit.
    pub fn absorb_hit(&mut self, player: usize, item: u64, assets: &AssetPack) -> Result<(), String> {
        let d = self.duel().ok_or("no battle is running")?;
        let a = d.absorb.clone().ok_or("there is no hit to redirect")?;
        if a.by_player != player {
            return Err("that is not your hero".into());
        }
        if !self.hero(a.hero).and_then(|h| h.item(item)).is_some_and(|i| i.uses > 0) {
            return Err("that item cannot take the hit".into());
        }
        let d = self.duel_mut().unwrap();
        d.absorb = None;
        d.step = DuelStep::Resolve;
        self.absorb(a.hero, item, assets);
        self.advance(assets);
        Ok(())
    }

    /// A hero dies; its items stay on the tile for whoever gathers there.
    fn fall(&mut self, hero: u64, assets: &AssetPack) {
        let label = self.hero_label(hero, assets);
        let Some(coord) = self.find_hero_tile(hero) else { return };
        let tile = self.tile_mut(coord).unwrap();
        let i = tile.heroes.iter().position(|h| h.id == hero).unwrap();
        let dead = tile.heroes.remove(i);
        tile.loot.extend(dead.items);
        if let Some(r) = self.battle_report.iter_mut().find(|r| r.hero == hero) {
            r.hp_after = 0;
        }
        self.drop_fighter(hero);
        let msg = format!("{label} has fallen");
        self.clog(msg.clone());
        self.notify(None, NotificationKind::Warning, msg);
    }

    /// Effects tick, fade, and a new round begins.
    fn end_combat_round(&mut self, assets: &AssetPack) {
        let heroes: Vec<u64> = self.duel().unwrap().fighters.iter().map(|f| f.hero).collect();
        for id in heroes {
            let fx = self.effects(id);
            self.heal(id, fx.get(Effect::Regeneration), assets);
            // Wounds are not hits: neither defense nor items stop them.
            let wounds = fx.get(Effect::Bleeding) + fx.get(Effect::Infection);
            let decay = self.hero(id).and_then(|h| assets.hero(&h.config_id)).map(|h| h.modifiers.decay.clone()).unwrap_or_default();
            let f = self.fighter_mut(id).unwrap();
            f.effects.take(Effect::Defense);
            if fx.get(Effect::Infection) > 0 {
                f.effects.add(Effect::Infection, 1);
            }
            for e in [Effect::Marked, Effect::Strength, Effect::Stunned, Effect::Daze, Effect::Curse, Effect::Regeneration] {
                f.effects.add(e, -decay.get(&e).copied().unwrap_or(1));
            }
            if wounds > 0 {
                let label = self.hero_label(id, assets);
                self.clog(format!("{label} loses {wounds} HP to wounds"));
                let h = self.hero_mut(id).unwrap();
                h.hp -= wounds;
                if h.hp <= 0 {
                    self.fall(id, assets);
                }
            }
        }
        let d = self.duel().unwrap();
        let (tile, champion, challenger) = (d.tile, d.champion, d.challenger);
        // Otherwise `advance` sees that a side is gone and ends the duel.
        if self.side_alive(tile, champion) && self.side_alive(tile, challenger) {
            self.next_combat_round(assets);
        }
    }

    fn finish_duel(&mut self, assets: &AssetPack) {
        let d = self.cs().duel.take().unwrap();
        let winner = [d.champion, d.challenger].into_iter().find(|s| self.side_alive(d.tile, *s));
        let msg = match winner {
            Some(w) => format!("{} won the battle at {}", self.side_name(w), d.tile),
            None => format!("Nobody is left standing at {}", d.tile),
        };
        self.clog(msg.clone());
        self.notify(None, NotificationKind::Success, msg);
        let heroes: Vec<(u64, i32)> = self.tiles.values().flat_map(|t| t.heroes.iter().map(|h| (h.id, h.hp))).collect();
        for r in &mut self.battle_report {
            if let Some((_, hp)) = heroes.iter().find(|(id, _)| *id == r.hero) {
                r.hp_after = *hp;
            }
        }

        let mut next: Vec<Side> = winner.into_iter().chain(d.remaining).collect();
        if next.len() >= 2 {
            let (challenger, champion) = (next.remove(0), next.remove(0));
            self.start_duel(d.tile, champion, challenger, next, assets);
        } else {
            self.next_fight(assets);
        }
    }

    pub(crate) fn relocate_hero(&mut self, hero: u64, to: HexCoord) {
        let Some(from) = self.find_hero_tile(hero) else { return };
        let entry = self.ids.entry();
        let heroes = &mut self.tile_mut(from).unwrap().heroes;
        let i = heroes.iter().position(|h| h.id == hero).unwrap();
        let mut h = heroes.remove(i);
        h.entry_order = entry;
        if let Some(dest) = self.tile_mut(to) {
            dest.heroes.push(h);
        }
    }
}
