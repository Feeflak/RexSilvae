//! Board-round rules: simultaneous turns, card effects, exploration events,
//! round end, income (spec 7, 8, 9.1).

use std::collections::BTreeMap;

use rand::Rng;

use crate::assets::{AssetPack, CardPick, TileTarget, market_targets};
use crate::map_gen::{expand_units, neutral_army};
use crate::state::{GameState, PendingEvent, PlayAction, TurnAction, shuffle};
use crate::targeting;
use crate::types::{
    Army, BuildingInstance, CardInstance, CardKind, HexCoord, Material, NotificationKind, Phase, Resources, Side,
    TileState,
};

impl GameState {
    // ------------------------------------------------------------------ submit

    /// Receive one simultaneous turn submission. It is validated immediately so
    /// the player gets instant feedback; the turn resolves once every active
    /// player has submitted.
    pub fn submit_turn(&mut self, p: usize, action: TurnAction, assets: &AssetPack) -> Result<(), String> {
        if self.phase != Phase::Turn {
            return Err("cards can only be played during the board round".into());
        }
        let player = self.players.get(p).ok_or("unknown player")?;
        if player.passed {
            return Err("you already passed this round".into());
        }
        if player.submitted.is_some() {
            return Err("you already submitted this turn — wait for the others".into());
        }
        if player.pending_event.is_some() {
            return Err("resolve your exploration event first".into());
        }
        if let TurnAction::Play(a) = &action {
            self.validate_play(p, a, assets)?;
        }
        self.players[p].submitted = Some(action);
        self.try_resolve_turn(assets);
        Ok(())
    }

    /// Withdraw a submission before the turn resolves.
    pub fn retract_turn(&mut self, p: usize) -> Result<(), String> {
        if self.phase != Phase::Turn {
            return Err("nothing to retract".into());
        }
        let player = self.players.get_mut(p).ok_or("unknown player")?;
        player.submitted.take().map(|_| ()).ok_or_else(|| "nothing to retract".into())
    }

    fn try_resolve_turn(&mut self, assets: &AssetPack) {
        let active = self.active_players();
        if !active.is_empty() && active.iter().all(|p| self.players[*p].submitted.is_some()) {
            self.resolve_turn(assets);
        }
    }

    // ---------------------------------------------------------------- validate

