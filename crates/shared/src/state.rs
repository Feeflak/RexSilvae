use std::collections::BTreeMap;

use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::assets::{AssetPack, AssetsResult, MarketCard};
use crate::combat::{BattleRecord, CombatState, CombatView};
use crate::map_gen::generate_map;
use crate::types::{
    CardInstance, Hero, HexCoord, ItemInstance, Notification, NotificationKind, Phase, Resources, Side, Tile,
};

pub const PLAYER_COLORS: [&str; 6] = ["#e74c3c", "#3498db", "#f1c40f", "#9b59b6", "#1abc9c", "#e67e22"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub animation_speed: f32,
    pub map_radius: i32,
    pub win_points: u32,
}

impl Settings {
    pub fn from_rules(assets: &AssetPack) -> Self {
        let r = &assets.rules.settings;
        Self {
            animation_speed: 1.0,
            map_radius: r.map_radius,
            win_points: r.win_points,
        }
    }
}

/// Monotonic id allocators, persisted with the state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Counters {
    pub next_uid: u64,
    pub next_hero: u64,
    pub next_entry: u64,
    pub next_notification: u64,
    pub next_neutral_index: u32,
}

impl Default for Counters {
    fn default() -> Self {
        Self { next_uid: 1, next_hero: 1, next_entry: 1, next_notification: 1, next_neutral_index: 1 }
    }
}

