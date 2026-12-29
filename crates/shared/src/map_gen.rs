use std::collections::BTreeMap;

use rand::Rng;
use rand_chacha::ChaCha8Rng;

use crate::assets::AssetPack;
use crate::hex::{hexes_in_radius, symmetric_start_coords};
use crate::state::Counters;
use crate::types::{Army, HexCoord, Side, Tile, TileState, UnitInstance};

/// Tile configs express `ring` for the default radius-3 board; other radii are
/// normalized so "ring 1 = near the center" keeps its meaning.
pub fn normalized_ring(ring: i32, radius: i32) -> i32 {
    if radius <= 0 || radius == 3 {
        ring
    } else {
        ((ring as f32) * 3.0 / radius as f32).ceil() as i32
    }
}

/// Generate the board. The center is revealed, faction start tiles are revealed,
/// integrated and carry the starting army; every other tile is face-down with its
/// nodes and neutral garrison already placed (hidden from clients until revealed).
pub fn generate_map(
    pack: &AssetPack,
    radius: i32,
    factions: &[String],
    rng: &mut ChaCha8Rng,
    ids: &mut Counters,
) -> BTreeMap<String, Tile> {
    let mut tiles = BTreeMap::new();
    let center = HexCoord::CENTER;
    let starts = symmetric_start_coords(radius, factions.len());

    // Center.
    let center_id = pack.center_tile().cloned().unwrap_or_default();
    let mut center_tile = make_tile(pack, center, &center_id, TileState::Revealed, ids);
    center_tile.palace_of = None;
    tiles.insert(center.key(), center_tile);

    // Faction start tiles.
    for (p, faction_id) in factions.iter().enumerate() {
        let coord = starts[p];
        let faction = &pack.factions[faction_id];
        let mut tile = Tile {
            coord,
            config_id: faction.required.start_tile.clone(),
            state: TileState::Integrated(p),
            nodes: expand_nodes(pack, &faction.required.start_tile),
            armies: vec![],
            buildings: vec![],
            palace_of: Some(p),
        };
        let units = expand_unit_map(pack, &faction.starting_army.units);
        let mut army = Army {
            id: ids.army(),
            owner: Side::Player(p),
            index: 1,
            units,
            supply_stock: 0,
            entry_order: ids.entry(),
            title: String::new(),
        };
        army.supply_stock = match faction.starting_army.supply {
            0 => starting_supply(&army, pack),
            set => set,
        };
        tile.armies.push(army);
        tiles.insert(coord.key(), tile);
    }

    // Everything else.
    for coord in hexes_in_radius(radius) {
        if tiles.contains_key(&coord.key()) {
            continue;
        }
        let ring = normalized_ring(coord.ring(), radius);
        let config_id = pick_tile(pack, ring, rng);
        let tile = make_tile(pack, coord, &config_id, TileState::FaceDown, ids);
        tiles.insert(coord.key(), tile);
    }
    tiles
}

fn make_tile(pack: &AssetPack, coord: HexCoord, config_id: &str, state: TileState, ids: &mut Counters) -> Tile {
    let mut tile = Tile {
        coord,
        config_id: config_id.to_string(),
        state,
        nodes: expand_nodes(pack, config_id),
        armies: vec![],
        buildings: vec![],
        palace_of: None,
    };
    if let Some(cfg) = pack.tiles.get(config_id) {
        for (stack, count) in &cfg.neutrals {
            if let Some(army) = neutral_army(pack, stack, *count, ids) {
                tile.armies.push(army);
            }
        }
    }
    tile
}

fn expand_nodes(pack: &AssetPack, tile_id: &str) -> Vec<String> {
    pack.tiles
        .get(tile_id)
        .map(|t| {
            t.nodes
                .iter()
                .flat_map(|(id, n)| std::iter::repeat_n(id.clone(), (*n).max(0) as usize))
                .collect()
        })
        .unwrap_or_default()
}

/// Build a neutral army from either a neutral stack id or a single unit id,
/// repeated `count` times. It follows the same supply rules as players' armies.
pub fn neutral_army(pack: &AssetPack, id: &str, count: i32, ids: &mut Counters) -> Option<Army> {
    let units = expand_units(pack, id, count);
    if units.is_empty() {
        return None;
    }
    let title = pack
        .neutral_armies
        .get(id)
        .map(|n| n.required.title.clone())
        .filter(|t| !t.is_empty())
        .or_else(|| pack.unit(id).map(|u| u.required.title.clone()))
        .unwrap_or_else(|| id.to_string());
    let mut army = Army {
        id: ids.army(),
        owner: Side::Neutral,
        index: ids.neutral_index(),
        units,
        supply_stock: 0,
        entry_order: ids.entry(),
        title,
    };
    army.supply_stock = starting_supply(&army, pack);
    Some(army)
}

