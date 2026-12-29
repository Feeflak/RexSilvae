use std::fmt;

use serde::{Deserialize, Serialize};

/// The six materials of Rex Silvae. Supply is deliberately NOT a material: it is
/// a per-army stock (spec 3.3).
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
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
    Unit,
    Building,
}

impl CardKind {
    pub const ALL: [CardKind; 3] = [CardKind::Action, CardKind::Unit, CardKind::Building];

    pub fn as_str(self) -> &'static str {
        match self {
            CardKind::Action => "action",
            CardKind::Unit => "unit",
            CardKind::Building => "building",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "action" | "actions" => Some(Self::Action),
            "unit" | "units" => Some(Self::Unit),
            "building" | "buildings" => Some(Self::Building),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardInstance {
    pub uid: u64,
    pub config_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UnitClass {
    Melee,
    Ranged,
    Supply,
}

impl UnitClass {
    /// Supply units count as ranged for targeting (spec 5.2).
    pub fn is_ranged(self) -> bool {
        matches!(self, UnitClass::Ranged | UnitClass::Supply)
    }
    pub fn label(self) -> &'static str {
        match self {
            UnitClass::Melee => "melee",
            UnitClass::Ranged => "ranged",
            UnitClass::Supply => "supply",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitInstance {
    pub config_id: String,
    pub hp: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Army {
    pub id: u64,
    pub owner: Side,
    /// Number shown on the banner (e.g. P2-3).
    pub index: u32,
    pub units: Vec<UnitInstance>,
    pub supply_stock: i32,
    /// Monotonic counter of when this army entered its current tile.
    pub entry_order: u64,
    /// Display title for neutral stacks ("Wolf Pack", "Coalition Vanguard").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
}

impl Army {
    pub fn is_alive(&self) -> bool {
        self.units.iter().any(|u| u.hp > 0)
    }

    pub fn label(&self) -> String {
        format!("{}-{}", self.owner, self.index)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildingInstance {
    pub config_id: String,
    pub owner: usize,
    pub built_order: u64,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TileState {
    FaceDown,
    Revealed,
    Integrated(usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    pub coord: HexCoord,
    pub config_id: String,
    pub state: TileState,
    pub nodes: Vec<String>,
    pub armies: Vec<Army>,
    pub buildings: Vec<BuildingInstance>,
    /// Faction whose start tile this is (renders the Palace model).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palace_of: Option<usize>,
}

impl Tile {
    pub fn owner(&self) -> Option<usize> {
        match self.state {
            TileState::Integrated(p) => Some(p),
            _ => None,
        }
    }

    pub fn is_revealed(&self) -> bool {
        self.state != TileState::FaceDown
    }

    pub fn sides(&self) -> Vec<Side> {
        let mut sides: Vec<Side> = self.armies.iter().filter(|a| a.is_alive()).map(|a| a.owner).collect();
        sides.sort();
        sides.dedup();
        sides
    }

    pub fn has_hostile_to(&self, side: Side) -> bool {
        self.armies.iter().any(|a| a.owner != side && a.is_alive())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Strategy {
    Defense,
    Attack { target: u64 },
    Ambush { target: u64 },
    Regroup,
    Retreat { to: HexCoord },
}

impl Strategy {
    pub fn name(self) -> &'static str {
        match self {
            Strategy::Defense => "Defense",
            Strategy::Attack { .. } => "Attack",
            Strategy::Ambush { .. } => "Ambush",
            Strategy::Regroup => "Regroup",
            Strategy::Retreat { .. } => "Retreat",
        }
    }

    pub fn target(self) -> Option<u64> {
        match self {
            Strategy::Attack { target } | Strategy::Ambush { target } => Some(target),
            _ => None,
        }
    }

    /// Supply cost given the army's supply cost (spec 3.3): Ambush = 1.5x and
    /// Defense = 0.5x, both rounded up.
    pub fn supply_cost(self, army_cost: i32) -> i32 {
        let c = army_cost.max(0);
        match self {
            Strategy::Attack { .. } => c,
            Strategy::Defense => (c + 1) / 2,
            Strategy::Ambush { .. } => (c * 3 + 1) / 2,
            Strategy::Regroup | Strategy::Retreat { .. } => 0,
        }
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
    fn ambush_supply_cost_rounds_up() {
        assert_eq!(Strategy::Ambush { target: 0 }.supply_cost(3), 5);
        assert_eq!(Strategy::Defense.supply_cost(3), 2);
        assert_eq!(Strategy::Defense.supply_cost(4), 2);
        assert_eq!(Strategy::Regroup.supply_cost(3), 0);
    }

    #[test]
    fn discount_never_negative() {
        let r = Resources { food: 3, wood: 1, ..Default::default() };
        let off = Resources { wood: 2, salt: 3, ..Default::default() };
        assert_eq!(r.discounted(&off), Resources { food: 3, wood: 0, ..Default::default() });
    }
}
