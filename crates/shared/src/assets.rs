//! Runtime asset loading. Every gameplay object (factions, tiles, nodes,
//! cards, items, heroes, ruins, events, packs, global rules) is read from `/assets` so new
//! content never requires code changes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use toml::Value;

use crate::types::{CardKind, Effect, Material, Resources, Slot};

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
    pub action_cards: BTreeMap<String, CardConfig>,
    pub items: BTreeMap<String, ItemConfig>,
    /// Hero classes and the creatures that guard ruins.
    pub heroes: BTreeMap<String, HeroConfig>,
    pub ruins: BTreeMap<String, RuinConfig>,
    pub events: BTreeMap<String, EventConfig>,
    /// Groups of neutral creatures.
    pub packs: BTreeMap<String, PackConfig>,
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
            action_cards: load_folder(&root.join("action_cards/cards"))?,
            items: load_folder(&root.join("item_cards/cards"))?,
            heroes: load_folder(&root.join("hero_cards/cards"))?,
            ruins: load_folder(&root.join("ruins"))?,
            events: load_folder(&root.join("events"))?,
            packs: load_folder(&root.join("hero_cards/packs"))?,
            ui: load_file_or_default(&root.join("ui/config.toml"))?,
        };
        pack.reparse();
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
        let need = |ok: bool, path: &str, problem: String| if ok { Ok(()) } else { Err(invalid(path, problem)) };
        need(!self.factions.is_empty(), "assets/factions", "at least one faction is required".into())?;
        need(self.tiles.values().any(|t| t.required.center), "assets/tiles/tiles", "one tile must have `center = true`".into())?;
        need(self.starter_classes().next().is_some(), "assets/hero_cards/cards", "one hero must have `starter = true`".into())?;
        let spawns = |id: &String| self.heroes.contains_key(id) || self.packs.contains_key(id);

        for (id, f) in &self.factions {
            let path = format!("assets/factions/{id}/config.toml");
            need(self.tiles.contains_key(&f.required.start_tile), &path, format!("start_tile '{}' not found", f.required.start_tile))?;
            for card in f.starting_deck.cards.keys().chain(f.hooks.clog_card.iter()) {
                need(self.action_cards.contains_key(card), &path, format!("card '{card}' not found"))?;
            }
        }
        for (id, c) in &self.action_cards {
            let path = format!("assets/action_cards/cards/{id}/config.toml");
            for d in [&c.play, &c.effect].into_iter().filter_map(|t| t.get("buy_from_market")?.get("discount")) {
                let ok = d.as_table().is_some_and(|t| {
                    t.iter().all(|(k, v)| Material::from_key(k).is_some() && v.as_integer().is_some_and(|n| n >= 0))
                });
                need(ok, &path, "discount must list materials, e.g. { wood = 2 }".into())?;
            }
            for key in c.effect.keys() {
                need(EFFECT_KEYS.contains(&key.as_str()), &path, format!("unknown effect '{key}'"))?;
            }
            let e = &c.parsed.effect;
            if let Some((hero, _)) = &e.recruit {
                need(self.heroes.contains_key(hero), &path, format!("hero '{hero}' not found"))?;
            }
            if let Some(node) = &e.add_node {
                need(self.nodes.contains_key(node), &path, format!("node '{node}' not found"))?;
            }
        }
        for (id, t) in &self.tiles {
            let path = format!("assets/tiles/tiles/{id}/config.toml");
            for node in t.nodes.keys() {
                need(self.nodes.contains_key(node), &path, format!("node '{node}' not found"))?;
            }
            for g in t.guards.keys() {
                need(spawns(g), &path, format!("guard '{g}' not found"))?;
            }
        }
        let check_action = |path: &str, a: &ActionSpec| -> AssetsResult<()> {
            need((1..=6).contains(&a.max_targets()), path, format!("{}: targets must be 1 to 6", a.name))?;
            for h in a.hit.iter().chain(a.chance.iter().map(|c| &c.hit)) {
                need(h[0] >= 1 && h[1] >= 0, path, format!("{}: hit is [hit fields, blank fields]", a.name))?;
            }
            Ok(())
        };
        for (id, h) in &self.heroes {
            let path = format!("assets/hero_cards/cards/{id}/config.toml");
            need(h.stats.hp > 0, &path, "hp must be positive".into())?;
            for item in &h.starting_items {
                let cfg = self.items.get(item);
                need(cfg.is_some_and(|i| i.fits_class(id)), &path, format!("starting item '{item}' not found or not for this class"))?;
            }
            for slot in Slot::ALL {
                let n = h.starting_items.iter().filter(|i| self.items[*i].required.slot == slot).count();
                need(n <= slot.capacity(), &path, format!("too many starting items for the {} slot", slot.name()))?;
            }
            for a in &h.actions {
                check_action(&path, a)?;
            }
        }
        for (id, i) in &self.items {
            let path = format!("assets/item_cards/cards/{id}/config.toml");
            need(i.required.uses > 0, &path, "uses must be positive".into())?;
            for class in &i.required.classes {
                need(self.heroes.contains_key(class), &path, format!("class '{class}' not found"))?;
            }
            for a in &i.actions {
                check_action(&path, a)?;
            }
        }
        for (id, p) in &self.packs {
            for h in p.heroes.keys().chain(p.scaling.per_round.keys()).chain(p.scaling.per_two_rounds.keys()) {
                need(self.heroes.contains_key(h), &format!("assets/hero_cards/packs/{id}/config.toml"), format!("hero '{h}' not found"))?;
            }
        }
        for (id, r) in &self.ruins {
            let path = format!("assets/ruins/{id}/config.toml");
            need(!r.guards.is_empty(), &path, "a ruin needs [Guards]".into())?;
            for g in r.guards.keys() {
                need(spawns(g), &path, format!("guard '{g}' not found"))?;
            }
            for node in r.nodes.keys() {
                need(self.nodes.contains_key(node), &path, format!("node '{node}' not found"))?;
            }
        }
        for (id, ev) in &self.events {
            let path = format!("assets/events/{id}/config.toml");
            need(ev.options.len() >= 2, &path, "events need at least two options".into())?;
            for o in &ev.options {
                for c in &o.cards {
                    need(self.action_cards.contains_key(c), &path, format!("card '{c}' not found"))?;
                }
                for i in &o.items {
                    need(self.items.contains_key(i), &path, format!("item '{i}' not found"))?;
                }
                for h in o.recruit.keys() {
                    need(self.heroes.contains_key(h), &path, format!("hero '{h}' not found"))?;
                }
                for g in o.spawn_guards.keys() {
                    need(spawns(g), &path, format!("guard '{g}' not found"))?;
                }
            }
        }
        let coalition = &self.rules.coalition.pack;
        need(self.packs.contains_key(coalition), "assets/rules.toml", format!("coalition pack '{coalition}' not found"))
    }

    pub fn hero(&self, id: &str) -> Option<&HeroConfig> {
        self.heroes.get(id)
    }
    pub fn card(&self, id: &str) -> Option<&CardConfig> {
        self.action_cards.get(id)
    }
    pub fn item(&self, id: &str) -> Option<&ItemConfig> {
        self.items.get(id)
    }

    pub fn hero_title<'a>(&'a self, id: &'a str) -> &'a str {
        self.hero(id).map(|h| h.required.title.as_str()).unwrap_or(id)
    }
    pub fn item_title<'a>(&'a self, id: &'a str) -> &'a str {
        self.item(id).map(|i| i.required.title.as_str()).unwrap_or(id)
    }

    /// Classes a player may start with.
    pub fn starter_classes(&self) -> impl Iterator<Item = (&String, &HeroConfig)> {
        self.heroes.iter().filter(|(_, h)| h.required.starter)
    }

    /// Title of a card of any kind.
    pub fn card_title<'a>(&'a self, kind: CardKind, id: &'a str) -> &'a str {
        match kind {
            CardKind::Action => self.card(id).map(|c| c.required.title.as_str()).unwrap_or(id),
            CardKind::Item => self.item_title(id),
            CardKind::Hero => self.hero_title(id),
        }
    }

    /// Market price of a card of any kind.
    pub fn market_price(&self, kind: CardKind, id: &str) -> Option<Resources> {
        match kind {
            CardKind::Action => self.card(id).map(|c| c.buy.abs()),
            CardKind::Item => self.item(id).map(|c| c.buy.abs()),
            CardKind::Hero => self.hero(id).map(|c| c.buy.abs()),
        }
    }

    /// The market deck: every card for sale, repeated by its `copies`.
    pub fn market_pool(&self) -> Vec<MarketCard> {
        let actions = self.action_cards.iter().map(|(id, c)| (CardKind::Action, id, c.required.market, c.required.copies));
        let items = self.items.iter().map(|(id, c)| (CardKind::Item, id, c.required.market, c.required.copies));
        let heroes = self.heroes.iter().map(|(id, c)| (CardKind::Hero, id, c.required.market, c.required.copies));
        actions
            .chain(items)
            .chain(heroes)
            .filter(|(_, _, market, _)| *market)
            .flat_map(|(kind, id, _, copies)| std::iter::repeat_n(MarketCard { kind, id: id.clone() }, copies.max(1) as usize))
            .collect()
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

    /// Production per round of a list of nodes.
    pub fn production(&self, nodes: &[String]) -> Resources {
        let mut out = Resources::default();
        for n in nodes.iter().filter_map(|n| self.nodes.get(n)) {
            out.add_all(&n.production.materials);
        }
        out
    }
}