    /// Full legality check of a card play against the current state.
    pub fn validate_play(&self, p: usize, a: &PlayAction, assets: &AssetPack) -> Result<(), String> {
        let player = &self.players[p];
        let card = player
            .hand
            .iter()
            .chain(player.reserved.iter())
            .find(|c| c.uid == a.card_uid)
            .ok_or("that card is not in your hand")?;
        let cfg = assets.card(&card.config_id).ok_or("unknown card")?;
        let title = &cfg.required.title;
        let e = &cfg.parsed.effect;
        if e.unplayable {
            return Err(format!("{title} cannot be played"));
        }
        let mut cost = cfg.parsed.cost.clone();
        if let Some(c) = &e.convert {
            cost.add_all(&c.from);
        }
        let needs = e.targets();
        let mut need_army = needs.army;
        let mut need_army_on_land = false;
        let mut tile_kind = needs.tile;
        let mut building_to_place: Option<String> = e.build.clone();

        if let Some(spec) = &e.buy_from_market {
            let pick = a.market.as_ref().ok_or("choose a card in the market")?;
            if let Some(k) = spec.kind {
                if pick.kind != k {
                    return Err(format!("{title} can only buy {} cards", k.as_str()));
                }
            }
            let id = self
                .market
                .hand(pick.kind)
                .get(pick.index)
                .filter(|id| **id == pick.card_id)
                .ok_or("that market card is no longer available")?;
            let price = assets.market_price(pick.kind, id).ok_or("unknown market card")?.discounted(spec.discount);
            cost.add_all(&price);
            let (army, tile) = market_targets(pick.kind);
            if army {
                need_army = true;
                need_army_on_land = true;
            }
            if tile.is_some() {
                tile_kind = tile;
                building_to_place = Some(id.clone());
            }
        }
        if !player.resources.can_pay(&cost) {
            return Err(format!("not enough resources — {title} needs {}", cost.describe()));
        }

        if need_army {
            let army_id = a.army.ok_or("choose one of your armies")?;
            let (tile, army) = targeting::find_army(&self.tiles, army_id).ok_or("that army no longer exists")?;
            if army.owner != Side::Player(p) {
                return Err("that is not your army".into());
            }
            if need_army_on_land && tile.owner() != Some(p) {
                return Err("recruits can only join an army standing on your own territory".into());
            }
        }

        if let Some(kind) = tile_kind {
            let coord = a.tile.ok_or("choose a tile")?;
            let reach = match kind {
                TileTarget::MoveDestination => e.move_tiles.unwrap_or(1),
                TileTarget::Explore => e.explore.unwrap_or(1),
                _ => 0,
            };
            let valid = targeting::tile_targets(&self.tiles, p, kind, a.army, reach, assets);
            if !valid.contains(&coord) {
                return Err(match kind {
                    TileTarget::MoveDestination => format!("that tile is not reachable within {reach} revealed tiles"),
                    TileTarget::Explore => format!("you can only explore face-down tiles within {reach} of your land or armies"),
                    TileTarget::Integrate => "integrate needs a revealed tile next to your land (or under your army) that is free of enemies".into(),
                    TileTarget::Build => "build on your own territory with a free building slot".into(),
                    TileTarget::OwnTile => "choose one of your own tiles".into(),
                });
            }
            if let (TileTarget::Build, Some(b)) = (kind, &building_to_place) {
                if assets.building(b).is_none() {
                    return Err(format!("unknown building '{b}'"));
                }
            }
        }

        if let Some(pick) = needs.cards {
            let in_hand = |uid: &u64| *uid != a.card_uid && player.hand.iter().any(|c| c.uid == *uid);
            let in_discard = |uid: &u64| player.discard.iter().any(|c| c.uid == *uid);
            let mut unique = a.cards.clone();
            unique.sort();
            unique.dedup();
            if unique.len() != a.cards.len() {
                return Err("a card was selected twice".into());
            }
            match pick {
                CardPick::Discard(n) => {
                    let available = player.hand.iter().filter(|c| c.uid != a.card_uid).count() as i32;
                    let required = n.min(available) as usize;
                    if a.cards.len() != required || !a.cards.iter().all(in_hand) {
                        return Err(format!("choose exactly {required} other card(s) from your hand to discard"));
                    }
                }
                CardPick::Store(n) => {
                    let free = self.reserve_slots(p, assets).saturating_sub(player.reserved.len()) as i32;
                    if a.cards.is_empty() || a.cards.len() as i32 > n.min(free) || !a.cards.iter().all(in_hand) {
                        return Err(format!("choose 1–{} hand card(s) to store (free reserve slots: {free})", n.min(free).max(1)));
                    }
                }
                CardPick::Destroy(n) => {
                    if a.cards.is_empty() || a.cards.len() as i32 > n || !a.cards.iter().all(|u| in_hand(u) || in_discard(u)) {
                        return Err(format!("choose 1–{n} card(s) from your hand or discard pile to destroy"));
                    }
                }
                CardPick::Sell => {
                    if !a.cards.iter().all(in_hand) {
                        return Err("you can only sell cards from your hand".into());
                    }
                }
            }
        }
        if needs.opponent {
            let o = a.opponent.ok_or("choose an opponent")?;
            if o == p || o >= self.players.len() {
                return Err("choose another player".into());
            }
        }
        Ok(())
    }

    // ----------------------------------------------------------------- resolve

