use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The six materials of Rex Silvae.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Material {
    Ap,
    Food,
    Wood,
    Metal,
    Steel,
    Salt,
}

impl Material {
    pub const ALL: [Material; 6] = [
        Material::Ap,
        Material::Food,
        Material::Wood,
        Material::Metal,
        Material::Steel,
        Material::Salt,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Material::Ap => "ap",
            Material::Food => "food",
            Material::Wood => "wood",
            Material::Metal => "metal",
            Material::Steel => "steel",
            Material::Salt => "salt",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Material::Ap => "AP",
            Material::Food => "Food",
            Material::Wood => "Wood",
            Material::Metal => "Metal",
            Material::Steel => "Steel",
            Material::Salt => "Salt",
        }
    }

    /// Display color used for icons and `<material>` markup.
    pub fn color(self) -> &'static str {
        match self {
            Material::Ap => "#f1c40f",
            Material::Food => "#e67e22",
            Material::Wood => "#8d6e3f",
            Material::Metal => "#95a5a6",
            Material::Steel => "#5dade2",
            Material::Salt => "#f5f0e6",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "ap" | "action_points" => Some(Self::Ap),
            "food" => Some(Self::Food),
            "wood" => Some(Self::Wood),
            "metal" => Some(Self::Metal),
            "steel" => Some(Self::Steel),
            "salt" => Some(Self::Salt),
            _ => None,
        }
    }
}

impl fmt::Display for Material {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A bag of material amounts. Negative values are permitted transiently while
/// summing upkeep/income, but storage is never allowed to go negative.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resources {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ap: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub food: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wood: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub metal: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub steel: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub salt: i32,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

impl Resources {
    pub fn get(&self, m: Material) -> i32 {
        match m {
            Material::Ap => self.ap,
            Material::Food => self.food,
            Material::Wood => self.wood,
            Material::Metal => self.metal,
            Material::Steel => self.steel,
            Material::Salt => self.salt,
        }
    }

    pub fn get_mut(&mut self, m: Material) -> &mut i32 {
        match m {
            Material::Ap => &mut self.ap,
            Material::Food => &mut self.food,
            Material::Wood => &mut self.wood,
            Material::Metal => &mut self.metal,
            Material::Steel => &mut self.steel,
            Material::Salt => &mut self.salt,
        }
    }

    pub fn add(&mut self, m: Material, amount: i32) {
        *self.get_mut(m) += amount;
    }

    pub fn plus(&self, other: &Resources) -> Resources {
        let mut out = self.clone();
        out.add_all(other);
        out
    }

    pub fn add_all(&mut self, other: &Resources) {
        for m in Material::ALL {
            *self.get_mut(m) += other.get(m);
        }
    }

    pub fn sub_all(&mut self, other: &Resources) {
        for m in Material::ALL {
            *self.get_mut(m) -= other.get(m);
        }
    }

    pub fn scaled(&self, k: i32) -> Resources {
        let mut out = Resources::default();
        for m in Material::ALL {
            *out.get_mut(m) = self.get(m) * k;
        }
        out
    }

    /// Every component made non-negative (config files may write costs as negatives).
    pub fn abs(&self) -> Resources {
        let mut out = Resources::default();
        for m in Material::ALL {
            *out.get_mut(m) = self.get(m).abs();
        }
        out
    }

    /// Reduce each component by the matching one in `off`, never below zero.
    pub fn discounted(&self, off: &Resources) -> Resources {
        let mut out = self.clone();
        for m in Material::ALL {
            let v = out.get(m);
            if v > 0 {
                *out.get_mut(m) = (v - off.get(m)).max(0);
            }
        }
        out
    }

    pub fn can_pay(&self, cost: &Resources) -> bool {
        Material::ALL.iter().all(|m| cost.get(*m) <= 0 || self.get(*m) >= cost.get(*m))
    }

    pub fn pay(&mut self, cost: &Resources) -> bool {
        if !self.can_pay(cost) {
            return false;
        }
        for m in Material::ALL {
            let c = cost.get(m);
            if c > 0 {
                *self.get_mut(m) -= c;
            }
        }
        true
    }

    pub fn is_nonnegative(&self) -> bool {
        Material::ALL.iter().all(|m| self.get(*m) >= 0)
    }

    pub fn is_empty(&self) -> bool {
        Material::ALL.iter().all(|m| self.get(*m) == 0)
    }

    pub fn total(&self) -> i32 {
        Material::ALL.iter().map(|m| self.get(*m).max(0)).sum()
    }

    pub fn iter(&self) -> impl Iterator<Item = (Material, i32)> + '_ {
        Material::ALL.into_iter().map(|m| (m, self.get(m)))
    }

