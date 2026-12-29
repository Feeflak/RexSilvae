//! Runtime asset loading. Every gameplay object (factions, tiles, nodes, dice,
//! cards, events, neutral stacks, global rules) is read from `/assets` so new
//! content never requires code changes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use toml::Value;

use crate::types::{CardKind, Material, Resources, UnitClass};

#[derive(Debug, Error)]
pub enum AssetError {
    #[error("asset I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid TOML at {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("asset validation failed in {path}: {problem}")]
    Invalid { path: String, problem: String },
}

pub type AssetsResult<T> = Result<T, AssetError>;

fn invalid(path: impl Into<String>, problem: impl Into<String>) -> AssetError {
    AssetError::Invalid { path: path.into(), problem: problem.into() }
}

// ---------------------------------------------------------------------------
// Pack
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AssetPack {
    pub rules: RulesConfig,
    pub factions: BTreeMap<String, FactionConfig>,
    pub tiles: BTreeMap<String, TileConfig>,
    pub nodes: BTreeMap<String, NodeConfig>,
    pub dice: BTreeMap<String, DiceConfig>,
    pub action_cards: BTreeMap<String, CardConfig>,
    pub unit_cards: BTreeMap<String, UnitConfig>,
    pub building_cards: BTreeMap<String, BuildingConfig>,
    pub events: BTreeMap<String, EventConfig>,
    pub neutral_armies: BTreeMap<String, NeutralArmyConfig>,
    /// Client presentation settings (assets/ui/config.toml).
    #[serde(default)]
    pub ui: crate::ui_config::UiConfig,
}

impl AssetPack {
    pub fn load_from_dir(root: &Path) -> AssetsResult<Self> {
        let mut pack = Self {
            rules: load_file_or_default(&root.join("rules.toml"))?,
            factions: load_folder(&root.join("factions"))?,
            tiles: load_folder(&root.join("tiles/tiles"))?,
            nodes: load_folder(&root.join("tiles/nodes"))?,
            dice: load_folder(&root.join("dice"))?,
            action_cards: load_folder(&root.join("action_cards/cards"))?,
            unit_cards: load_folder(&root.join("unit_cards/cards"))?,
            building_cards: load_folder(&root.join("building_cards/cards"))?,
            events: load_folder(&root.join("events"))?,
            neutral_armies: load_folder(&root.join("unit_cards/neutral_armies"))?,
            ui: load_file_or_default(&root.join("ui/config.toml"))?,
        };
        for card in pack.action_cards.values_mut() {
            card.parse();
        }
        pack.validate()?;
        Ok(pack)
    }

    /// Re-run card parsing (needed after deserializing a pack sent over the wire,
    /// since `parsed` is derived data).
    pub fn reparse(&mut self) {
        for card in self.action_cards.values_mut() {
            card.parse();
        }
    }