    fn resolve_turn(&mut self, assets: &AssetPack) {
        let n = self.players.len();
        let start = (self.turn as usize).wrapping_sub(1) % n.max(1);
        let order: Vec<usize> = (0..n).map(|i| (start + i) % n).filter(|p| self.players[*p].submitted.is_some()).collect();

        // Market contention: same slot bought by several players → dice-off.
        let mut contenders: BTreeMap<(CardKind, usize), Vec<usize>> = BTreeMap::new();
        for &p in &order {
            if let Some(TurnAction::Play(a)) = &self.players[p].submitted {
                if let Some(m) = &a.market {
                    let buys = self.players[p]
                        .hand
                        .iter()
                        .chain(self.players[p].reserved.iter())
                        .find(|c| c.uid == a.card_uid)
                        .and_then(|c| assets.card(&c.config_id))
                        .is_some_and(|c| c.parsed.effect.buy_from_market.is_some());
                    if buys {
                        contenders.entry((m.kind, m.index)).or_default().push(p);
                    }
                }
            }
        }
        let mut losers: Vec<usize> = Vec::new();
        for ((kind, idx), mut players) in contenders {
            if players.len() < 2 {
                continue;
            }
            let card = self.market.hand(kind).get(idx).cloned().unwrap_or_default();
            let mut rng = self.rng();
            let mut rounds = Vec::new();
            while players.len() > 1 {
                let rolls: Vec<(usize, i32)> = players.iter().map(|&p| (p, rng.gen_range(1..=6))).collect();
                let max = rolls.iter().map(|(_, r)| *r).max().unwrap_or(0);
                rounds.push(rolls.iter().map(|(p, r)| format!("{} {r}", self.players[*p].name)).collect::<Vec<_>>().join(" vs "));
                for (p, r) in &rolls {
                    if *r < max {
                        losers.push(*p);
                    }
                }
                players.retain(|p| rolls.iter().any(|(rp, r)| rp == p && *r == max));
            }
            let winner = players[0];
            let title = assets.card_face(kind, &card).map(|f| f.0.to_string()).unwrap_or(card);
            self.notify(
                None,
                NotificationKind::Info,
                format!("Market dice-off for {title}: {} — {} wins", rounds.join("; "), self.players[winner].name),
            );
        }

        for p in order {
            let Some(action) = self.players[p].submitted.take() else { continue };
            match action {
                TurnAction::Pass => {
                    self.players[p].passed = true;
                    self.notify(None, NotificationKind::Info, format!("{} passed", self.players[p].name));
                }
                TurnAction::Play(a) => {
                    if losers.contains(&p) {
                        self.notify(Some(p), NotificationKind::Warning, "You lost the market dice-off — your card returns to hand".into());
                        continue;
                    }
                    match self.validate_play(p, &a, assets) {
                        Ok(()) => self.execute_play(p, &a, assets),
                        Err(reason) => self.notify(
                            Some(p),
                            NotificationKind::Invalid,
                            format!("This action is invalid — {reason} (another player acted first)"),
                        ),
                    }
                }
            }
        }
        self.turn += 1;

        let active = self.active_players();
        if active.is_empty() {
            self.end_board_round(assets);
        } else if active.len() == 1 && self.players.len() > 1 {
            self.notify(Some(active[0]), NotificationKind::Warning, "You are the last player to move".into());
        }
    }

    fn take_card(&mut self, p: usize, uid: u64) -> Option<CardInstance> {
        let pl = &mut self.players[p];
        if let Some(i) = pl.hand.iter().position(|c| c.uid == uid) {
            return Some(pl.hand.remove(i));
        }
        if let Some(i) = pl.reserved.iter().position(|c| c.uid == uid) {
            return Some(pl.reserved.remove(i));
        }
        None
    }