    pub fn nonzero(&self) -> impl Iterator<Item = (Material, i32)> + '_ {
        self.iter().filter(|(_, v)| *v != 0)
    }

    /// Human-readable "2 AP, 3 Food".
    pub fn describe(&self) -> String {
        let parts: Vec<String> = self.nonzero().map(|(m, v)| format!("{v} {}", m.name())).collect();
        if parts.is_empty() { "nothing".into() } else { parts.join(", ") }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Side {
    Player(usize),
    Neutral,
}

impl Side {
    pub fn is_player(self) -> bool {
        matches!(self, Side::Player(_))
    }
    pub fn player_index(self) -> Option<usize> {
        match self {
            Side::Player(p) => Some(p),
            Side::Neutral => None,
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Side::Player(p) => write!(f, "P{}", p + 1),
            Side::Neutral => write!(f, "N"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HexCoord {
    pub q: i32,
    pub r: i32,
}

impl HexCoord {
    pub const CENTER: HexCoord = HexCoord { q: 0, r: 0 };

    pub fn new(q: i32, r: i32) -> Self {
        Self { q, r }
    }

    pub fn distance(self, other: Self) -> i32 {
        let dq = self.q - other.q;
        let dr = self.r - other.r;
        let ds = -dq - dr;
        dq.abs().max(dr.abs()).max(ds.abs())
    }

    pub fn ring(self) -> i32 {
        self.distance(Self::CENTER)
    }

    pub fn neighbors(self) -> [Self; 6] {
        const DIRS: [(i32, i32); 6] = [(1, 0), (1, -1), (0, -1), (-1, 0), (-1, 1), (0, 1)];
        DIRS.map(|(q, r)| Self::new(self.q + q, self.r + r))
    }

    pub fn key(self) -> String {
        format!("{},{}", self.q, self.r)
    }

    pub fn from_key(s: &str) -> Option<Self> {
        let (q, r) = s.split_once(',')?;
        Some(Self::new(q.trim().parse().ok()?, r.trim().parse().ok()?))
    }
}

impl fmt::Display for HexCoord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({},{})", self.q, self.r)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardKind {
    Action,
    Item,
    Hero,
}

impl CardKind {
    pub const ALL: [CardKind; 3] = [CardKind::Action, CardKind::Item, CardKind::Hero];

    pub fn as_str(self) -> &'static str {
        match self {
            CardKind::Action => "action",
            CardKind::Item => "item",
            CardKind::Hero => "hero",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "action" | "actions" => Some(Self::Action),
            "item" | "items" => Some(Self::Item),
            "hero" | "heroes" => Some(Self::Hero),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardInstance {
    pub uid: u64,
    pub config_id: String,
}

/// Where an item is worn. A hero has one of each, and three utility slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Slot {
    Primary,
    Secondary,
    Armor,
    Utility,
}

impl Slot {
    pub const ALL: [Slot; 4] = [Slot::Primary, Slot::Secondary, Slot::Armor, Slot::Utility];

    pub fn capacity(self) -> usize {
        if self == Slot::Utility { 3 } else { 1 }
    }

    pub fn name(self) -> &'static str {
        match self {
            Slot::Primary => "Primary",
            Slot::Secondary => "Secondary",
            Slot::Armor => "Armor",
            Slot::Utility => "Utility",
        }
    }
}

/// Combat effects (spec 6.5). They only last for one battle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    Bleeding,
    Infection,
    Oily,
    Marked,
    Strength,
    Defense,
    Stunned,
    Daze,
    Curse,
    Regeneration,
}

impl Effect {
    pub const ALL: [Effect; 10] = [
        Effect::Bleeding,
        Effect::Infection,
        Effect::Oily,
        Effect::Marked,
        Effect::Strength,
        Effect::Defense,
        Effect::Stunned,
        Effect::Daze,
        Effect::Curse,
        Effect::Regeneration,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Effect::Bleeding => "bleeding",
            Effect::Infection => "infection",
            Effect::Oily => "oily",
            Effect::Marked => "marked",
            Effect::Strength => "strength",
            Effect::Defense => "defense",
            Effect::Stunned => "stunned",
            Effect::Daze => "daze",
            Effect::Curse => "curse",
            Effect::Regeneration => "regeneration",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.key() == s)
    }

    pub fn name(self) -> &'static str {
        match self {
            Effect::Bleeding => "Bleeding",
            Effect::Infection => "Infection",
            Effect::Oily => "Oily",
            Effect::Marked => "Marked",
            Effect::Strength => "Strength",
            Effect::Defense => "Defense",
            Effect::Stunned => "Stunned",
            Effect::Daze => "Daze",
            Effect::Curse => "Shattered Mirror",
            Effect::Regeneration => "Regeneration",
        }
    }

    pub fn color(self) -> &'static str {
        match self {
            Effect::Bleeding => "#e0403a",
            Effect::Infection => "#7fb53c",
            Effect::Oily => "#8a7a5a",
            Effect::Marked => "#f08a24",
            Effect::Strength => "#d9532c",
            Effect::Defense => "#5a9bd8",
            Effect::Stunned => "#d8b33a",
            Effect::Daze => "#a88ad0",
            Effect::Curse => "#9a5cc0",
            Effect::Regeneration => "#4fb877",
        }
    }

    pub fn rules(self) -> &'static str {
        match self {
            Effect::Bleeding => "Lose 1 HP per point at the end of every combat round. Items cannot absorb it.",
            Effect::Infection => "Like Bleeding, but it also grows by 1 every round until treated.",
            Effect::Oily => "+1 blank field per point on this hero's attacks. Fire deals double damage and burns the oil off.",
            Effect::Marked => "Attacks on this hero lose 2 blank fields. Fades by 1 per round.",
            Effect::Strength => "+1 damage per point with every attack. Fades by 1 per round.",
            Effect::Defense => "Lost instead of HP. Gone at the end of the round.",
            Effect::Stunned => "+1 blank field per point on this hero's attacks. Fades by 1 per round.",
            Effect::Daze => "-1 initiative per point. Fades by 1 per round.",
            Effect::Curse => "Curse of the Shattered Mirror: +2 blank fields on this hero's attacks. Fades by 1 per round.",
            Effect::Regeneration => "Heal 1 HP per point at the end of the round. Fades by 1 per round.",
        }
    }
}