    pub fn validate(&self) -> AssetsResult<()> {
        if self.factions.is_empty() {
            return Err(invalid("assets/factions", "at least one faction is required"));
        }
        if !self.tiles.values().any(|t| t.required.center) {
            return Err(invalid("assets/tiles/tiles", "one tile must have `center = true`"));
        }
        for (id, f) in &self.factions {
            let path = format!("assets/factions/{id}/config.toml");
            if !self.tiles.contains_key(&f.required.start_tile) {
                return Err(invalid(path, format!("start_tile '{}' not found", f.required.start_tile)));
            }
            for card in f.starting_deck.cards.keys() {
                if !self.action_cards.contains_key(card) {
                    return Err(invalid(path, format!("starting card '{card}' not found")));
                }
            }
            for unit in f.starting_army.units.keys() {
                if !self.unit_cards.contains_key(unit) {
                    return Err(invalid(path, format!("starting unit '{unit}' not found")));
                }
            }
            if let Some(clog) = &f.hooks.clog_card {
                if !self.action_cards.contains_key(clog) {
                    return Err(invalid(path, format!("clog_card '{clog}' not found")));
                }
            }
        }
        for (id, c) in &self.action_cards {
            let discount = [&c.play, &c.effect]
                .into_iter()
                .filter_map(|t| t.get("buy_from_market")?.get("discount"));
            for d in discount {
                let ok = d.as_table().is_some_and(|t| {
                    t.iter().all(|(k, v)| Material::from_key(k).is_some() && v.as_integer().is_some_and(|n| n >= 0))
                });
                if !ok {
                    return Err(invalid(
                        format!("assets/action_cards/cards/{id}/config.toml"),
                        "discount must list materials, e.g. { wood = 2 }".to_string(),
                    ));
                }
            }
        }
        for (id, t) in &self.tiles {
            let path = format!("assets/tiles/tiles/{id}/config.toml");
            for node in t.nodes.keys() {
                if !self.nodes.contains_key(node) {
                    return Err(invalid(path, format!("node '{node}' not found")));
                }
            }
            for unit in t.neutrals.keys() {
                if !self.unit_cards.contains_key(unit) && !self.neutral_armies.contains_key(unit) {
                    return Err(invalid(path, format!("neutral unit/stack '{unit}' not found")));
                }
            }
        }
        for (id, u) in &self.unit_cards {
            for die in u.stats.melee_dice.keys().chain(u.stats.ranged_dice.keys()) {
                if !self.dice.contains_key(die) {
                    return Err(invalid(
                        format!("assets/unit_cards/cards/{id}/config.toml"),
                        format!("die '{die}' not found"),
                    ));
                }
            }
        }
        for (id, n) in &self.neutral_armies {
            let all = n.units.keys().chain(n.scaling.per_round.keys()).chain(n.scaling.per_two_rounds.keys());
            for unit in all {
                if !self.unit_cards.contains_key(unit) {
                    return Err(invalid(
                        format!("assets/unit_cards/neutral_armies/{id}/config.toml"),
                        format!("unit '{unit}' not found"),
                    ));
                }
            }
        }
        for (id, c) in &self.action_cards {
            let path = format!("assets/action_cards/cards/{id}/config.toml");
            let e = &c.parsed.effect;
            for u in e.recruit.iter().map(|(u, _)| u).chain(e.raise_army.iter()) {
                if !self.unit_cards.contains_key(u) {
                    return Err(invalid(path, format!("unit '{u}' not found")));
                }
            }
            if let Some(b) = &e.build {
                if !self.building_cards.contains_key(b) {
                    return Err(invalid(path, format!("building '{b}' not found")));
                }
            }
        }
        for (id, ev) in &self.events {
            let path = format!("assets/events/{id}/config.toml");
            if ev.options.len() < 2 {
                return Err(invalid(path, "events need at least two options"));
            }
            for o in &ev.options {
                for c in &o.cards {
                    if !self.action_cards.contains_key(c) {
                        return Err(invalid(path.clone(), format!("card '{c}' not found")));
                    }
                }
                for u in o.recruit.keys() {
                    if !self.unit_cards.contains_key(u) {
                        return Err(invalid(path.clone(), format!("unit '{u}' not found")));
                    }
                }
                for u in o.spawn_neutrals.keys() {
                    if !self.unit_cards.contains_key(u) && !self.neutral_armies.contains_key(u) {
                        return Err(invalid(path.clone(), format!("neutral '{u}' not found")));
                    }
                }
            }
        }
        if !self.neutral_armies.contains_key(&self.rules.coalition.army) {
            return Err(invalid("assets/rules.toml", format!("coalition army '{}' not found", self.rules.coalition.army)));
        }
        Ok(())
    }

    pub fn unit(&self, id: &str) -> Option<&UnitConfig> {
        self.unit_cards.get(id)
    }
    pub fn card(&self, id: &str) -> Option<&CardConfig> {
        self.action_cards.get(id)
    }
    pub fn building(&self, id: &str) -> Option<&BuildingConfig> {
        self.building_cards.get(id)
    }

    pub fn unit_class(&self, id: &str) -> UnitClass {
        self.unit(id).map(|u| u.required.class()).unwrap_or(UnitClass::Melee)
    }

    /// Title + tier + accent for any card kind (used by market / UI).
    pub fn card_face(&self, kind: CardKind, id: &str) -> Option<(&str, i32, &str)> {
        match kind {
            CardKind::Action => self.card(id).map(|c| (c.required.title.as_str(), c.required.tier, c.required.accent.as_str())),
            CardKind::Unit => self.unit(id).map(|c| (c.required.title.as_str(), c.required.tier, c.required.accent.as_str())),
            CardKind::Building => self.building(id).map(|c| (c.required.title.as_str(), c.required.tier, c.required.accent.as_str())),
        }
    }

    /// Market price of a card of any kind.
    pub fn market_price(&self, kind: CardKind, id: &str) -> Option<Resources> {
        match kind {
            CardKind::Action => self.card(id).map(|c| c.buy.abs()),
            CardKind::Unit => self.unit(id).map(|c| c.recruit.abs()),
            CardKind::Building => self.building(id).map(|c| c.cost()),
        }
    }

    /// All market-eligible ids of a kind, repeated by their `copies`.
    pub fn market_pool(&self, kind: CardKind) -> Vec<String> {
        let mut out = Vec::new();
        let mut push = |id: &String, market: bool, copies: i32| {
            if market {
                for _ in 0..copies.max(1) {
                    out.push(id.clone());
                }
            }
        };
        match kind {
            CardKind::Action => self.action_cards.iter().for_each(|(id, c)| push(id, c.required.market, c.required.copies)),
            CardKind::Unit => self.unit_cards.iter().for_each(|(id, c)| push(id, c.required.market, c.required.copies)),
            CardKind::Building => self.building_cards.iter().for_each(|(id, c)| push(id, c.required.market, c.required.copies)),
        }
        out
    }