    fn execute_play(&mut self, p: usize, a: &PlayAction, assets: &AssetPack) {
        let Some(card) = self.take_card(p, a.card_uid) else { return };
        let cfg = assets.card(&card.config_id).expect("validated").clone();
        let e = cfg.parsed.effect.clone();
        let title = cfg.required.title.clone();
        let name = self.players[p].name.clone();
        self.players[p].resources.pay(&cfg.parsed.cost);
        let mut summary: Vec<String> = Vec::new();

        // Selected cards.
        if let Some(pick) = e.targets().cards {
            match pick {
                CardPick::Discard(_) => {
                    for uid in &a.cards {
                        if let Some(c) = self.take_card(p, *uid) {
                            self.players[p].discard.push(c);
                        }
                    }
                }
                CardPick::Store(_) => {
                    for uid in &a.cards {
                        if let Some(i) = self.players[p].hand.iter().position(|c| c.uid == *uid) {
                            let c = self.players[p].hand.remove(i);
                            self.players[p].reserved.push(c);
                        }
                    }
                    summary.push(format!("stored {} card(s)", a.cards.len()));
                }
                CardPick::Destroy(_) => {
                    for uid in &a.cards {
                        let pl = &mut self.players[p];
                        let found = if let Some(i) = pl.hand.iter().position(|c| c.uid == *uid) {
                            Some(pl.hand.remove(i))
                        } else {
                            pl.discard.iter().position(|c| c.uid == *uid).map(|i| pl.discard.remove(i))
                        };
                        if let Some(c) = found {
                            pl.destroyed.push(c);
                        }
                    }
                    summary.push(format!("destroyed {} card(s)", a.cards.len()));
                }
                CardPick::Sell => {
                    let spec = e.sell_cards.clone().unwrap_or_default();
                    let mut total = 0;
                    for uid in &a.cards {
                        if let Some(c) = self.take_card(p, *uid) {
                            let value = assets.card(&c.config_id).map(|cc| cc.buy.abs().total()).unwrap_or(0);
                            total += value * spec.multiplier.max(1);
                            self.players[p].discard.push(c);
                        }
                    }
                    let to = spec.to.unwrap_or(Material::Salt);
                    self.players[p].resources.add(to, total);
                    summary.push(format!("sold {} card(s) for {total} {}", a.cards.len(), to.name()));
                }
            }
        }

        // Plain resources.
        if !e.gain.is_empty() {
            self.players[p].resources.add_all(&e.gain);
        }
        if !e.gain_per_tile.is_empty() {
            let owned = targeting::own_tiles(&self.tiles, p).len() as i32;
            self.players[p].resources.add_all(&e.gain_per_tile.scaled(owned));
            summary.push(format!("{owned} tiles counted"));
        }
        if let Some(c) = &e.convert {
            let mut times = 0;
            while times < c.times.max(1) && self.players[p].resources.can_pay(&c.from) {
                self.players[p].resources.pay(&c.from);
                self.players[p].resources.add_all(&c.to);
                times += 1;
            }
            summary.push(format!("converted ×{times}"));
        }
        if !e.steal.is_empty() {
            if let Some(o) = a.opponent {
                let mut taken = Resources::default();
                for (m, want) in e.steal.nonzero() {
                    let have = self.players[o].resources.get(m).max(0);
                    let t = want.min(have);
                    *self.players[o].resources.get_mut(m) -= t;
                    taken.add(m, t);
                }
                self.players[p].resources.add_all(&taken);
                let victim = self.players[o].name.clone();
                self.notify(Some(o), NotificationKind::Warning, format!("{name} stole {} from you!", taken.describe()));
                summary.push(format!("stole {} from {victim}", taken.describe()));
            }
        }

        // Market purchase.
        if let (Some(spec), Some(pick)) = (&e.buy_from_market, &a.market) {
            let id = self.market.hands.get_mut(pick.kind.as_str()).unwrap().remove(pick.index);
            let price = assets.market_price(pick.kind, &id).unwrap_or_default().discounted(spec.discount);
            self.players[p].resources.pay(&price);
            let ctitle = assets.card_face(pick.kind, &id).map(|f| f.0.to_string()).unwrap_or(id.clone());
            match pick.kind {
                CardKind::Action => {
                    let uid = self.ids.uid();
                    self.players[p].discard.push(CardInstance { uid, config_id: id });
                }
                CardKind::Unit => {
                    if let (Some(army_id), Some(u)) = (a.army, assets.unit(&id)) {
                        let hp = u.stats.hp;
                        if let Some(army) = self.army_mut(army_id) {
                            army.units.push(crate::types::UnitInstance { config_id: id.clone(), hp });
                        }
                    }
                    self.market.discards.get_mut("unit").unwrap().push(id);
                }
                CardKind::Building => {
                    if let Some(tile) = a.tile {
                        self.place_building(p, &id, tile);
                    }
                    self.market.discards.get_mut("building").unwrap().push(id);
                }
            }
            summary.push(format!("bought {ctitle}"));
        }

        // Board effects.
        if let (Some(_), Some(army_id), Some(dest)) = (e.move_tiles, a.army, a.tile) {
            self.move_army(army_id, dest);
            summary.push(format!("marched to {dest}"));
        }
        if let (Some(_), Some(coord)) = (e.explore, a.tile) {
            self.reveal_tile(p, coord, assets);
        }
        if let (true, Some(coord)) = (e.integrate, a.tile) {
            self.integrate_tile(p, coord);
            summary.push(format!("integrated {coord}"));
        }
        if let (Some(b), Some(coord)) = (&e.build, a.tile) {
            self.place_building(p, b, coord);
            summary.push(format!("built {}", assets.building(b).map(|c| c.required.title.as_str()).unwrap_or(b)));
        }
        if let (Some(unit), Some(coord)) = (&e.raise_army, a.tile) {
            let units = expand_units(assets, unit, 1);
            let idx = self.players[p].next_army_index;
            self.players[p].next_army_index += 1;
            let army = Army {
                id: self.ids.army(),
                owner: Side::Player(p),
                index: idx,
                units,
                supply_stock: self.supply_production(p, assets),
                entry_order: self.ids.entry(),
                title: String::new(),
            };
            self.tile_mut(coord).unwrap().armies.push(army);
            summary.push(format!("raised army P{}-{idx}", p + 1));
        }
        if let Some(army_id) = a.army {
            if let Some((unit, count)) = &e.recruit {
                let units = expand_units(assets, unit, *count);
                if let Some(army) = self.army_mut(army_id) {
                    army.units.extend(units);
                }
                summary.push(format!("{count}× {} joined", assets.unit(unit).map(|u| u.required.title.as_str()).unwrap_or(unit)));
            }
            if e.heal_army > 0 {
                let heal = e.heal_army;
                let maxes: Vec<i32> = self
                    .army(army_id)
                    .map(|ar| ar.units.iter().map(|u| assets.unit(&u.config_id).map(|c| c.stats.hp).unwrap_or(u.hp)).collect())
                    .unwrap_or_default();
                if let Some(army) = self.army_mut(army_id) {
                    for (u, max) in army.units.iter_mut().zip(maxes) {
                        u.hp = (u.hp + heal).min(max);
                    }
                }
            }
            if e.supply_army > 0 {
                if let Some(army) = self.army_mut(army_id) {
                    army.supply_stock += e.supply_army;
                }
            }
        }
        if e.purge_clog > 0 {
            if let Some(clog) = assets.factions[&self.players[p].faction].hooks.clog_card.clone() {
                let mut left = e.purge_clog;
                let pl = &mut self.players[p];
                for pile in [&mut pl.hand, &mut pl.discard] {
                    while left > 0 {
                        let Some(i) = pile.iter().position(|c| c.config_id == clog) else { break };
                        let c = pile.remove(i);
                        pl.destroyed.push(c);
                        left -= 1;
                    }
                }
                summary.push(format!("purged {} pamphlet(s)", e.purge_clog - left));
            }
        }
        if e.draw > 0 {
            let n = self.draw_cards(p, e.draw);
            summary.push(format!("drew {n}"));
        }
        if let Some((tier, count)) = e.boosters {
            let pool = assets.booster_pool(tier);
            if !pool.is_empty() {
                let mut rng = self.rng();
                for _ in 0..count {
                    let id = pool[rng.gen_range(0..pool.len())].clone();
                    let uid = self.ids.uid();
                    self.players[p].hand.push(CardInstance { uid, config_id: id });
                }
                summary.push(format!("opened {count} tier-{tier} booster card(s)"));
            }
        }

        // Played card goes to discard, or is destroyed if one-shot.
        if e.self_destruct {
            self.players[p].destroyed.push(card);
        } else {
            self.players[p].discard.push(card);
        }

        // Cat Republic: the population hates war.
        let bought_unit = a.market.as_ref().is_some_and(|m| m.kind == CardKind::Unit);
        let hooks = assets.factions[&self.players[p].faction].hooks.clone();
        if (e.is_military() || bought_unit) && hooks.military_clog > 0 {
            if let Some(clog) = hooks.clog_card {
                for _ in 0..hooks.military_clog {
                    let uid = self.ids.uid();
                    self.players[p].discard.push(CardInstance { uid, config_id: clog.clone() });
                }
                let clog_title = assets.card(&clog).map(|c| c.required.title.clone()).unwrap_or(clog);
                self.notify(
                    Some(p),
                    NotificationKind::Warning,
                    format!("The people protest the war: {}× {clog_title} added to your discard pile", hooks.military_clog),
                );
            }
        }

        let detail = if summary.is_empty() { String::new() } else { format!(" ({})", summary.join(", ")) };
        self.notify(None, NotificationKind::Info, format!("{name} played {title}{detail}"));
    }