/// Points of each effect on one hero, 1 to [`Effects::MAX`]; absent means none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Effects(pub BTreeMap<Effect, i32>);

impl Effects {
    pub const MAX: i32 = 5;

    pub fn get(&self, e: Effect) -> i32 {
        self.0.get(&e).copied().unwrap_or(0)
    }

    pub fn add(&mut self, e: Effect, points: i32) {
        let v = (self.get(e) + points).clamp(0, Self::MAX);
        if v == 0 {
            self.0.remove(&e);
        } else {
            self.0.insert(e, v);
        }
    }

    /// Remove every point, returning how many there were.
    pub fn take(&mut self, e: Effect) -> i32 {
        self.0.remove(&e).unwrap_or(0)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Effect, i32)> + '_ {
        self.0.iter().map(|(e, n)| (*e, *n))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemInstance {
    pub uid: u64,
    pub config_id: String,
    /// Durability left; a broken item (0) is useless until repaired.
    pub uses: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hero {
    pub id: u64,
    pub owner: Side,
    /// Number shown on the banner.
    pub index: u32,
    /// Hero class or creature (`assets/hero_cards/cards/<id>`).
    pub config_id: String,
    pub hp: i32,
    /// Monotonic counter of when this hero entered its current tile.
    pub entry_order: u64,
    /// Left a battle this round, so it gathers nothing.
    #[serde(default)]
    pub retreated: bool,
    #[serde(default)]
    pub items: Vec<ItemInstance>,
}

impl Hero {
    pub fn item(&self, uid: u64) -> Option<&ItemInstance> {
        self.items.iter().find(|i| i.uid == uid)
    }
}

/// A ruin waiting on a tile. Exploring it wakes its guards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuinState {
    pub config_id: String,
    pub explored: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    pub coord: HexCoord,
    pub config_id: String,
    /// Player whose home this is (renders the Palace model).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palace_of: Option<usize>,
    pub nodes: Vec<String>,
    /// Materials piled up here, waiting to be gathered.
    #[serde(default)]
    pub stock: Resources,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruin: Option<RuinState>,
    /// Items lying here; whoever gathers takes them.
    #[serde(default)]
    pub loot: Vec<ItemInstance>,
    #[serde(default)]
    pub heroes: Vec<Hero>,
}

impl Tile {
    pub fn sides(&self) -> Vec<Side> {
        let mut sides: Vec<Side> = self.heroes.iter().map(|h| h.owner).collect();
        sides.sort();
        sides.dedup();
        sides
    }

    pub fn has_hostile_to(&self, side: Side) -> bool {
        self.heroes.iter().any(|h| h.owner != side)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationKind {
    Info,
    Success,
    Warning,
    Invalid,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub id: u64,
    /// `None` = broadcast to every player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<usize>,
    pub kind: NotificationKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Turn,
    Combat,
    Finished,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_pay_and_check() {
        let mut r = Resources { ap: 2, food: 5, ..Default::default() };
        let cost = Resources { ap: 1, food: 3, ..Default::default() };
        assert!(r.can_pay(&cost));
        assert!(r.pay(&cost));
        assert_eq!(r.ap, 1);
        assert_eq!(r.food, 2);
        assert!(!r.can_pay(&Resources { ap: 5, ..Default::default() }));
    }

    #[test]
    fn hex_distance_and_neighbors() {
        let origin = HexCoord::CENTER;
        assert_eq!(origin.distance(HexCoord::new(2, -1)), 2);
        assert!(origin.neighbors().iter().all(|n| n.distance(origin) == 1));
        assert_eq!(HexCoord::from_key("3,-2"), Some(HexCoord::new(3, -2)));
    }

    #[test]
    fn effects_are_capped() {
        let mut e = Effects::default();
        e.add(Effect::Bleeding, 4);
        e.add(Effect::Bleeding, 4);
        assert_eq!(e.get(Effect::Bleeding), Effects::MAX);
        e.add(Effect::Bleeding, -9);
        assert!(e.0.is_empty());
    }

    #[test]
    fn discount_never_negative() {
        let r = Resources { food: 3, wood: 1, ..Default::default() };
        let off = Resources { wood: 2, salt: 3, ..Default::default() };
        assert_eq!(r.discounted(&off), Resources { food: 3, wood: 0, ..Default::default() });
    }
}