impl Counters {
    pub fn uid(&mut self) -> u64 {
        let v = self.next_uid;
        self.next_uid += 1;
        v
    }
    pub fn hero(&mut self) -> u64 {
        let v = self.next_hero;
        self.next_hero += 1;
        v
    }
    pub fn entry(&mut self) -> u64 {
        let v = self.next_entry;
        self.next_entry += 1;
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
    /// Class of the first hero, and of its replacement if all heroes die.
    pub class: String,
    pub color: String,
    pub resources: Resources,
    pub deck: Vec<CardInstance>,
    pub hand: Vec<CardInstance>,
    pub discard: Vec<CardInstance>,
    pub reserved: Vec<CardInstance>,
    pub destroyed: Vec<CardInstance>,
    /// Items no hero is carrying.
    #[serde(default)]
    pub stash: Vec<ItemInstance>,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitted: Option<TurnAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_event: Option<PendingEvent>,
    pub win_points: u32,
    pub next_hero_index: u32,
    #[serde(default)]
    pub combats_this_round: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketPick {
    pub index: usize,
    /// Card at that slot when chosen (detects a stale pick).
    pub card: MarketCard,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayAction {
    pub card_uid: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<u64>,
    /// Item to repair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u64>,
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

/// The market: one deck of action cards, items and heroes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketState {
    #[serde(default)]
    pub deck: Vec<MarketCard>,
    #[serde(default)]
    pub hand: Vec<MarketCard>,
    #[serde(default)]
    pub discard: Vec<MarketCard>,
}

/// What a player would receive if the round ended now (spec 3.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomeReport {
    /// AP from the palace (replaces what is left), and what heroes would gather
    /// from tiles they hold alone.
    pub income: Resources,
    pub draw: i32,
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
    /// Market slots bought while the current turn resolves.
    #[serde(skip)]
    pub(crate) sold: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub combat: Option<CombatState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub battle_report: Vec<BattleRecord>,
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
        classes: Vec<String>,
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
            sold: vec![],
            combat: None,
            battle_report: Vec::new(),
            notifications: Vec::new(),
            log: Vec::new(),
            winner: None,
            last_neutral_controller: None,
        };

        let mut rng = state.rng();
        state.tiles = generate_map(assets, state.settings.map_radius, &factions, &classes, &mut rng, &mut state.ids);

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
                class: classes[i].clone(),
                color,
                resources: cfg.start.clone(),
                deck,
                hand: vec![],
                discard: vec![],
                reserved: vec![],
                destroyed: vec![],
                stash: vec![],
                passed: false,
                submitted: None,
                pending_event: None,
                win_points: 0,
                next_hero_index: 2,
                combats_this_round: 0,
            });
        }

        state.market.deck = assets.market_pool();
        shuffle(&mut state.market.deck, &mut rng);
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

    pub fn find_hero_tile(&self, hero: u64) -> Option<HexCoord> {
        self.tiles.values().find(|t| t.heroes.iter().any(|h| h.id == hero)).map(|t| t.coord)
    }

    pub fn hero(&self, id: u64) -> Option<&Hero> {
        self.tiles.values().find_map(|t| t.heroes.iter().find(|h| h.id == id))
    }

    pub fn hero_mut(&mut self, id: u64) -> Option<&mut Hero> {
        self.tiles.values_mut().find_map(|t| t.heroes.iter_mut().find(|h| h.id == id))
    }

    pub fn reserve_slots(&self, p: usize, assets: &AssetPack) -> usize {
        assets.factions[&self.players[p].faction]
            .settings
            .reserve_slots
            .unwrap_or(assets.rules.settings.reserve_slots)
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

    /// Top the market's hand back up from its deck, reshuffling the discard pile
    /// when the deck runs out.
    pub fn refill_market(&mut self, assets: &AssetPack) {
        while self.market.hand.len() < assets.rules.market.hand {
            if self.market.deck.is_empty() {
                let mut pile = std::mem::take(&mut self.market.discard);
                if pile.is_empty() {
                    break;
                }
                let mut rng = self.rng();
                shuffle(&mut pile, &mut rng);
                self.market.deck = pile;
            }
            self.market.hand.extend(self.market.deck.pop());
        }
    }

    /// Faction bonus for gathering a tile.
    pub fn gather_bonus(&self, p: usize, tile: &Tile, assets: &AssetPack) -> Resources {
        let hooks = &assets.factions[&self.players[p].faction].hooks;
        let node = &hooks.gather_bonus_node;
        let applies = node.is_empty() || tile.nodes.iter().any(|n| assets.nodes.get(n).is_some_and(|c| c.required.kind == *node));
        if applies { hooks.gather_bonus.clone() } else { Resources::default() }
    }

    pub fn income_report(&self, p: usize, assets: &AssetPack) -> IncomeReport {
        let faction = &assets.factions[&self.players[p].faction];
        let mut income = faction.palace.production.clone();
        for tile in self.tiles.values().filter(|t| t.sides() == [Side::Player(p)] && t.heroes.iter().any(|h| !h.retreated)) {
            income.add_all(&tile.stock);
            income.add_all(&assets.production(&tile.nodes));
            income.add_all(&self.gather_bonus(p, tile, assets));
        }
        IncomeReport { income, draw: faction.settings.draw_per_round.max(0) }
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
    pub market: MarketView,
    pub me: PrivateView,
    pub combat: Option<CombatView>,
    /// How the latest round's battles ended for everyone in them.
    pub battle_report: Vec<BattleRecord>,
    pub notifications: Vec<Notification>,
    pub log: Vec<String>,
    pub winner: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketView {
    pub deck_count: usize,
    pub hand: Vec<MarketCard>,
    pub discard: Vec<MarketCard>,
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
    pub stash: Vec<ItemInstance>,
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
            tiles: self.tiles.clone(),
            market: MarketView {
                deck_count: self.market.deck.len(),
                hand: self.market.hand.clone(),
                discard: self.market.discard.clone(),
            },
            me: PrivateView {
                hand: me.hand.clone(),
                reserved: me.reserved.clone(),
                discard: me.discard.clone(),
                destroyed: me.destroyed.clone(),
                stash: me.stash.clone(),
                deck,
                submitted: me.submitted.clone(),
                pending_event: me.pending_event.clone(),
                income: self.income_report(player, assets),
                reserve_slots: self.reserve_slots(player, assets),
            },
            combat: self.combat.as_ref().and_then(|c| c.view_for(player)),
            battle_report: self.battle_report.clone(),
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