    fn move_army(&mut self, army_id: u64, dest: HexCoord) {
        let Some(from) = self.find_army_tile(army_id) else { return };
        let tile = self.tile_mut(from).unwrap();
        let Some(i) = tile.armies.iter().position(|a| a.id == army_id) else { return };
        let mut army = tile.armies.remove(i);
        army.entry_order = self.ids.entry();
        let owner = army.owner;
        self.tile_mut(dest).unwrap().armies.push(army);
        if let Some(t) = self.tile(dest) {
            if let (Some(o), Side::Player(p)) = (t.owner(), owner) {
                if o != p {
                    self.notify(Some(o), NotificationKind::Warning, format!("Enemy units on your territory at {dest}!"));
                }
            }
        }
    }

    fn integrate_tile(&mut self, p: usize, coord: HexCoord) {
        let tile = self.tile_mut(coord).unwrap();
        let previous = tile.owner();
        tile.state = TileState::Integrated(p);
        for b in &mut tile.buildings {
            b.owner = p;
        }
        if let Some(prev) = previous {
            if prev != p {
                self.notify(Some(prev), NotificationKind::Warning, format!("You lost {coord} to {}", self.players[p].name));
            }
        }
    }

    fn place_building(&mut self, p: usize, config_id: &str, coord: HexCoord) {
        let order = self.ids.built();
        if let Some(t) = self.tile_mut(coord) {
            t.buildings.push(BuildingInstance { config_id: config_id.into(), owner: p, built_order: order, active: true });
        }
    }

