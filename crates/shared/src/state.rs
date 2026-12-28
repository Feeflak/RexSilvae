use std::collections::BTreeMap;

use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::assets::{AssetPack, AssetsResult};
use crate::combat::{CombatState, CombatView};
use crate::map_gen::generate_map;
use crate::types::{
    CardInstance, CardKind, HexCoord, Material, Notification, NotificationKind, Phase, Resources, Side, Tile,
    TileState,
};

pub const PLAYER_COLORS: [&str; 6] = ["#e74c3c", "#3498db", "#f1c40f", "#9b59b6", "#1abc9c", "#e67e22"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub animation_speed: f32,
    pub map_radius: i32,
    pub win_points: u32,
    pub max_combat_rounds: u32,
}

impl Settings {
    pub fn from_rules(assets: &AssetPack) -> Self {
        let r = &assets.rules.settings;
        Self {
            animation_speed: 1.0,
            map_radius: r.map_radius,
            win_points: r.win_points,
            max_combat_rounds: r.max_combat_rounds,
        }
    }
}

/// Monotonic id allocators, persisted with the state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Counters {
    pub next_uid: u64,
    pub next_army: u64,
    pub next_entry: u64,
    pub next_built: u64,
    pub next_notification: u64,
    pub next_neutral_index: u32,
}

impl Default for Counters {
    fn default() -> Self {
        Self { next_uid: 1, next_army: 1, next_entry: 1, next_built: 1, next_notification: 1, next_neutral_index: 1 }
    }
}