    /// Market-eligible action cards of a tier (for booster effects).
    pub fn booster_pool(&self, tier: i32) -> Vec<String> {
        self.action_cards
            .iter()
            .filter(|(_, c)| c.required.tier == tier && c.required.market && !c.parsed.effect.unplayable)
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn center_tile(&self) -> Option<&String> {
        self.tiles.iter().find(|(_, t)| t.required.center).map(|(id, _)| id)
    }
}

fn load_file_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> AssetsResult<T> {
    if !path.exists() {
        return Ok(T::default());
    }
    let content = fs::read_to_string(path).map_err(|source| AssetError::Io { path: path.to_path_buf(), source })?;
    toml::from_str(&content).map_err(|source| AssetError::Parse { path: path.to_path_buf(), source })
}

fn load_folder<T: for<'de> Deserialize<'de>>(dir: &Path) -> AssetsResult<BTreeMap<String, T>> {
    let mut out = BTreeMap::new();
    if !dir.exists() {
        return Ok(out);
    }
    let entries = fs::read_dir(dir).map_err(|source| AssetError::Io { path: dir.to_path_buf(), source })?;
    for entry in entries {
        let entry = entry.map_err(|source| AssetError::Io { path: dir.to_path_buf(), source })?;
        let path = entry.path();
        let cfg = path.join("config.toml");
        if !path.is_dir() || !cfg.exists() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().to_string();
        let content = fs::read_to_string(&cfg).map_err(|source| AssetError::Io { path: cfg.clone(), source })?;
        let value: T = toml::from_str(&content).map_err(|source| AssetError::Parse { path: cfg.clone(), source })?;
        out.insert(id, value);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Global rules (assets/rules.toml)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulesConfig {
    #[serde(rename = "Settings")]
    pub settings: RuleSettings,
    #[serde(rename = "Market")]
    pub market: MarketRules,
    #[serde(rename = "Coalition")]
    pub coalition: CoalitionRules,
    #[serde(rename = "Supply")]
    pub supply: SupplyRules,
}

impl Default for RulesConfig {
    fn default() -> Self {
        Self {
            settings: RuleSettings::default(),
            market: MarketRules::default(),
            coalition: CoalitionRules::default(),
            supply: SupplyRules::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleSettings {
    pub map_radius: i32,
    pub win_points: u32,
    pub max_combat_rounds: u32,
    pub reserve_slots: usize,
    pub building_slots: usize,
}

impl Default for RuleSettings {
    fn default() -> Self {
        Self { map_radius: 3, win_points: 5, max_combat_rounds: 5, reserve_slots: 2, building_slots: 2 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketRules {
    pub action: usize,
    pub unit: usize,
    pub building: usize,
}

impl Default for MarketRules {
    fn default() -> Self {
        Self { action: 5, unit: 4, building: 3 }
    }
}

impl MarketRules {
    pub fn hand_size(&self, kind: CardKind) -> usize {
        match kind {
            CardKind::Action => self.action,
            CardKind::Unit => self.unit,
            CardKind::Building => self.building,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoalitionRules {
    /// Neutral army stack id used for the Coalition (with its [Scaling]).
    pub army: String,
    /// Only march on the center when some player holds it; otherwise the
    /// center's garrison is left alone (prevents an unbeatable snowball).
    pub only_when_contested: bool,
}

impl Default for CoalitionRules {
    fn default() -> Self {
        Self { army: "coalition".into(), only_when_contested: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SupplyRules {
    /// Most supply an army can store (the "MAX 20" printed on the army board).
    pub max_stock: i32,
}

impl Default for SupplyRules {
    fn default() -> Self {
        Self { max_stock: 20 }
    }
}

// ---------------------------------------------------------------------------
// Factions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FactionConfig {
    #[serde(rename = "Required")]
    pub required: FactionRequired,
    /// Palace production every round (AP is refreshed, not stored).
    #[serde(rename = "Palace", default)]
    pub palace: PalaceConfig,
    /// Starting stockpile (in addition to the first round's AP).
    #[serde(rename = "Start", default)]
    pub start: Resources,
    #[serde(rename = "Settings", default)]
    pub settings: FactionSettings,
    #[serde(rename = "StartingDeck", default)]
    pub starting_deck: StartingDeck,
    #[serde(rename = "StartingArmy", default)]
    pub starting_army: StartingArmy,
    #[serde(rename = "Hooks", default)]
    pub hooks: FactionHooks,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FactionRequired {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub start_tile: String,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default)]
    pub ilustration: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PalaceConfig {
    #[serde(default)]
    pub title: String,
    #[serde(flatten)]
    pub production: Resources,
}

fn one() -> i32 {
    1
}

fn default_accent() -> String {
    "#4f8a5b".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FactionSettings {
    #[serde(default = "default_draw")]
    pub draw_per_round: i32,
    #[serde(default)]
    pub reserve_slots: Option<usize>,
}

fn default_draw() -> i32 {
    5
}

impl Default for FactionSettings {
    fn default() -> Self {
        Self { draw_per_round: 5, reserve_slots: None }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StartingDeck {
    /// card id -> number of copies
    #[serde(default)]
    pub cards: BTreeMap<String, i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StartingArmy {
    #[serde(default)]
    pub units: BTreeMap<String, i32>,
    #[serde(default)]
    pub supply: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FactionHooks {
    /// Cards added to the discard pile after every military card (Cat Republic).
    #[serde(default)]
    pub military_clog: i32,
    #[serde(default)]
    pub clog_card: Option<String>,
    /// Food gained per combat participated in (Zombie Fungus).
    #[serde(default)]
    pub combat_food: i32,
}

// ---------------------------------------------------------------------------
// Tiles & nodes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileConfig {
    #[serde(rename = "Required")]
    pub required: TileRequired,
    #[serde(rename = "Neutrals", default)]
    pub neutrals: BTreeMap<String, i32>,
    #[serde(rename = "Nodes", default)]
    pub nodes: BTreeMap<String, i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileRequired {
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// Eligible rings, inclusive `[min, max]`. Empty = any ring.
    #[serde(default, alias = "Ring")]
    pub ring: Vec<i32>,
    #[serde(default)]
    pub ilustration: String,
    #[serde(default)]
    pub tier: i32,
    #[serde(default = "one")]
    pub weight: i32,
    /// Ground tint for the hex top (used when no illustration is present).
    #[serde(default = "default_tile_color")]
    pub color: String,
    /// Only used as a faction start tile.
    #[serde(default)]
    pub start_tile: bool,
    /// The win-condition center tile.
    #[serde(default)]
    pub center: bool,
    #[serde(default = "yes")]
    pub integrable: bool,
    #[serde(default)]
    pub building_slots: Option<usize>,
    /// Decorative model drawn on the tile (palace, great_oak, ...).
    #[serde(default)]
    pub model: String,
}

fn yes() -> bool {
    true
}

fn default_tile_color() -> String {
    "#5b8c4a".into()
}

impl TileRequired {
    pub fn ring_contains(&self, ring: i32) -> bool {
        match self.ring.as_slice() {
            [] => true,
            [only] => *only == ring,
            [a, b, ..] => (*a.min(b)..=*a.max(b)).contains(&ring),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeConfig {
    #[serde(rename = "Required", default)]
    pub required: NodeRequired,
    #[serde(rename = "Production", default)]
    pub production: NodeProduction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeRequired {
    #[serde(default)]
    pub title: String,
    /// Node family used by building bonuses ("food", "wood", "metal", "salt", ...).
    #[serde(default)]
    pub kind: String,
    /// Procedural model shape (tree, rock, field, crystal, ...) if no glb present.
    #[serde(default)]
    pub shape: String,
    #[serde(default = "default_tile_color")]
    pub color: String,
    /// Optional glTF models relative to the node folder.
    #[serde(default)]
    pub models: Vec<String>,
}

impl Default for NodeRequired {
    fn default() -> Self {
        Self { title: String::new(), kind: String::new(), shape: "rock".into(), color: default_tile_color(), models: vec![] }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeProduction {
    #[serde(flatten)]
    pub materials: Resources,
}

// ---------------------------------------------------------------------------
// Dice
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiceConfig {
    #[serde(rename = "Required")]
    pub required: DiceRequired,
    /// Faces may also be given at top level.
    #[serde(default)]
    pub faces: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiceRequired {
    pub name: String,
    pub color: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub faces: Vec<i32>,
    #[serde(default)]
    pub description: String,
}

fn default_category() -> String {
    "melee".into()
}

impl DiceConfig {
    pub fn faces(&self) -> &[i32] {
        if self.required.faces.is_empty() { &self.faces } else { &self.required.faces }
    }
    pub fn average(&self) -> f32 {
        let f = self.faces();
        if f.is_empty() { 0.0 } else { f.iter().sum::<i32>() as f32 / f.len() as f32 }
    }
}

// ---------------------------------------------------------------------------
// Action cards
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardConfig {
    #[serde(rename = "Required")]
    pub required: CardRequired,
    /// Play cost (material keys) — non-material keys here are treated as effects,
    /// matching the original example cards.
    #[serde(rename = "Play", default)]
    pub play: BTreeMap<String, Value>,
    #[serde(rename = "Effect", default)]
    pub effect: BTreeMap<String, Value>,
    #[serde(rename = "Buy", default)]
    pub buy: Resources,
    #[serde(skip)]
    pub parsed: ParsedCard,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardRequired {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tier: i32,
    #[serde(default)]
    pub ilustration: String,
    #[serde(default = "default_accent")]
    pub accent: String,
    /// View to transition to when this card is selected (map, market, deck, army).
    #[serde(default)]
    pub view: Option<String>,
    /// Flavor text shown in italics under the rules text.
    #[serde(default)]
    pub flavor: String,
    /// Included in the shared market deck.
    #[serde(default = "yes")]
    pub market: bool,
    /// Copies in the market deck.
    #[serde(default = "one")]
    pub copies: i32,
    /// Faction tag for display / filtering (cards stay usable by anyone).
    #[serde(default)]
    pub faction: String,
    /// Which paper art from `obverse_paper_art/` to use.
    #[serde(default)]
    pub paper: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ParsedCard {
    pub cost: Resources,
    pub effect: EffectSpec,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ConvertSpec {
    pub from: Resources,
    pub to: Resources,
    /// Maximum repetitions (performed as many times as affordable, at least once).
    pub times: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MarketBuySpec {
    /// None = any market section.
    pub kind: Option<CardKind>,
    /// Taken off the matching price components, e.g. `{ wood = 2 }`.
    pub discount: Resources,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SellSpec {
    pub to: Option<Material>,
    pub multiplier: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EffectSpec {
    pub move_tiles: Option<i32>,
    pub explore: Option<i32>,
    pub integrate: bool,
    pub gain: Resources,
    pub gain_per_tile: Resources,
    pub convert: Option<ConvertSpec>,
    pub draw: i32,
    pub discard: i32,
    pub boosters: Option<(i32, i32)>,
    pub store_card: i32,
    pub destroy_from_deck: i32,
    pub buy_from_market: Option<MarketBuySpec>,
    pub recruit: Option<(String, i32)>,
    pub raise_army: Option<String>,
    pub build: Option<String>,
    pub heal_army: i32,
    pub supply_army: i32,
    pub sell_cards: Option<SellSpec>,
    pub steal: Resources,
    /// Destroy up to N copies of the faction clog card from hand + discard.
    pub purge_clog: i32,
    pub self_destruct: bool,
    pub unplayable: bool,
    pub military: bool,
    pub faction_hook: Option<String>,
}

/// What a card needs the player to pick before it can be submitted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetNeeds {
    pub army: bool,
    pub tile: Option<TileTarget>,
    pub cards: Option<CardPick>,
    pub market: bool,
    pub opponent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TileTarget {
    /// Revealed tile reachable by the chosen army.
    MoveDestination,
    /// Face-down tile near your territory / armies.
    Explore,
    /// Revealed tile free of enemies, next to your land.
    Integrate,
    /// Your own integrated tile with a free building slot.
    Build,
    /// Your own integrated tile (to raise a new army).
    OwnTile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardPick {
    /// Exactly N other cards from hand.
    Discard(i32),
    /// Up to N other cards from hand moved to the reserved row.
    Store(i32),
    /// Up to N cards from hand or discard pile, destroyed permanently.
    Destroy(i32),
    /// Any number of other hand cards.
    Sell,
}

impl EffectSpec {
    pub fn targets(&self) -> TargetNeeds {
        let mut t = TargetNeeds::default();
        if self.move_tiles.is_some() {
            t.army = true;
            t.tile = Some(TileTarget::MoveDestination);
        } else if self.explore.is_some() {
            t.tile = Some(TileTarget::Explore);
        } else if self.integrate {
            t.tile = Some(TileTarget::Integrate);
        } else if self.build.is_some() {
            t.tile = Some(TileTarget::Build);
        } else if self.raise_army.is_some() {
            t.tile = Some(TileTarget::OwnTile);
        }
        if self.recruit.is_some() || self.heal_army > 0 || self.supply_army > 0 {
            t.army = true;
        }
        t.cards = if self.store_card > 0 {
            Some(CardPick::Store(self.store_card))
        } else if self.destroy_from_deck > 0 {
            Some(CardPick::Destroy(self.destroy_from_deck))
        } else if self.sell_cards.is_some() {
            Some(CardPick::Sell)
        } else if self.discard > 0 {
            Some(CardPick::Discard(self.discard))
        } else {
            None
        };
        if let Some(m) = &self.buy_from_market {
            t.market = true;
            // Buying a unit needs an army; a building needs a tile — decided once
            // the market card is chosen (see `market_targets`).
            let _ = m;
        }
        t.opponent = !self.steal.is_empty();
        t
    }

    pub fn is_military(&self) -> bool {
        self.military
            || self.move_tiles.is_some()
            || self.integrate
            || self.recruit.is_some()
            || self.raise_army.is_some()
            || matches!(&self.buy_from_market, Some(MarketBuySpec { kind: Some(CardKind::Unit), .. }))
    }
}

/// Extra targets needed for a market purchase of `kind`.
pub fn market_targets(kind: CardKind) -> (bool, Option<TileTarget>) {
    match kind {
        CardKind::Action => (false, None),
        CardKind::Unit => (true, None),
        CardKind::Building => (false, Some(TileTarget::Build)),
    }
}

impl CardConfig {
    /// Flatten `[Play]` and `[Effect]` into a cost + effect spec.
    pub fn parse(&mut self) {
        let mut merged = self.play.clone();
        for (k, v) in &self.effect {
            merged.insert(k.clone(), v.clone());
        }
        let mut parsed = ParsedCard::default();
        // Costs: material keys of [Play] only (sign-insensitive).
        for (k, v) in &self.play {
            if let (Some(m), Some(n)) = (Material::from_key(k), v.as_integer()) {
                *parsed.cost.get_mut(m) = (n as i32).abs();
            }
        }
        let e = &mut parsed.effect;
        e.move_tiles = int(&merged, "move");
        e.explore = int(&merged, "explore").or_else(|| int(&merged, "reveal")).or(bool_val(&merged, "explore").then_some(1));
        e.integrate = bool_val(&merged, "integrate");
        e.gain = res_map(merged.get("gain"));
        e.gain_per_tile = res_map(merged.get("gain_per_tile"));
        e.draw = int(&merged, "draw").unwrap_or(0);
        e.discard = int(&merged, "discard").unwrap_or(0);
        e.store_card = int(&merged, "store_card").unwrap_or(0);
        e.destroy_from_deck = int(&merged, "destroy_from_deck").unwrap_or(0);
        e.heal_army = int(&merged, "heal_army").unwrap_or(0);
        e.supply_army = int(&merged, "supply_army").unwrap_or(0);
        e.purge_clog = int(&merged, "purge_clog").unwrap_or(0);
        e.self_destruct = bool_val(&merged, "destroy_itself") || bool_val(&merged, "self_destruct");
        e.unplayable = bool_val(&merged, "unplayable");
        e.military = bool_val(&merged, "military");
        e.steal = res_map(merged.get("steal"));
        e.build = str_val(&merged, "build");
        e.raise_army = str_val(&merged, "raise_army");
        e.recruit = match merged.get("recruit") {
            Some(Value::String(s)) => Some((s.clone(), 1)),
            Some(Value::Table(t)) => t
                .get("unit")
                .and_then(|u| u.as_str())
                .map(|u| (u.to_string(), t.get("count").and_then(|c| c.as_integer()).unwrap_or(1) as i32)),
            _ => None,
        };
        e.convert = match merged.get("convert") {
            Some(Value::Table(t)) if t.contains_key("from") => Some(ConvertSpec {
                from: res_map(t.get("from")),
                to: res_map(t.get("to")),
                times: t.get("times").and_then(|v| v.as_integer()).unwrap_or(1) as i32,
            }),
            _ => None,
        };
        e.boosters = match merged.get("boosters") {
            Some(Value::Table(t)) => {
                let tier = t.get("tier").and_then(|v| v.as_integer()).unwrap_or(1) as i32;
                let count = t.get("count").and_then(|v| v.as_integer()).unwrap_or(1) as i32;
                Some((tier, count))
            }
            _ => None,
        };
        e.buy_from_market = match merged.get("buy_from_market") {
            Some(Value::Table(t)) => Some(MarketBuySpec {
                kind: t.get("kind").and_then(|v| v.as_str()).and_then(CardKind::parse),
                discount: res_map(t.get("discount")),
            }),
            Some(Value::String(s)) => Some(MarketBuySpec { kind: CardKind::parse(s), ..Default::default() }),
            Some(Value::Boolean(true)) => Some(MarketBuySpec::default()),
            _ => None,
        };
        e.sell_cards = match merged.get("sell_cards") {
            Some(Value::Table(t)) => Some(SellSpec {
                to: t.get("to").and_then(|v| v.as_str()).and_then(Material::from_key),
                multiplier: t.get("multiplier").and_then(|v| v.as_integer()).unwrap_or(1) as i32,
            }),
            Some(Value::Boolean(true)) => Some(SellSpec { to: Some(Material::Salt), multiplier: 2 }),
            _ => None,
        };
        e.faction_hook = str_val(&merged, "faction_hook");
        // Spec-named faction hooks map onto generic effects.
        match e.faction_hook.as_deref() {
            Some("sell_hand_for_salt") if e.sell_cards.is_none() => {
                e.sell_cards = Some(SellSpec { to: Some(Material::Salt), multiplier: 2 })
            }
            Some("salt_to_ap") if e.convert.is_none() => {
                e.convert = Some(ConvertSpec {
                    from: Resources { salt: 8, ..Default::default() },
                    to: Resources { ap: 2, ..Default::default() },
                    times: 1,
                });
                e.draw = e.draw.max(1);
            }
            Some("forge_steel") if e.convert.is_none() => {
                e.convert = Some(ConvertSpec {
                    from: Resources { wood: 2, metal: 2, ..Default::default() },
                    to: Resources { steel: 1, ..Default::default() },
                    times: 1,
                });
            }
            Some("build_salt_mine") if e.build.is_none() => e.build = Some("salt_mine".into()),
            Some("summon_dead") if e.recruit.is_none() => e.recruit = Some(("dead_militia".into(), 1)),
            _ => {}
        }
        self.parsed = parsed;
    }
}

fn int(t: &BTreeMap<String, Value>, key: &str) -> Option<i32> {
    t.get(key).and_then(|v| v.as_integer()).map(|n| n as i32)
}
fn bool_val(t: &BTreeMap<String, Value>, key: &str) -> bool {
    t.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}
fn str_val(t: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    t.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}
fn res_map(v: Option<&Value>) -> Resources {
    let mut res = Resources::default();
    if let Some(Value::Table(t)) = v {
        for (k, val) in t {
            if let (Some(m), Some(n)) = (Material::from_key(k), val.as_integer()) {
                *res.get_mut(m) = n as i32;
            }
        }
    }
    res
}

// ---------------------------------------------------------------------------
// Units
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitConfig {
    #[serde(rename = "Required")]
    pub required: UnitRequired,
    #[serde(rename = "Stats", default)]
    pub stats: UnitStats,
    #[serde(rename = "Recruit", default)]
    pub recruit: Resources,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitRequired {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tier: i32,
    #[serde(default)]
    pub ilustration: String,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default = "default_melee")]
    pub class: String,
    #[serde(default)]
    pub flavor: String,
    #[serde(default = "yes")]
    pub market: bool,
    #[serde(default = "one")]
    pub copies: i32,
    #[serde(default)]
    pub faction: String,
}

fn default_melee() -> String {
    "melee".into()
}

impl UnitRequired {
    pub fn class(&self) -> UnitClass {
        match self.class.as_str() {
            "ranged" => UnitClass::Ranged,
            "supply" => UnitClass::Supply,
            _ => UnitClass::Melee,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitStats {
    #[serde(default = "one")]
    pub hp: i32,
    #[serde(default)]
    pub supply: i32,
    #[serde(default)]
    pub melee_dice: BTreeMap<String, i32>,
    #[serde(default)]
    pub ranged_dice: BTreeMap<String, i32>,
}

impl Default for UnitStats {
    fn default() -> Self {
        Self { hp: 1, supply: 0, melee_dice: BTreeMap::new(), ranged_dice: BTreeMap::new() }
    }
}

// ---------------------------------------------------------------------------
// Buildings
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildingConfig {
    #[serde(rename = "Required")]
    pub required: CardRequired,
    #[serde(rename = "Build", alias = "Buy", default)]
    pub build: Resources,
    #[serde(rename = "Production", default)]
    pub production: BuildingProduction,
    #[serde(rename = "Upkeep", default)]
    pub upkeep: Resources,
    /// Boost to nodes of a given kind on the same tile.
    #[serde(rename = "Bonus", default)]
    pub bonus: Option<NodeBonus>,
}

impl BuildingConfig {
    pub fn cost(&self) -> Resources {
        self.build.abs()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BuildingProduction {
    #[serde(flatten)]
    pub materials: Resources,
    #[serde(default)]
    pub draw: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeBonus {
    pub node_kind: String,
    #[serde(flatten)]
    pub per_node: Resources,
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventConfig {
    #[serde(rename = "Required")]
    pub required: EventRequired,
    #[serde(rename = "Option", default)]
    pub options: Vec<EventOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRequired {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub ring: Vec<i32>,
    #[serde(default = "one")]
    pub weight: i32,
    #[serde(default)]
    pub ilustration: String,
}

impl EventRequired {
    pub fn ring_contains(&self, ring: i32) -> bool {
        match self.ring.as_slice() {
            [] => true,
            [only] => *only == ring,
            [a, b, ..] => (*a.min(b)..=*a.max(b)).contains(&ring),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EventOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub cost: Resources,
    #[serde(default)]
    pub reward: Resources,
    #[serde(default)]
    pub draw: i32,
    /// Neutral stacks / units added to the revealed tile.
    #[serde(default)]
    pub spawn_neutrals: BTreeMap<String, i32>,
    /// Action cards put into the explorer's discard pile.
    #[serde(default)]
    pub cards: Vec<String>,
    /// Units that join the explorer's nearest army.
    #[serde(default)]
    pub recruit: BTreeMap<String, i32>,
    /// Remove neutral armies from the tile (they flee / are bribed).
    #[serde(default)]
    pub clear_neutrals: bool,
    /// Integrate the tile immediately if it is free of hostile armies.
    #[serde(default)]
    pub integrate: bool,
}

// ---------------------------------------------------------------------------
// Neutral armies
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeutralArmyConfig {
    #[serde(rename = "Required", default)]
    pub required: NeutralRequired,
    #[serde(rename = "Units", default)]
    pub units: BTreeMap<String, i32>,
    #[serde(rename = "Scaling", default)]
    pub scaling: NeutralScaling,
    #[serde(default, alias = "Banner")]
    pub banner: BannerConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NeutralRequired {
    #[serde(default)]
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NeutralScaling {
    #[serde(default)]
    pub per_round: BTreeMap<String, i32>,
    #[serde(default)]
    pub per_two_rounds: BTreeMap<String, i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BannerConfig {
    #[serde(default)]
    pub color: String,
}

// ---------------------------------------------------------------------------
// Markup
// ---------------------------------------------------------------------------

/// A run of card text: plain text or a `<token>` keyword.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkupSpan {
    Text(String),
    Keyword { label: String, color: &'static str },
}

/// Split description text into spans, replacing `<food>`, `<move>`, ... with
/// colored keywords (spec 7.2). Unknown tokens are kept verbatim.
pub fn parse_markup(text: &str) -> Vec<MarkupSpan> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let Some(end_rel) = rest[start..].find('>') else { break };
        let token = &rest[start + 1..start + end_rel];
        if let Some((label, color)) = keyword(token) {
            if start > 0 {
                out.push(MarkupSpan::Text(rest[..start].to_string()));
            }
            out.push(MarkupSpan::Keyword { label: label.to_string(), color });
        } else {
            out.push(MarkupSpan::Text(rest[..start + end_rel + 1].to_string()));
        }
        rest = &rest[start + end_rel + 1..];
    }
    if !rest.is_empty() {
        out.push(MarkupSpan::Text(rest.to_string()));
    }
    out
}

fn keyword(token: &str) -> Option<(&'static str, &'static str)> {
    if let Some(m) = Material::from_key(token) {
        return Some((m.name(), m.color()));
    }
    Some(match token {
        "discard" => ("Discard", "#e74c3c"),
        "draw" => ("Draw", "#48c9b0"),
        "move" => ("Move", "#a3e4d7"),
        "destroyed" | "destroy" => ("Destroyed", "#c0392b"),
        "integrate" => ("Integrate", "#58d68d"),
        "explore" => ("Explore", "#f8c471"),
        "supply" => ("Supply", "#bb8fce"),
        "recruit" => ("Recruit", "#f1948a"),
        "build" => ("Build", "#d4ac0d"),
        "store" => ("Store", "#85c1e9"),
        "heal" => ("Heal", "#82e0aa"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_replaces_known_tokens() {
        let spans = parse_markup("<move> 2 and gain 1 <ap>. <weird>");
        assert_eq!(spans[0], MarkupSpan::Keyword { label: "Move".into(), color: "#a3e4d7" });
        assert_eq!(spans[1], MarkupSpan::Text(" 2 and gain 1 ".into()));
        assert!(matches!(spans[2], MarkupSpan::Keyword { .. }));
        assert_eq!(spans.last().unwrap(), &MarkupSpan::Text(". <weird>".into()));
    }

    #[test]
    fn parses_example_card_with_negative_costs() {
        let src = r#"
[Required]
title="Blitz"
tier=3
[Play]
ap=1
move = 3
destroy_itself=true
food=-2
[Effect]
gain = { ap = 1 }
[Buy]
food=-2
"#;
        let mut c: CardConfig = toml::from_str(src).unwrap();
        c.parse();
        assert_eq!(c.parsed.cost, Resources { ap: 1, food: 2, ..Default::default() });
        assert_eq!(c.parsed.effect.move_tiles, Some(3));
        assert!(c.parsed.effect.self_destruct);
        assert_eq!(c.parsed.effect.gain.ap, 1);
        assert_eq!(c.buy.abs().food, 2);
        assert!(c.parsed.effect.is_military());
    }

    #[test]
    fn faction_hooks_map_to_generic_effects() {
        let mut c: CardConfig = toml::from_str("[Required]\ntitle='x'\n[Effect]\nfaction_hook='forge_steel'").unwrap();
        c.parse();
        assert_eq!(c.parsed.effect.convert.as_ref().unwrap().to.steel, 1);
    }
}