    // ------------------------------------------------------------- exploration

    fn reveal_tile(&mut self, p: usize, coord: HexCoord, assets: &AssetPack) {
        let tile = self.tile_mut(coord).unwrap();
        tile.state = TileState::Revealed;
        let title = assets.tiles.get(&tile.config_id).map(|t| t.required.title.clone()).unwrap_or_default();
        let ring = crate::map_gen::normalized_ring(coord.ring(), self.settings.map_radius);
        let events: Vec<(&String, i32)> = assets
            .events
            .iter()
            .filter(|(_, ev)| ev.required.ring_contains(ring))
            .map(|(id, ev)| (id, ev.required.weight.max(1)))
            .collect();
        let name = self.players[p].name.clone();
        self.notify(None, NotificationKind::Info, format!("{name} explored {coord}: {title}"));
        let total: i32 = events.iter().map(|(_, w)| *w).sum();
        if total <= 0 {
            return;
        }
        let mut roll = self.rng().gen_range(0..total);
        let mut chosen = events[0].0.clone();
        for (id, w) in &events {
            if roll < *w {
                chosen = (*id).clone();
                break;
            }
            roll -= w;
        }
        self.players[p].pending_event = Some(PendingEvent { event_id: chosen, tile: coord });
    }

    /// Resolve the explorer's pending event with option `idx`.
    pub fn choose_event_option(&mut self, p: usize, idx: usize, assets: &AssetPack) -> Result<(), String> {
        let pending = self.players.get(p).and_then(|pl| pl.pending_event.clone()).ok_or("no event to resolve")?;
        let ev = assets.events.get(&pending.event_id).ok_or("unknown event")?.clone();
        let opt = ev.options.get(idx).ok_or("no such option")?.clone();
        if !self.players[p].resources.can_pay(&opt.cost) {
            return Err(format!("you cannot afford “{}” ({})", opt.label, opt.cost.describe()));
        }
        self.players[p].resources.pay(&opt.cost);
        self.players[p].resources.add_all(&opt.reward);
        let coord = pending.tile;
        if opt.clear_neutrals {
            if let Some(t) = self.tile_mut(coord) {
                t.armies.retain(|a| a.owner != Side::Neutral);
            }
        }
        for (stack, count) in &opt.spawn_neutrals {
            if let Some(army) = neutral_army(assets, stack, *count, &mut self.ids) {
                self.tile_mut(coord).unwrap().armies.push(army);
            }
        }
        for c in &opt.cards {
            let uid = self.ids.uid();
            self.players[p].discard.push(CardInstance { uid, config_id: c.clone() });
        }
        if !opt.recruit.is_empty() {
            let nearest = targeting::own_armies(&self.tiles, p).into_iter().min_by_key(|(_, c)| c.distance(coord));
            if let Some((army_id, _)) = nearest {
                let units = crate::map_gen::expand_unit_map(assets, &opt.recruit);
                if let Some(army) = self.army_mut(army_id) {
                    army.units.extend(units);
                }
            }
        }
        if opt.integrate {
            let free = self.tile(coord).is_some_and(|t| !t.has_hostile_to(Side::Player(p)));
            let integrable = self
                .tile(coord)
                .and_then(|t| assets.tiles.get(&t.config_id))
                .is_none_or(|c| c.required.integrable);
            if free && integrable {
                self.integrate_tile(p, coord);
            }
        }
        if opt.draw > 0 {
            self.draw_cards(p, opt.draw);
        }
        self.players[p].pending_event = None;
        let name = self.players[p].name.clone();
        self.notify(None, NotificationKind::Info, format!("{name} — {}: {}", ev.required.title, opt.label));
        self.try_resolve_turn(assets);
        Ok(())
    }