/// Supply values of the living units.
fn supply_values<'a>(army: &'a Army, pack: &'a AssetPack) -> impl Iterator<Item = i32> + 'a {
    army.units.iter().filter(|u| u.hp > 0).filter_map(|u| pack.unit(&u.config_id)).map(|c| c.stats.supply)
}

/// Supply the army gains every round: its units' positive values.
pub fn army_supply_income(army: &Army, pack: &AssetPack) -> i32 {
    supply_values(army, pack).filter(|s| *s > 0).sum()
}

/// Supply consumed by one Attack/Defense: its units' negative values.
pub fn army_supply_cost(army: &Army, pack: &AssetPack) -> i32 {
    -supply_values(army, pack).filter(|s| *s < 0).sum::<i32>()
}

/// Stock of a newly formed army: enough for two attacks.
pub fn starting_supply(army: &Army, pack: &AssetPack) -> i32 {
    (army_supply_cost(army, pack) * 2).min(pack.rules.supply.max_stock)
}

/// Add to an army's stock, up to the maximum. Never takes supply away.
pub fn add_supply(army: &mut Army, amount: i32, pack: &AssetPack) {
    let cap = pack.rules.supply.max_stock.max(army.supply_stock);
    army.supply_stock = (army.supply_stock + amount).min(cap);
}

/// Expand either a neutral stack id or a single unit id, `stacks` times.
pub fn expand_units(pack: &AssetPack, id: &str, stacks: i32) -> Vec<UnitInstance> {
    let mut out = Vec::new();
    for _ in 0..stacks.max(0) {
        if let Some(stack) = pack.neutral_armies.get(id) {
            out.extend(expand_unit_map(pack, &stack.units));
        } else if let Some(unit) = pack.unit(id) {
            out.push(UnitInstance { config_id: id.to_string(), hp: unit.stats.hp });
        }
    }
    out
}

pub fn expand_unit_map(pack: &AssetPack, units: &BTreeMap<String, i32>) -> Vec<UnitInstance> {
    let mut out = Vec::new();
    for (unit_id, count) in units {
        if let Some(cfg) = pack.unit(unit_id) {
            for _ in 0..(*count).max(0) {
                out.push(UnitInstance { config_id: unit_id.clone(), hp: cfg.stats.hp });
            }
        }
    }
    out
}

fn pick_tile(pack: &AssetPack, ring: i32, rng: &mut ChaCha8Rng) -> String {
    let eligible: Vec<(&String, i32)> = pack
        .tiles
        .iter()
        .filter(|(_, t)| !t.required.start_tile && !t.required.center && t.required.ring_contains(ring))
        .map(|(id, t)| (id, t.required.weight.max(1)))
        .collect();
    let pool: Vec<(&String, i32)> = if eligible.is_empty() {
        pack.tiles
            .iter()
            .filter(|(_, t)| !t.required.start_tile && !t.required.center)
            .map(|(id, t)| (id, t.required.weight.max(1)))
            .collect()
    } else {
        eligible
    };
    let total: i32 = pool.iter().map(|(_, w)| *w).sum();
    if total <= 0 {
        return pack.tiles.keys().next().cloned().unwrap_or_default();
    }
    let mut roll = rng.gen_range(0..total);
    for (id, w) in &pool {
        if roll < *w {
            return (*id).clone();
        }
        roll -= w;
    }
    pool[0].0.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    #[test]
    fn generates_full_map() {
        let pack = crate::state::load_default_assets().expect("default assets should load");
        let factions: Vec<String> = pack.factions.keys().take(2).cloned().collect();
        let mut rng = ChaCha8Rng::seed_from_u64(42);
        let mut ids = Counters::default();
        let tiles = generate_map(&pack, 3, &factions, &mut rng, &mut ids);
        assert_eq!(tiles.len(), 37);
        assert_eq!(tiles[&HexCoord::CENTER.key()].state, TileState::Revealed);
        let owned: Vec<_> = tiles.values().filter(|t| t.owner().is_some()).collect();
        assert_eq!(owned.len(), 2);
        for t in owned {
            assert_eq!(t.coord.ring(), 3);
            assert_eq!(t.armies.len(), 1);
        }
        // Inner tiles are richer: compare average node count ring 1 vs ring 3.
        let avg = |r: i32| {
            let ts: Vec<_> = tiles.values().filter(|t| t.coord.ring() == r && t.palace_of.is_none()).collect();
            ts.iter().map(|t| t.nodes.len()).sum::<usize>() as f32 / ts.len() as f32
        };
        assert!(avg(1) >= avg(3), "inner ring should be at least as rich");
    }
}