impl Counters {
    pub fn uid(&mut self) -> u64 {
        let v = self.next_uid;
        self.next_uid += 1;
        v
    }
    pub fn army(&mut self) -> u64 {
        let v = self.next_army;
        self.next_army += 1;
        v
    }
    pub fn entry(&mut self) -> u64 {
        let v = self.next_entry;
        self.next_entry += 1;
        v
    }
    pub fn built(&mut self) -> u64 {
        let v = self.next_built;
        self.next_built += 1;
        v
    }
    pub fn neutral_index(&mut self) -> u32 {
        let v = self.next_neutral_index;
        self.next_neutral_index += 1;
        v
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingEvent {
    pub event_id: String,
    pub tile: HexCoord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerState {
    pub id: usize,
    pub name: String,
    pub faction: String,
    pub color: String,
    pub resources: Resources,
    pub deck: Vec<CardInstance>,
    pub hand: Vec<CardInstance>,
    pub discard: Vec<CardInstance>,
    pub reserved: Vec<CardInstance>,
    pub destroyed: Vec<CardInstance>,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitted: Option<TurnAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_event: Option<PendingEvent>,
    pub win_points: u32,
    pub next_army_index: u32,
    #[serde(default)]
    pub combats_this_round: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketPick {
    pub kind: CardKind,
    pub index: usize,
    /// Card id at that slot when chosen (detects a stale pick).
    pub card_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayAction {
    pub card_uid: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub army: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile: Option<HexCoord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market: Option<MarketPick>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opponent: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnAction {
    Pass,
    Play(PlayAction),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketState {
    pub decks: BTreeMap<String, Vec<String>>,
    pub hands: BTreeMap<String, Vec<String>>,
    pub discards: BTreeMap<String, Vec<String>>,
}

impl MarketState {
    pub fn hand(&self, kind: CardKind) -> &[String] {
        self.hands.get(kind.as_str()).map(|v| v.as_slice()).unwrap_or(&[])
    }
}

/// Projected end-of-round income for one player (spec 3.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomeReport {
    /// Net material income including AP (AP replaces, other materials add).
    pub income: Resources,
    pub upkeep: Resources,
    pub supply_production: i32,
    pub draw: i32,
    /// (tile key, building index) of buildings that would be inactive.
    pub inactive: Vec<(String, usize)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameState {
    pub settings: Settings,
    pub base_seed: u64,
    pub rng_counter: u64,
    pub phase: Phase,
    pub round: u32,
    pub turn: u32,
    pub ids: Counters,
    pub players: Vec<PlayerState>,
    pub tiles: BTreeMap<String, Tile>,
    pub market: MarketState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub combat: Option<CombatState>,
    pub notifications: Vec<Notification>,
    pub log: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winner: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_neutral_controller: Option<usize>,
}

impl GameState {
    pub fn new(
        settings: Settings,
        player_names: Vec<String>,
        factions: Vec<String>,
        assets: &AssetPack,
        seed: u64,
    ) -> Self {
        assert_eq!(player_names.len(), factions.len());
        let mut state = Self {
            settings,
            base_seed: seed,
            rng_counter: 0,
            phase: Phase::Turn,
            round: 1,
            turn: 1,
            ids: Counters::default(),
            players: vec![],
            tiles: BTreeMap::new(),
            market: MarketState::default(),
            combat: None,
            notifications: Vec::new(),
            log: Vec::new(),
            winner: None,
            last_neutral_controller: None,
        };

        let mut rng = state.rng();
        state.tiles = generate_map(assets, state.settings.map_radius, &factions, &mut rng, &mut state.ids);

        let mut used_colors: Vec<String> = Vec::new();
        for (i, (name, faction_id)) in player_names.iter().zip(factions.iter()).enumerate() {
            let cfg = &assets.factions[faction_id];
            let mut deck = Vec::new();
            for (card, n) in &cfg.starting_deck.cards {
                for _ in 0..(*n).max(0) {
                    deck.push(CardInstance { uid: state.ids.uid(), config_id: card.clone() });
                }
            }
            shuffle(&mut deck, &mut rng);
            let color = if used_colors.contains(&cfg.required.accent) {
                PLAYER_COLORS.iter().find(|c| !used_colors.contains(&c.to_string())).unwrap_or(&PLAYER_COLORS[i % 6]).to_string()
            } else {
                cfg.required.accent.clone()
            };
            used_colors.push(color.clone());
            state.players.push(PlayerState {
                id: i,
                name: name.clone(),
                faction: faction_id.clone(),
                color,
                resources: cfg.start.clone(),
                deck,
                hand: vec![],
                discard: vec![],
                reserved: vec![],
                destroyed: vec![],
                passed: false,
                submitted: None,
                pending_event: None,
                win_points: 0,
                next_army_index: 2,
                combats_this_round: 0,
            });
        }

        for kind in CardKind::ALL {
            let mut pool = assets.market_pool(kind);
            shuffle(&mut pool, &mut rng);
            state.market.decks.insert(kind.as_str().into(), pool);
            state.market.hands.insert(kind.as_str().into(), vec![]);
            state.market.discards.insert(kind.as_str().into(), vec![]);
        }
        state.refill_market(assets);

        // First round: AP from income, draw the opening hand.
        for p in 0..state.players.len() {
            let report = state.income_report(p, assets);
            state.players[p].resources.ap = report.income.ap.max(0);
            state.draw_cards(p, report.draw);
        }
        state.notify(None, NotificationKind::Info, "The forest stirs — round 1 begins".into());
        state
    }

    /// Deterministic RNG seeded from `(base_seed, rng_counter)`; increments counter.
    pub fn rng(&mut self) -> ChaCha8Rng {
        let seed = self.base_seed ^ self.rng_counter.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.rng_counter += 1;
        ChaCha8Rng::seed_from_u64(seed)
    }

    pub fn tile(&self, coord: HexCoord) -> Option<&Tile> {
        self.tiles.get(&coord.key())
    }

    pub fn tile_mut(&mut self, coord: HexCoord) -> Option<&mut Tile> {
        self.tiles.get_mut(&coord.key())
    }

    pub fn notify(&mut self, to: Option<usize>, kind: NotificationKind, message: String) {
        let id = self.ids.next_notification;
        self.ids.next_notification += 1;
        let who = to.map(|p| format!("→P{} ", p + 1)).unwrap_or_default();
        self.log.push(format!("[R{} T{}] {who}{message}", self.round, self.turn));
        if self.log.len() > 400 {
            self.log.drain(0..100);
        }
        self.notifications.push(Notification { id, to, kind, message });
        if self.notifications.len() > 120 {
            self.notifications.drain(0..40);
        }
    }

    pub fn active_players(&self) -> Vec<usize> {
        self.players.iter().filter(|p| !p.passed).map(|p| p.id).collect()
    }

    pub fn find_army_tile(&self, army_id: u64) -> Option<HexCoord> {
        self.tiles.values().find(|t| t.armies.iter().any(|a| a.id == army_id)).map(|t| t.coord)
    }

    pub fn army(&self, army_id: u64) -> Option<&crate::types::Army> {
        self.tiles.values().find_map(|t| t.armies.iter().find(|a| a.id == army_id))
    }

    pub fn army_mut(&mut self, army_id: u64) -> Option<&mut crate::types::Army> {
        self.tiles.values_mut().find_map(|t| t.armies.iter_mut().find(|a| a.id == army_id))
    }

    pub fn reserve_slots(&self, p: usize, assets: &AssetPack) -> usize {
        assets.factions[&self.players[p].faction]
            .settings
            .reserve_slots
            .unwrap_or(assets.rules.settings.reserve_slots)
    }

    pub fn building_slots(&self, coord: HexCoord, assets: &AssetPack) -> usize {
        self.tile(coord)
            .and_then(|t| assets.tiles.get(&t.config_id))
            .and_then(|c| c.required.building_slots)
            .unwrap_or(assets.rules.settings.building_slots)
    }

    /// Draw `count` cards, reshuffling the discard pile into the deck when empty.
    pub fn draw_cards(&mut self, p: usize, count: i32) -> i32 {
        let mut drawn = 0;
        for _ in 0..count.max(0) {
            if self.players[p].deck.is_empty() {
                if self.players[p].discard.is_empty() {
                    break;
                }
                let mut rng = self.rng();
                let mut pile = std::mem::take(&mut self.players[p].discard);
                shuffle(&mut pile, &mut rng);
                self.players[p].deck = pile;
            }
            if let Some(card) = self.players[p].deck.pop() {
                self.players[p].hand.push(card);
                drawn += 1;
            }
        }
        drawn
    }

    /// Top each market section's hand back up to its size from its deck,
    /// reshuffling the section's discard pile when the deck runs out.
    pub fn refill_market(&mut self, assets: &AssetPack) {
        for kind in CardKind::ALL {
            let key = kind.as_str().to_string();
            let size = assets.rules.market.hand_size(kind);
            loop {
                if self.market.hands[&key].len() >= size {
                    break;
                }
                if self.market.decks[&key].is_empty() {
                    let mut pile = std::mem::take(self.market.discards.get_mut(&key).unwrap());
                    if pile.is_empty() {
                        break;
                    }
                    let mut rng = self.rng();
                    shuffle(&mut pile, &mut rng);
                    self.market.decks.insert(key.clone(), pile);
                }
                let card = self.market.decks.get_mut(&key).unwrap().pop().unwrap();
                self.market.hands.get_mut(&key).unwrap().push(card);
            }
        }
    }

    /// Income projection: palace + nodes + active buildings, with buildings
    /// deactivated oldest-first while any material would go negative (spec 3.2).
    pub fn income_report(&self, p: usize, assets: &AssetPack) -> IncomeReport {
        let faction = &assets.factions[&self.players[p].faction];
        let mut base = faction.palace.production.clone();
        let mut supply = faction.palace.supply.max(1);
        let mut draw = faction.settings.draw_per_round;

        // (tile key, idx, built_order, cfg)
        let mut buildings: Vec<(String, usize, u64, &crate::assets::BuildingConfig, Resources)> = Vec::new();
        for (key, tile) in &self.tiles {
            if tile.owner() != Some(p) {
                continue;
            }
            for node in &tile.nodes {
                if let Some(cfg) = assets.nodes.get(node) {
                    base.add_all(&cfg.production.materials);
                    supply += cfg.production.supply;
                }
            }
            for (i, b) in tile.buildings.iter().enumerate() {
                let Some(cfg) = assets.building(&b.config_id) else { continue };
                // Production including bonus from matching nodes on the same tile.
                let mut prod = cfg.production.materials.clone();
                if let Some(bonus) = &cfg.bonus {
                    let matching = tile
                        .nodes
                        .iter()
                        .filter(|n| assets.nodes.get(*n).is_some_and(|nc| nc.required.kind == bonus.node_kind))
                        .count() as i32;
                    prod.add_all(&bonus.per_node.scaled(matching));
                }
                buildings.push((key.clone(), i, b.built_order, cfg, prod));
            }
        }
        buildings.sort_by_key(|b| b.2);
        let mut active = vec![true; buildings.len()];
        let stored = &self.players[p].resources;
        loop {
            let mut net = base.clone();
            for (i, b) in buildings.iter().enumerate() {
                if active[i] {
                    net.add_all(&b.4);
                    net.sub_all(&b.3.upkeep);
                }
            }
            let negative: Vec<Material> = Material::ALL
                .into_iter()
                .filter(|m| {
                    if *m == Material::Ap {
                        net.ap < 0
                    } else {
                        stored.get(*m) + net.get(*m) < 0
                    }
                })
                .collect();
            if negative.is_empty() {
                break;
            }
            let victim = buildings
                .iter()
                .enumerate()
                .find(|(i, b)| active[*i] && negative.iter().any(|m| b.3.upkeep.get(*m) > 0))
                .map(|(i, _)| i);
            match victim {
                Some(i) => active[i] = false,
                None => break,
            }
        }
        let mut report = IncomeReport::default();
        let mut net = base;
        for (i, b) in buildings.iter().enumerate() {
            if active[i] {
                net.add_all(&b.4);
                net.sub_all(&b.3.upkeep);
                report.upkeep.add_all(&b.3.upkeep);
                supply += b.3.production.supply;
                draw += b.3.production.draw;
            } else {
                report.inactive.push((b.0.clone(), b.1));
            }
        }
        report.income = net;
        report.supply_production = supply.max(1);
        report.draw = draw.max(0);
        report
    }

    pub fn supply_production(&self, p: usize, assets: &AssetPack) -> i32 {
        self.income_report(p, assets).supply_production
    }

    // -------------------------------------------------------------- persistence

    /// Load a state file (TOML, or JSON for `.json` paths).
    pub fn load_file(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        if path.extension().is_some_and(|e| e == "json") {
            serde_json::from_str(&text).map_err(|e| e.to_string())
        } else {
            toml::from_str(&text).map_err(|e| e.to_string())
        }
    }

    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string_pretty(self).map_err(|e| e.to_string())
    }

    /// Atomic write (temp file + rename). The state file is the single source of
    /// truth (spec 2.2); TOML is used for human readability.
    pub fn save_file(&self, path: &std::path::Path) -> Result<(), String> {
        let dir = path.parent().unwrap_or(std::path::Path::new("."));
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let data = if path.extension().is_some_and(|e| e == "json") {
            serde_json::to_string_pretty(self).map_err(|e| e.to_string())?
        } else {
            self.to_toml()?
        };
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn shuffle<T>(slice: &mut [T], rng: &mut ChaCha8Rng) {
    use rand::Rng;
    for i in (1..slice.len()).rev() {
        let j = rng.gen_range(0..=i);
        slice.swap(i, j);
    }
}

// ---------------------------------------------------------------------------
// Filtered client view (spec 2.2 hidden information)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameView {
    pub for_player: usize,
    pub round: u32,
    pub turn: u32,
    pub phase: Phase,
    pub settings: Settings,
    pub players: Vec<PublicPlayer>,
    pub tiles: BTreeMap<String, Tile>,
    pub market: MarketState,
    pub me: PrivateView,
    pub combat: Option<CombatView>,
    pub notifications: Vec<Notification>,
    pub log: Vec<String>,
    pub winner: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PublicPlayer {
    pub id: usize,
    pub name: String,
    pub faction: String,
    pub color: String,
    pub resources: Resources,
    pub deck_count: usize,
    pub hand_count: usize,
    pub discard_count: usize,
    pub reserved_count: usize,
    pub passed: bool,
    pub submitted: bool,
    pub has_pending_event: bool,
    pub win_points: u32,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrivateView {
    pub hand: Vec<CardInstance>,
    pub reserved: Vec<CardInstance>,
    pub discard: Vec<CardInstance>,
    pub destroyed: Vec<CardInstance>,
    /// Deck contents sorted by id (draw order stays secret).
    pub deck: Vec<String>,
    pub submitted: Option<TurnAction>,
    pub pending_event: Option<PendingEvent>,
    pub income: IncomeReport,
    pub reserve_slots: usize,
}

impl GameState {
    pub fn view_for(&self, player: usize, assets: &AssetPack, connected: &[bool]) -> GameView {
        let me = &self.players[player];
        let tiles = self
            .tiles
            .iter()
            .map(|(k, t)| {
                if t.state == TileState::FaceDown {
                    // Contents of unexplored tiles are hidden from everyone.
                    (k.clone(), Tile {
                        coord: t.coord,
                        config_id: String::new(),
                        state: TileState::FaceDown,
                        nodes: vec![],
                        armies: vec![],
                        buildings: vec![],
                        palace_of: None,
                    })
                } else {
                    (k.clone(), t.clone())
                }
            })
            .collect();
        let mut deck: Vec<String> = me.deck.iter().map(|c| c.config_id.clone()).collect();
        deck.sort();
        GameView {
            for_player: player,
            round: self.round,
            turn: self.turn,
            phase: self.phase,
            settings: self.settings.clone(),
            players: self
                .players
                .iter()
                .map(|p| PublicPlayer {
                    id: p.id,
                    name: p.name.clone(),
                    faction: p.faction.clone(),
                    color: p.color.clone(),
                    resources: p.resources.clone(),
                    deck_count: p.deck.len(),
                    hand_count: p.hand.len(),
                    discard_count: p.discard.len(),
                    reserved_count: p.reserved.len(),
                    passed: p.passed,
                    submitted: p.submitted.is_some(),
                    has_pending_event: p.pending_event.is_some(),
                    win_points: p.win_points,
                    connected: connected.get(p.id).copied().unwrap_or(false),
                })
                .collect(),
            tiles,
            market: MarketState {
                decks: self.market.decks.iter().map(|(k, v)| (k.clone(), vec![String::new(); v.len()])).collect(),
                hands: self.market.hands.clone(),
                discards: self.market.discards.clone(),
            },
            me: PrivateView {
                hand: me.hand.clone(),
                reserved: me.reserved.clone(),
                discard: me.discard.clone(),
                destroyed: me.destroyed.clone(),
                deck,
                submitted: me.submitted.clone(),
                pending_event: me.pending_event.clone(),
                income: self.income_report(player, assets),
                reserve_slots: self.reserve_slots(player, assets),
            },
            combat: self.combat.as_ref().map(|c| c.view_for(player, self)),
            notifications: self
                .notifications
                .iter()
                .filter(|n| n.to.is_none() || n.to == Some(player))
                .cloned()
                .collect(),
            log: self.log.iter().rev().take(60).rev().cloned().collect(),
            winner: self.winner,
        }
    }

    /// The controller of a side in the current duel (neutral = chosen human).
    pub fn controller_of(&self, side: Side) -> Option<usize> {
        match side {
            Side::Player(p) => Some(p),
            Side::Neutral => self.combat.as_ref().and_then(|c| c.duel.as_ref()).and_then(|d| d.neutral_controller),
        }
    }
}

pub fn default_assets_path() -> std::path::PathBuf {
    std::env::var("REX_ASSETS").map(std::path::PathBuf::from).unwrap_or_else(|_| {
        let local = std::path::PathBuf::from("assets");
        if local.join("rules.toml").exists() {
            local
        } else {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
        }
    })
}

pub fn load_default_assets() -> AssetsResult<AssetPack> {
    AssetPack::load_from_dir(&default_assets_path())
}