    // --------------------------------------------------------------- round end

    fn end_board_round(&mut self, assets: &AssetPack) {
        for pl in &mut self.players {
            let hand = std::mem::take(&mut pl.hand);
            pl.discard.extend(hand);
            pl.combats_this_round = 0;
        }
        self.spawn_coalition(assets);
        self.notify(None, NotificationKind::Info, format!("Round {} ends — to battle!", self.round));
        self.begin_combat(assets);
    }

    fn spawn_coalition(&mut self, assets: &AssetPack) {
        let center = HexCoord::CENTER;
        let contested = self
            .tile(center)
            .is_some_and(|t| t.armies.iter().any(|a| a.owner.is_player() && a.is_alive()));
        if assets.rules.coalition.only_when_contested && !contested {
            return;
        }
        let Some(cfg) = assets.neutral_armies.get(&assets.rules.coalition.army) else { return };
        let mut units = crate::map_gen::expand_unit_map(assets, &cfg.units);
        for _ in 0..self.round {
            units.extend(crate::map_gen::expand_unit_map(assets, &cfg.scaling.per_round));
        }
        for _ in 0..self.round / 2 {
            units.extend(crate::map_gen::expand_unit_map(assets, &cfg.scaling.per_two_rounds));
        }
        if units.is_empty() {
            return;
        }
        let mut army = Army {
            id: self.ids.army(),
            owner: Side::Neutral,
            index: self.ids.neutral_index(),
            units,
            supply_stock: 0,
            entry_order: self.ids.entry(),
            title: if cfg.required.title.is_empty() { "Coalition".into() } else { cfg.required.title.clone() },
        };
        let cost = crate::map_gen::army_supply_cost(&army, assets);
        army.supply_stock = (cost * assets.rules.neutrals.stock_rounds).max(assets.rules.neutrals.min_production * 2);
        let size = army.units.len();
        self.tile_mut(center).unwrap().armies.push(army);
        self.notify(None, NotificationKind::Warning, format!("The Coalition marches on the Heartwood with {size} units!"));
    }