/// A card in the market's single deck.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MarketCard {
    pub kind: CardKind,
    pub id: String,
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulesConfig {
    #[serde(rename = "Settings")]
    pub settings: RuleSettings,
    #[serde(rename = "Economy")]
    pub economy: EconomyRules,
    #[serde(rename = "Combat")]
    pub combat: CombatRules,
    #[serde(rename = "Ruins")]
    pub ruins: RuinRules,
    #[serde(rename = "Market")]
    pub market: MarketRules,
    #[serde(rename = "Coalition")]
    pub coalition: CoalitionRules,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleSettings {
    pub map_radius: i32,
    pub win_points: u32,
    pub reserve_slots: usize,
    /// Most heroes a player can lead at once.
    pub max_heroes: usize,
}

impl Default for RuleSettings {
    fn default() -> Self {
        Self { map_radius: 3, win_points: 5, reserve_slots: 2, max_heroes: 6 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EconomyRules {
    /// Rounds of production already lying on every tile when the game starts.
    pub starting_rounds: i32,
}

impl Default for EconomyRules {
    fn default() -> Self {
        Self { starting_rounds: 1 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CombatRules {
    /// Combat rounds a hero must fight before it may retreat.
    pub retreat_after: u32,
}

impl Default for CombatRules {
    fn default() -> Self {
        Self { retreat_after: 3 }
    }
}

/// How many ruins of each level are scattered over a radius-3 map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuinRules {
    pub level_1: usize,
    pub level_2: usize,
}

impl Default for RuinRules {
    fn default() -> Self {
        Self { level_1: 5, level_2: 3 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketRules {
    /// Cards on offer each round.
    pub hand: usize,
}

impl Default for MarketRules {
    fn default() -> Self {
        Self { hand: 10 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoalitionRules {
    /// Pack used for the Coalition (with its [Scaling]).
    pub pack: String,
    /// Only march on the center when some player holds it; otherwise the
    /// center's garrison is left alone (prevents an unbeatable snowball).
    pub only_when_contested: bool,
}

impl Default for CoalitionRules {
    fn default() -> Self {
        Self { pack: "coalition".into(), only_when_contested: true }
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
pub struct FactionHooks {
    /// Cards added to the discard pile for every battle fought and every hero
    /// hired (Cat Republic).
    #[serde(default)]
    pub military_clog: i32,
    #[serde(default)]
    pub clog_card: Option<String>,
    /// Food gained per combat participated in (Zombie Fungus).
    #[serde(default)]
    pub combat_food: i32,
    /// Extra materials for every tile gathered (Raccoons, Mole Guild).
    #[serde(default)]
    pub gather_bonus: Resources,
    /// Only on tiles with a node of this kind ("metal", ...). Empty = any tile.
    #[serde(default)]
    pub gather_bonus_node: String,
}

// ---------------------------------------------------------------------------
// Tiles & nodes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileConfig {
    #[serde(rename = "Required")]
    pub required: TileRequired,
    /// Packs or creatures that hold the tile from the start.
    #[serde(rename = "Guards", default)]
    pub guards: BTreeMap<String, i32>,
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
    /// Node family used by faction bonuses ("food", "wood", "metal", "salt", ...).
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
    /// View to transition to when this card is selected (map, market, deck, heroes).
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
    /// Explore the ruin one of your heroes stands on.
    pub explore: bool,
    pub gain: Resources,
    pub gain_per_hero: Resources,
    pub convert: Option<ConvertSpec>,
    pub draw: i32,
    pub discard: i32,
    pub boosters: Option<(i32, i32)>,
    pub store_card: i32,
    pub destroy_from_deck: i32,
    pub buy_from_market: Option<MarketBuySpec>,
    /// Heroes that join you where the chosen hero stands.
    pub recruit: Option<(String, i32)>,
    /// Permanently add a node to the tile of one of your heroes.
    pub add_node: Option<String>,
    pub heal_hero: i32,
    pub heal_all: i32,
    /// Mend one item completely for its `[Repair]` cost, less this discount.
    pub repair_item: Option<Resources>,
    /// The chosen hero gathers its tile at once.
    pub gather: bool,
    pub sell_cards: Option<SellSpec>,
    pub steal: Resources,
    /// Destroy up to N copies of the faction clog card from hand + discard.
    pub purge_clog: i32,
    pub self_destruct: bool,
    pub unplayable: bool,
    pub faction_hook: Option<String>,
}

/// What a card needs the player to pick before it can be submitted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetNeeds {
    pub hero: bool,
    pub item: bool,
    pub tile: Option<TileTarget>,
    pub cards: Option<CardPick>,
    pub market: bool,
    pub opponent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TileTarget {
    /// Tile reachable by the chosen hero.
    MoveDestination,
    /// Unexplored ruin one of your heroes stands on.
    Ruin,
    /// A tile one of your heroes stands on, free of enemies.
    HeroTile,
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
            t.hero = true;
            t.tile = Some(TileTarget::MoveDestination);
        } else if self.explore {
            t.tile = Some(TileTarget::Ruin);
        } else if self.add_node.is_some() {
            t.tile = Some(TileTarget::HeroTile);
        }
        if self.recruit.is_some() || self.heal_hero > 0 || self.gather {
            t.hero = true;
        }
        t.item = self.repair_item.is_some();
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
        t.market = self.buy_from_market.is_some();
        t.opponent = !self.steal.is_empty();
        t
    }
}

/// Keys understood in `[Effect]`.
const EFFECT_KEYS: [&str; 23] = [
    "move", "explore", "gain", "gain_per_hero", "convert", "draw", "discard", "boosters", "store_card",
    "destroy_from_deck", "buy_from_market", "recruit", "add_node", "heal_hero", "heal_all", "repair_item", "gather",
    "sell_cards", "steal", "purge_clog", "destroy_itself", "unplayable", "faction_hook",
];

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
        e.explore = bool_val(&merged, "explore");
        e.gain = res_map(merged.get("gain"));
        e.gain_per_hero = res_map(merged.get("gain_per_hero"));
        e.draw = int(&merged, "draw").unwrap_or(0);
        e.discard = int(&merged, "discard").unwrap_or(0);
        e.store_card = int(&merged, "store_card").unwrap_or(0);
        e.destroy_from_deck = int(&merged, "destroy_from_deck").unwrap_or(0);
        e.heal_hero = int(&merged, "heal_hero").unwrap_or(0);
        e.heal_all = int(&merged, "heal_all").unwrap_or(0);
        e.repair_item = match merged.get("repair_item") {
            Some(Value::Boolean(true)) => Some(Resources::default()),
            Some(Value::Table(t)) => Some(res_map(t.get("discount"))),
            _ => None,
        };
        e.gather = bool_val(&merged, "gather");
        e.purge_clog = int(&merged, "purge_clog").unwrap_or(0);
        e.self_destruct = bool_val(&merged, "destroy_itself") || bool_val(&merged, "self_destruct");
        e.unplayable = bool_val(&merged, "unplayable");
        e.steal = res_map(merged.get("steal"));
        e.add_node = str_val(&merged, "add_node");
        e.recruit = match merged.get("recruit") {
            Some(Value::String(s)) => Some((s.clone(), 1)),
            Some(Value::Table(t)) => t
                .get("hero")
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
// Combat actions (shared by heroes and items)
// ---------------------------------------------------------------------------

/// Whom a combat action may be used on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    /// The hero itself; nothing to pick.
    #[default]
    #[serde(rename = "self")]
    Oneself,
    /// Another hero on your side.
    Ally,
    /// Any hero on your side, the user included.
    Friend,
    /// Every hero on your side; nothing to pick.
    Team,
    Enemy,
}

/// An effect that gets its own roll, e.g. 3 hit to 8 blank fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChanceSpec {
    pub effect: Effect,
    #[serde(default = "one")]
    pub points: i32,
    pub hit: [i32; 2],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerEffect {
    pub effect: Effect,
    pub times: i32,
}

/// One thing a hero can do in a combat round (spec 6.3).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActionSpec {
    pub name: String,
    pub target: TargetKind,
    /// Up to this many targets.
    #[serde(deserialize_with = "at_least_one")]
    pub targets: usize,
    /// `[hit fields, blank fields]` of the wheel. Absent = always lands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hit: Option<[i32; 2]>,
    pub damage: i32,
    pub fire: bool,
    /// Damage for every point of an effect on the target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub damage_per: Option<PerEffect>,
    /// Remove an effect from the target and deal this much damage per point.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detonate: Option<PerEffect>,
    /// Effects put on every target that is hit.
    pub apply: BTreeMap<Effect, i32>,
    pub chance: Vec<ChanceSpec>,
    /// Effects put on the user.
    pub apply_self: BTreeMap<Effect, i32>,
    pub heal: i32,
    pub heal_full: bool,
    pub heal_self: i32,
    pub self_damage: i32,
    /// Percent of the HP taken that heals the user.
    pub leech: i32,
    /// Effects removed entirely from the target.
    pub clear: Vec<Effect>,
    /// Points of effects removed from the target.
    pub reduce: BTreeMap<Effect, i32>,
    /// Turn the user's points of an effect into HP (`times` per point).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consume: Option<PerEffect>,
    /// Uses restored to one chosen item that is not a utility.
    pub repair: i32,
    // Stances, which hold for the whole round even before the hero's turn:
    /// Take the attacks aimed at the target.
    pub guard: bool,
    /// Negate attacks that hit.
    pub parry: bool,
    /// Damage suffered for every attack parried.
    pub parry_damage: i32,
    /// Damage dealt back to attackers.
    pub retaliate: i32,
    pub retaliate_apply: BTreeMap<Effect, i32>,
    pub ignore_retaliation: bool,
    pub ignore_parry: bool,
    pub ignore_defense: bool,
    /// Allows a second action in the same round.
    pub second_action: bool,
}

fn at_least_one<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    Ok(usize::deserialize(d)?.max(1))
}

impl ActionSpec {
    /// Number of targets, treating an unset value as one.
    pub fn max_targets(&self) -> usize {
        self.targets.max(1)
    }

    /// Deals damage to enemies, so it can be guarded, parried and answered.
    pub fn is_attack(&self) -> bool {
        self.is_hostile() && (self.damage > 0 || self.damage_per.is_some() || self.detonate.is_some())
    }

    pub fn is_hostile(&self) -> bool {
        self.target == TargetKind::Enemy
    }

    /// Held ready from the start of the round and used the moment the hero (or
    /// the one it guards) is attacked.
    pub fn is_reaction(&self) -> bool {
        self.guard || self.parry || self.retaliate > 0 || (self.target == TargetKind::Oneself && self.apply.contains_key(&Effect::Defense))
    }

    pub fn needs_target(&self) -> bool {
        !matches!(self.target, TargetKind::Oneself | TargetKind::Team)
    }

    /// Rules text, generated so that it always matches the numbers.
    pub fn describe(&self) -> String {
        let fields = |h: &[i32; 2]| format!("{}:{}", h[0], h[1]);
        let list = |m: &BTreeMap<Effect, i32>| m.iter().map(|(e, n)| format!("{n} <{}>", e.key())).collect::<Vec<_>>().join(", ");
        let mut out: Vec<String> = Vec::new();
        let n = self.max_targets();
        let who = match self.target {
            TargetKind::Oneself => String::new(),
            TargetKind::Ally => "Another hero of yours".into(),
            TargetKind::Friend if n > 1 => format!("Up to {n} of your heroes"),
            TargetKind::Friend => "One of your heroes".into(),
            TargetKind::Team => "All your heroes".into(),
            TargetKind::Enemy if n > 1 => format!("Up to {n} enemies"),
            TargetKind::Enemy => "One enemy".into(),
        };
        if !who.is_empty() {
            out.push(match &self.hit {
                Some(h) => format!("{who}, {} to hit.", fields(h)),
                None => format!("{who}."),
            });
        }
        if self.damage > 0 {
            out.push(format!("{}{} damage.", self.damage, if self.fire { " fire" } else { "" }));
        }
        if let Some(d) = &self.damage_per {
            out.push(format!("{} damage per <{}>.", d.times, d.effect.key()));
        }
        if let Some(d) = &self.detonate {
            out.push(format!("Removes all <{}> for {} damage each.", d.effect.key(), d.times));
        }
        if self.leech > 0 {
            out.push(format!("Heals you for {}% of the damage.", self.leech));
        }
        if !self.apply.is_empty() {
            out.push(format!("+{}.", list(&self.apply)));
        }
        for c in &self.chance {
            out.push(format!("{} <{}>: {}.", c.points, c.effect.key(), fields(&c.hit)));
        }
        if self.heal_full {
            out.push("<heal> to full.".into());
        } else if self.heal > 0 {
            out.push(format!("<heal> {}.", self.heal));
        }
        if !self.clear.is_empty() {
            out.push(format!("Removes all {}.", self.clear.iter().map(|e| format!("<{}>", e.key())).collect::<Vec<_>>().join(", ")));
        }
        if !self.reduce.is_empty() {
            out.push(format!("Removes {}.", list(&self.reduce)));
        }
        if let Some(c) = &self.consume {
            out.push(format!("Turns your <{}> into {} HP each.", c.effect.key(), c.times));
        }
        if self.repair > 0 {
            out.push(format!("Repairs {} uses of one weapon or armor.", self.repair));
        }
        if self.guard {
            out.push("You take every attack aimed at that hero.".into());
        }
        if self.parry {
            out.push("Parries attacks.".into());
        }
        if self.parry_damage > 0 {
            out.push(format!("You lose {} HP per parry.", self.parry_damage));
        }
        if self.retaliate > 0 || !self.retaliate_apply.is_empty() {
            let extra = if self.retaliate_apply.is_empty() { String::new() } else { format!(" and {}", list(&self.retaliate_apply)) };
            out.push(format!("Retaliates with {} damage{extra}.", self.retaliate));
        }
        if self.heal_self > 0 {
            out.push(format!("You <heal> {}.", self.heal_self));
        }
        if self.self_damage > 0 {
            out.push(format!("You lose {} HP.", self.self_damage));
        }
        if !self.apply_self.is_empty() {
            out.push(format!("You get {}.", list(&self.apply_self)));
        }
        let ignores: Vec<&str> = [(self.ignore_parry, "parry"), (self.ignore_defense, "defense"), (self.ignore_retaliation, "retaliation")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect();
        if !ignores.is_empty() {
            out.push(format!("Ignores {}.", ignores.join(" and ")));
        }
        if self.second_action {
            out.push("You may act again.".into());
        }
        out.join(" ")
    }
}

// ---------------------------------------------------------------------------
// Heroes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeroConfig {
    #[serde(rename = "Required")]
    pub required: HeroRequired,
    #[serde(rename = "Stats", default)]
    pub stats: HeroStats,
    #[serde(rename = "Modifiers", default)]
    pub modifiers: HeroModifiers,
    #[serde(rename = "Action", default)]
    pub actions: Vec<ActionSpec>,
    /// Market price.
    #[serde(rename = "Buy", default)]
    pub buy: Resources,
    /// Items a player's first hero of this class carries.
    #[serde(default)]
    pub starting_items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeroRequired {
    pub title: String,
    #[serde(default)]
    pub tier: i32,
    #[serde(default)]
    pub ilustration: String,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default)]
    pub flavor: String,
    /// Players may choose this class for their first hero.
    #[serde(default)]
    pub starter: bool,
    #[serde(default)]
    pub market: bool,
    #[serde(default = "one")]
    pub copies: i32,
    #[serde(default)]
    pub faction: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HeroStats {
    pub hp: i32,
    pub initiative: i32,
    /// HP regained at the end of every board round.
    pub regen: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HeroModifiers {
    /// Extra blank fields when someone tries to put these effects on the hero.
    pub resist: BTreeMap<Effect, i32>,
    /// Points an effect fades by each round, instead of 1.
    pub decay: BTreeMap<Effect, i32>,
}

impl HeroConfig {
    /// Text for the modifiers, or nothing.
    pub fn describe_modifiers(&self) -> String {
        let resist = self.modifiers.resist.iter().map(|(e, n)| format!("+{n} blank fields to get <{}>.", e.key()));
        let decay = self.modifiers.decay.iter().map(|(e, n)| format!("<{}> fades by {n}.", e.key()));
        resist.chain(decay).collect::<Vec<_>>().join(" ")
    }
}

// ---------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemConfig {
    #[serde(rename = "Required")]
    pub required: ItemRequired,
    /// Added to the wearer's stats while the item is not broken.
    #[serde(rename = "Bonus", default)]
    pub bonus: HeroStats,
    #[serde(rename = "Action", default)]
    pub actions: Vec<ActionSpec>,
    #[serde(rename = "Buy", default)]
    pub buy: Resources,
    /// Cost of mending it with an action card. Consumables leave it out.
    #[serde(rename = "Repair", default)]
    pub repair: Option<Resources>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemRequired {
    pub title: String,
    pub slot: Slot,
    /// Durability.
    pub uses: i32,
    /// Hero classes able to use it. Empty = everyone.
    #[serde(default)]
    pub classes: Vec<String>,
    #[serde(default)]
    pub tier: i32,
    #[serde(default)]
    pub ilustration: String,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default)]
    pub flavor: String,
    #[serde(default = "yes")]
    pub market: bool,
    #[serde(default = "one")]
    pub copies: i32,
}

impl ItemConfig {
    /// What a repair card costs for this item; `None` = cannot be repaired.
    pub fn repair_cost(&self, discount: &Resources) -> Option<Resources> {
        self.repair.as_ref().map(|r| r.abs().discounted(discount))
    }

    pub fn fits_class(&self, class: &str) -> bool {
        self.required.classes.is_empty() || self.required.classes.iter().any(|c| c == class)
    }

    /// "+2 initiative, +2 HP", or nothing.
    pub fn describe_bonus(&self) -> String {
        [(self.bonus.hp, "HP"), (self.bonus.initiative, "initiative"), (self.bonus.regen, "regen")]
            .into_iter()
            .filter(|(n, _)| *n != 0)
            .map(|(n, what)| format!("{n:+} {what}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

// ---------------------------------------------------------------------------
// Ruins
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuinConfig {
    #[serde(rename = "Required")]
    pub required: RuinRequired,
    /// Packs or creatures that appear when the ruin is explored.
    #[serde(rename = "Guards", default)]
    pub guards: BTreeMap<String, i32>,
    /// Materials dropped on the tile, for whoever gathers it.
    #[serde(rename = "Loot", default)]
    pub loot: Resources,
    /// Nodes added to the tile for the rest of the game.
    #[serde(rename = "Nodes", default)]
    pub nodes: BTreeMap<String, i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuinRequired {
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// 1 or 2: higher levels have stronger guards and better loot.
    pub level: i32,
    #[serde(default = "one")]
    pub weight: i32,
    /// Random market items of these tiers that lie in the ruin.
    #[serde(default)]
    pub item_tiers: Vec<i32>,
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
    /// Ruin levels where it can happen. Empty = any.
    #[serde(default)]
    pub levels: Vec<i32>,
    #[serde(default = "one")]
    pub weight: i32,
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
    /// Packs or creatures that join the ruin's guards.
    #[serde(default)]
    pub spawn_guards: BTreeMap<String, i32>,
    /// Action cards put into the explorer's discard pile.
    #[serde(default)]
    pub cards: Vec<String>,
    /// Items put into the explorer's stash.
    #[serde(default)]
    pub items: Vec<String>,
    /// Heroes or creatures that join the explorer at the ruin.
    #[serde(default)]
    pub recruit: BTreeMap<String, i32>,
    /// The ruin's guards leave.
    #[serde(default)]
    pub clear_guards: bool,
}

// ---------------------------------------------------------------------------
// Packs of neutral creatures
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackConfig {
    #[serde(default)]
    pub title: String,
    #[serde(rename = "Heroes", default)]
    pub heroes: BTreeMap<String, i32>,
    #[serde(rename = "Scaling", default)]
    pub scaling: PackScaling,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PackScaling {
    #[serde(default)]
    pub per_round: BTreeMap<String, i32>,
    #[serde(default)]
    pub per_two_rounds: BTreeMap<String, i32>,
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
/// colored keywords. Unknown tokens are kept verbatim.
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
    if let Some(e) = Effect::from_key(token) {
        return Some((e.name(), e.color()));
    }
    Some(match token {
        "discard" => ("Discard", "#e74c3c"),
        "draw" => ("Draw", "#48c9b0"),
        "move" => ("Move", "#a3e4d7"),
        "destroyed" | "destroy" => ("Destroyed", "#c0392b"),
        "explore" => ("Explore", "#f8c471"),
        "repair" => ("Repair", "#bb8fce"),
        "gather" => ("Gather", "#58d68d"),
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
    }

    #[test]
    fn faction_hooks_map_to_generic_effects() {
        let mut c: CardConfig = toml::from_str("[Required]\ntitle='x'\n[Effect]\nfaction_hook='forge_steel'").unwrap();
        c.parse();
        assert_eq!(c.parsed.effect.convert.as_ref().unwrap().to.steel, 1);
    }
}
