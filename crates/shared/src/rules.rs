//! Board-round rules: simultaneous turns, card effects, exploration events,
//! round end, gathering (spec 3, 4, 5).

use std::collections::BTreeMap;

use rand::Rng;

use crate::assets::{AssetPack, CardPick, TileTarget};
use crate::map_gen::{new_hero, new_item, pick_weighted, spawn_neutrals, starting_hero};
use crate::state::{GameState, PendingEvent, PlayAction, TurnAction};
use crate::targeting;
use crate::types::{CardInstance, CardKind, HexCoord, Material, NotificationKind, Phase, Resources, Side};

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
        if let Some(spec) = &e.buy_from_market {
            let pick = a.market.as_ref().ok_or("choose a card in the market")?;
            if spec.kind.is_some_and(|k| k != pick.card.kind) {
                return Err(format!("{title} can only buy {} cards", spec.kind.unwrap().as_str()));
            }
            if self.market.hand.get(pick.index) != Some(&pick.card) {
                return Err("that market card is no longer available".into());
            }
            if pick.card.kind == CardKind::Hero {
                self.check_hero_room(p, 1, assets)?;
            }
            let price = assets.market_price(pick.card.kind, &pick.card.id).ok_or("unknown market card")?;
            cost.add_all(&price.discounted(&spec.discount));
        }
        if let Some(discount) = &e.repair_item {
            let uid = a.item.ok_or("choose an item to repair")?;
            let targets = targeting::repair_targets(&self.tiles, p, &player.stash, discount, assets);
            let (_, price) = targets.iter().find(|(i, _)| *i == uid).ok_or("choose one of your worn weapons, secondaries or armors")?;
            cost.add_all(price);
        }
        if !player.resources.can_pay(&cost) {
            return Err(format!("not enough resources — {title} needs {}", cost.describe()));
        }

        if needs.hero {
            let id = a.hero.ok_or("choose one of your heroes")?;
            let (tile, hero) = targeting::find_hero(&self.tiles, id).ok_or("that hero no longer exists")?;
            if hero.owner != Side::Player(p) {
                return Err("that is not your hero".into());
            }
            if e.gather && tile.has_hostile_to(Side::Player(p)) {
                return Err("nobody can gather while enemies stand on the tile".into());
            }
        }
        if let Some((_, count)) = &e.recruit {
            self.check_hero_room(p, *count as usize, assets)?;
        }

        if let Some(kind) = needs.tile {
            let coord = a.tile.ok_or("choose a tile")?;
            let reach = e.move_tiles.unwrap_or(1);
            if !targeting::tile_targets(&self.tiles, p, kind, a.hero, reach).contains(&coord) {
                return Err(match kind {
                    TileTarget::MoveDestination => format!("that tile is more than {reach} steps away"),
                    TileTarget::Ruin => "one of your heroes must stand on an unexplored ruin".into(),
                    TileTarget::HeroTile => "choose a tile where one of your heroes stands without enemies".into(),
                });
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

    fn check_hero_room(&self, p: usize, extra: usize, assets: &AssetPack) -> Result<(), String> {
        let max = assets.rules.settings.max_heroes;
        if targeting::own_heroes(&self.tiles, p).len() + extra > max {
            return Err(format!("you can lead at most {max} heroes"));
        }
        Ok(())
    }

    // ------------------------------------------------------------------- items

    /// Equip an item from the stash or from another hero, or put it in the
    /// stash (`hero` = `None`). What it replaces goes to the stash.
    pub fn move_item(&mut self, p: usize, uid: u64, hero: Option<u64>, assets: &AssetPack) -> Result<(), String> {
        if self.phase != Phase::Turn {
            return Err("items can only be exchanged during the board round".into());
        }
        let owner = Side::Player(p);
        let held_by = self.tiles.values().flat_map(|t| &t.heroes).find(|h| h.owner == owner && h.item(uid).is_some()).map(|h| h.id);
        let id = match held_by {
            Some(h) => self.hero(h).and_then(|h| h.item(uid)).map(|i| i.config_id.clone()),
            None => self.players[p].stash.iter().find(|i| i.uid == uid).map(|i| i.config_id.clone()),
        }
        .ok_or("that is not your item")?;
        let cfg = assets.item(&id).ok_or("unknown item")?;
        if let Some(h) = hero {
            let target = self.hero(h).filter(|h| h.owner == owner).ok_or("that is not your hero")?;
            if !cfg.fits_class(&target.config_id) {
                return Err(format!("{} cannot use the {}", assets.hero_title(&target.config_id), cfg.required.title));
            }
            if held_by == hero {
                return Err("that hero already carries it".into());
            }
        }

        let item = match held_by {
            Some(h) => {
                let items = &mut self.hero_mut(h).unwrap().items;
                items.remove(items.iter().position(|i| i.uid == uid).unwrap())
            }
            None => {
                let stash = &mut self.players[p].stash;
                stash.remove(stash.iter().position(|i| i.uid == uid).unwrap())
            }
        };
        match hero {
            None => self.players[p].stash.push(item),
            Some(h) => {
                let slot = cfg.required.slot;
                let worn = &mut self.hero_mut(h).unwrap().items;
                let same: Vec<usize> =
                    (0..worn.len()).filter(|i| assets.item(&worn[*i].config_id).is_some_and(|c| c.required.slot == slot)).collect();
                let displaced = (same.len() >= slot.capacity()).then(|| worn.remove(same[0]));
                worn.push(item);
                self.players[p].stash.extend(displaced);
            }
        }
        for h in held_by.into_iter().chain(hero) {
            let max = crate::combat::stats(self.hero(h).unwrap(), assets).hp;
            let h = self.hero_mut(h).unwrap();
            h.hp = h.hp.min(max);
        }
        Ok(())
    }

    // ----------------------------------------------------------------- resolve

    fn resolve_turn(&mut self, assets: &AssetPack) {
        let n = self.players.len();
        let start = (self.turn as usize).wrapping_sub(1) % n.max(1);
        let order: Vec<usize> = (0..n).map(|i| (start + i) % n).filter(|p| self.players[*p].submitted.is_some()).collect();

        // Market contention: same slot bought by several players → dice-off.
        let mut contenders: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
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
                        contenders.entry(m.index).or_default().push(p);
                    }
                }
            }
        }
        let mut losers: Vec<usize> = Vec::new();
        for (idx, mut players) in contenders {
            if players.len() < 2 {
                continue;
            }
            let Some(card) = self.market.hand.get(idx).cloned() else { continue };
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
            let title = assets.card_title(card.kind, &card.id).to_string();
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
        let mut sold = std::mem::take(&mut self.sold);
        sold.sort();
        for i in sold.into_iter().rev() {
            self.market.hand.remove(i);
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
        if !e.gain_per_hero.is_empty() {
            let n = targeting::own_heroes(&self.tiles, p).len() as i32;
            self.players[p].resources.add_all(&e.gain_per_hero.scaled(n));
            summary.push(format!("{n} heroes counted"));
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

        // Market purchase. Indices of cards others picked must stay valid this
        // turn, so the slot is emptied after everyone has acted.
        if let (Some(spec), Some(pick)) = (&e.buy_from_market, &a.market) {
            let card = pick.card.clone();
            let price = assets.market_price(card.kind, &card.id).unwrap_or_default().discounted(&spec.discount);
            self.players[p].resources.pay(&price);
            self.sold.push(pick.index);
            summary.push(format!("bought {}", assets.card_title(card.kind, &card.id)));
            match card.kind {
                CardKind::Action => {
                    let uid = self.ids.uid();
                    self.players[p].discard.push(CardInstance { uid, config_id: card.id });
                }
                CardKind::Item => {
                    let item = new_item(assets, &card.id, &mut self.ids);
                    self.players[p].stash.push(item);
                    self.market.discard.push(card);
                }
                CardKind::Hero => {
                    let home = self.tiles.values().find(|t| t.palace_of == Some(p)).map(|t| t.coord).unwrap_or(HexCoord::CENTER);
                    self.add_hero(p, &card.id, home, assets);
                    self.market.discard.push(card);
                    self.clog_deck(p, 1, "hiring a hero", assets);
                }
            }
        }

        // Board effects.
        if let (Some(_), Some(hero), Some(dest)) = (e.move_tiles, a.hero, a.tile) {
            self.relocate_hero(hero, dest);
            summary.push(format!("moved to {dest}"));
        }
        if let (true, Some(coord)) = (e.explore, a.tile) {
            self.explore_ruin(p, coord, assets);
        }
        if let (Some(node), Some(coord)) = (&e.add_node, a.tile) {
            self.tile_mut(coord).unwrap().nodes.push(node.clone());
            let node = assets.nodes.get(node).map(|n| n.required.title.as_str()).unwrap_or(node);
            summary.push(format!("{node} at {coord}"));
        }
        if let Some(hero) = a.hero {
            let coord = self.find_hero_tile(hero);
            if let (Some((id, count)), Some(coord)) = (&e.recruit, coord) {
                for _ in 0..*count {
                    self.add_hero(p, id, coord, assets);
                }
                summary.push(format!("{count}× {} joined", assets.hero_title(id)));
            }
            if let (true, Some(coord)) = (e.gather, coord) {
                let got = self.gather_tile(p, coord, assets);
                summary.push(format!("gathered {}", got.describe()));
            }
            if let Some(h) = self.hero(hero) {
                let max = crate::combat::stats(h, assets).hp;
                let h = self.hero_mut(hero).unwrap();
                h.hp = (h.hp + e.heal_hero.max(0)).min(max);
            }
        }
        if e.heal_all > 0 {
            for h in self.tiles.values_mut().flat_map(|t| &mut t.heroes).filter(|h| h.owner == Side::Player(p)) {
                h.hp = (h.hp + e.heal_all).min(crate::combat::stats(h, assets).hp);
            }
        }
        if let (Some(discount), Some(uid)) = (&e.repair_item, a.item) {
            let price = targeting::repair_targets(&self.tiles, p, &self.players[p].stash, discount, assets).into_iter().find(|(i, _)| *i == uid);
            if let Some((_, price)) = price {
                self.players[p].resources.pay(&price);
                let carried = self.tiles.values_mut().flat_map(|t| &mut t.heroes).flat_map(|h| &mut h.items);
                if let Some(item) = carried.chain(&mut self.players[p].stash).find(|i| i.uid == uid) {
                    if let Some(c) = assets.item(&item.config_id) {
                        item.uses = c.required.uses;
                        summary.push(format!("{} is as good as new", c.required.title));
                    }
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

        let detail = if summary.is_empty() { String::new() } else { format!(" ({})", summary.join(", ")) };
        self.notify(None, NotificationKind::Info, format!("{name} played {title}{detail}"));
    }

    /// A new hero without items joins player `p`.
    fn add_hero(&mut self, p: usize, id: &str, at: HexCoord, assets: &AssetPack) {
        let index = self.players[p].next_hero_index;
        self.players[p].next_hero_index += 1;
        let hero = new_hero(assets, id, Side::Player(p), index, &mut self.ids);
        if let Some(t) = self.tile_mut(at) {
            t.heroes.push(hero);
        }
    }

    /// Cat Republic: the population hates war.
    fn clog_deck(&mut self, p: usize, times: i32, why: &str, assets: &AssetPack) {
        let hooks = &assets.factions[&self.players[p].faction].hooks;
        let (Some(clog), n) = (hooks.clog_card.clone(), hooks.military_clog * times) else { return };
        if n <= 0 {
            return;
        }
        for _ in 0..n {
            let uid = self.ids.uid();
            self.players[p].discard.push(CardInstance { uid, config_id: clog.clone() });
        }
        let title = assets.card_title(CardKind::Action, &clog);
        self.notify(Some(p), NotificationKind::Warning, format!("The people protest {why}: {n}× {title} added to your discard pile"));
    }

    /// Take everything lying on a tile.
    fn gather_tile(&mut self, p: usize, coord: HexCoord, assets: &AssetPack) -> Resources {
        let Some(tile) = self.tile(coord) else { return Resources::default() };
        let bonus = self.gather_bonus(p, tile, assets);
        let tile = self.tile_mut(coord).unwrap();
        let mut got = std::mem::take(&mut tile.stock);
        let loot = std::mem::take(&mut tile.loot);
        got.add_all(&bonus);
        self.players[p].resources.add_all(&got);
        if !loot.is_empty() {
            let names: Vec<&str> = loot.iter().map(|i| assets.item_title(&i.config_id)).collect();
            self.notify(Some(p), NotificationKind::Success, format!("You found items: {}", names.join(", ")));
            self.players[p].stash.extend(loot);
        }
        got
    }

    // ------------------------------------------------------------- exploration

    /// Wake a ruin: guards and loot appear, the tile produces more from now on,
    /// and the explorer gets an event.
    fn explore_ruin(&mut self, p: usize, coord: HexCoord, assets: &AssetPack) {
        let Some(id) = self.tile(coord).and_then(|t| t.ruin.as_ref()).map(|r| r.config_id.clone()) else { return };
        let Some(cfg) = assets.ruins.get(&id) else { return };
        let guards = spawn_neutrals(assets, &cfg.guards, &mut self.ids);
        let mut rng = self.rng();
        let mut loot = Vec::new();
        for tier in &cfg.required.item_tiers {
            let pool: Vec<(&String, i32)> =
                assets.items.iter().filter(|(_, i)| i.required.market && i.required.tier == *tier).map(|(id, i)| (id, i.required.copies)).collect();
            if let Some(item) = pick_weighted(&pool, &mut rng) {
                loot.push(new_item(assets, &item, &mut self.ids));
            }
        }
        let level = cfg.required.level;
        let events: Vec<(&String, i32)> = assets
            .events
            .iter()
            .filter(|(_, ev)| ev.required.levels.is_empty() || ev.required.levels.contains(&level))
            .map(|(id, ev)| (id, ev.required.weight))
            .collect();
        let event = pick_weighted(&events, &mut rng);

        let tile = self.tile_mut(coord).unwrap();
        if let Some(r) = &mut tile.ruin {
            r.explored = true;
        }
        tile.heroes.extend(guards);
        tile.loot.extend(loot);
        tile.stock.add_all(&cfg.loot);
        tile.nodes.extend(crate::map_gen::expand(&cfg.nodes));
        self.players[p].pending_event = event.map(|event_id| PendingEvent { event_id, tile: coord });
        let msg = format!("{} explored {} at {coord} — its guards wake!", self.players[p].name, cfg.required.title);
        self.notify(None, NotificationKind::Warning, msg);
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
        if opt.clear_guards {
            if let Some(t) = self.tile_mut(coord) {
                t.heroes.retain(|h| h.owner != Side::Neutral);
            }
        }
        let extra = spawn_neutrals(assets, &opt.spawn_guards, &mut self.ids);
        self.tile_mut(coord).unwrap().heroes.extend(extra);
        for c in &opt.cards {
            let uid = self.ids.uid();
            self.players[p].discard.push(CardInstance { uid, config_id: c.clone() });
        }
        for i in &opt.items {
            let item = new_item(assets, i, &mut self.ids);
            self.players[p].stash.push(item);
        }
        for id in crate::map_gen::expand(&opt.recruit) {
            if self.check_hero_room(p, 1, assets).is_ok() {
                self.add_hero(p, &id, coord, assets);
            } else {
                self.notify(Some(p), NotificationKind::Warning, "You lead too many heroes, so nobody could join".into());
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
            .is_some_and(|t| t.heroes.iter().any(|h| h.owner.is_player()));
        if assets.rules.coalition.only_when_contested && !contested {
            return;
        }
        let Some(cfg) = assets.packs.get(&assets.rules.coalition.pack) else { return };
        let mut wave = cfg.heroes.clone();
        for (group, times) in [(&cfg.scaling.per_round, self.round as i32), (&cfg.scaling.per_two_rounds, self.round as i32 / 2)] {
            for (id, n) in group {
                *wave.entry(id.clone()).or_default() += n * times;
            }
        }
        let heroes = spawn_neutrals(assets, &wave, &mut self.ids);
        let size = heroes.len();
        self.tile_mut(center).unwrap().heroes.extend(heroes);
        self.notify(None, NotificationKind::Warning, format!("The Coalition marches on the Heartwood with {size} fighters!"));
    }

    /// After all combats: win check, production, gathering, healing, market
    /// refresh and the next round's draw (spec 4).
    pub fn finish_round(&mut self, assets: &AssetPack) {
        self.combat = None;
        // Win check.
        let center = self.tile(HexCoord::CENTER).cloned();
        if let Some(center) = center {
            for p in 0..self.players.len() {
                if center.heroes.iter().any(|h| h.owner == Side::Player(p)) {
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

        // Every tile produces, then whoever holds it alone takes what has piled up.
        for tile in self.tiles.values_mut() {
            let made = assets.production(&tile.nodes);
            tile.stock.add_all(&made);
        }
        for p in 0..self.players.len() {
            let held: Vec<HexCoord> = self
                .tiles
                .values()
                .filter(|t| t.sides() == [Side::Player(p)] && t.heroes.iter().any(|h| !h.retreated))
                .map(|t| t.coord)
                .collect();
            let mut total = Resources::default();
            for coord in held {
                total.add_all(&self.gather_tile(p, coord, assets));
            }
            if !total.is_empty() {
                self.notify(Some(p), NotificationKind::Success, format!("Your heroes gathered {}", total.describe()));
            }
            let faction = &assets.factions[&self.players[p].faction];
            // Unused AP is wasted; anything else a palace makes is stored.
            self.players[p].resources.ap = 0;
            self.players[p].resources.add_all(&faction.palace.production);
            let n = self.players[p].combats_this_round;
            let food = faction.hooks.combat_food * n;
            if food > 0 {
                self.players[p].resources.food += food;
                self.notify(Some(p), NotificationKind::Success, format!("The fallen feed the mycelium: +{food} Food from {n} battle(s)"));
            }
            self.clog_deck(p, n, "the war", assets);
        }

        // Heroes recover wherever they are.
        for tile in self.tiles.values_mut() {
            for h in &mut tile.heroes {
                let s = crate::combat::stats(h, assets);
                h.hp = (h.hp + s.regen.max(0)).min(s.hp);
                h.retreated = false;
            }
        }
        // Nobody is knocked out of the game: a new hero comes if all have fallen.
        for p in 0..self.players.len() {
            if !targeting::own_heroes(&self.tiles, p).is_empty() {
                continue;
            }
            let index = self.players[p].next_hero_index;
            self.players[p].next_hero_index += 1;
            let hero = starting_hero(assets, &self.players[p].class, p, index, &mut self.ids);
            let title = assets.hero_title(&self.players[p].class).to_string();
            if let Some(home) = self.tiles.values_mut().find(|t| t.palace_of == Some(p)) {
                home.heroes.push(hero);
            }
            self.notify(Some(p), NotificationKind::Info, format!("A new {title} answers your call at home"));
        }

        // Unsold market cards are discarded and a fresh hand is dealt.
        let hand = std::mem::take(&mut self.market.hand);
        self.market.discard.extend(hand);
        self.refill_market(assets);

        // Next round.
        self.round += 1;
        self.turn = 1;
        self.phase = Phase::Turn;
        for p in 0..self.players.len() {
            self.players[p].passed = false;
            self.players[p].submitted = None;
            let draw = assets.factions[&self.players[p].faction].settings.draw_per_round;
            self.draw_cards(p, draw);
        }
        self.notify(None, NotificationKind::Info, format!("Round {} begins", self.round));
    }
}