    /// After all combats: win check, income, supply, healing, market refresh and
    /// the next round's draw (spec 9.1 steps 5–6).
    pub fn finish_round(&mut self, assets: &AssetPack) {
        self.combat = None;
        // Win check.
        let center = self.tile(HexCoord::CENTER).cloned();
        if let Some(center) = center {
            for p in 0..self.players.len() {
                if center.armies.iter().any(|a| a.owner == Side::Player(p) && a.is_alive()) {
                    self.players[p].win_points += 1;
                    let (name, pts) = (self.players[p].name.clone(), self.players[p].win_points);
                    self.notify(
                        None,
                        NotificationKind::Success,
                        format!("{name} holds the Heartwood! ({pts}/{})", self.settings.win_points),
                    );
                }
            }
        }
        if let Some(w) = self
            .players
            .iter()
            .filter(|p| p.win_points >= self.settings.win_points)
            .max_by_key(|p| p.win_points)
            .map(|p| p.id)
        {
            self.winner = Some(w);
            self.phase = Phase::Finished;
            let name = self.players[w].name.clone();
            self.notify(None, NotificationKind::Success, format!("{name} is crowned Rex Silvae, King of the Forest!"));
            return;
        }

        // Income & upkeep.
        let reports: Vec<_> = (0..self.players.len()).map(|p| self.income_report(p, assets)).collect();
        for (p, report) in reports.iter().enumerate() {
            for (key, tile) in self.tiles.iter_mut() {
                if tile.owner() != Some(p) {
                    continue;
                }
                for (i, b) in tile.buildings.iter_mut().enumerate() {
                    let now_active = !report.inactive.contains(&(key.clone(), i));
                    b.active = now_active;
                }
            }
            if !report.inactive.is_empty() {
                self.notify(
                    Some(p),
                    NotificationKind::Warning,
                    format!("{} building(s) shut down: upkeep unaffordable", report.inactive.len()),
                );
            }
            let pl = &mut self.players[p];
            for m in Material::ALL {
                if m == Material::Ap {
                    continue;
                }
                let v = pl.resources.get(m) + report.income.get(m);
                *pl.resources.get_mut(m) = v.max(0);
            }
            pl.resources.ap = report.income.ap.max(0); // unused AP is wasted
            let food = assets.factions[&pl.faction].hooks.combat_food * pl.combats_this_round;
            if food > 0 {
                pl.resources.food += food;
                let n = pl.combats_this_round;
                self.notify(Some(p), NotificationKind::Success, format!("The fallen feed the mycelium: +{food} Food from {n} combat(s)"));
            }
        }

        // Supply refill & healing on own integrated land.
        for tile in self.tiles.values_mut() {
            let owner = tile.owner();
            for army in &mut tile.armies {
                let Side::Player(p) = army.owner else { continue };
                if owner != Some(p) {
                    continue;
                }
                let prod = reports[p].supply_production;
                if army.supply_stock < prod * 2 {
                    army.supply_stock = (army.supply_stock + prod).min(prod * 2);
                }
                for u in &mut army.units {
                    if let Some(c) = assets.unit(&u.config_id) {
                        u.hp = c.stats.hp;
                    }
                }
            }
        }

        // Market: discard hands, reshuffle discards into decks, deal fresh hands.
        for kind in CardKind::ALL {
            let key = kind.as_str().to_string();
            let hand = std::mem::take(self.market.hands.get_mut(&key).unwrap());
            let discards = std::mem::take(self.market.discards.get_mut(&key).unwrap());
            let deck = self.market.decks.get_mut(&key).unwrap();
            deck.extend(hand);
            deck.extend(discards);
            let mut pile = std::mem::take(deck);
            let mut rng = self.rng();
            shuffle(&mut pile, &mut rng);
            self.market.decks.insert(key, pile);
        }
        self.refill_market(assets);

        // Next round.
        self.round += 1;
        self.turn = 1;
        self.phase = Phase::Turn;
        for p in 0..self.players.len() {
            self.players[p].passed = false;
            self.players[p].submitted = None;
            let draw = reports[p].draw;
            self.draw_cards(p, draw);
        }
        self.notify(None, NotificationKind::Info, format!("Round {} begins", self.round));
    }
}
