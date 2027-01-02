use std::collections::BTreeMap;

use rand::Rng;
use rand_chacha::ChaCha8Rng;

use crate::assets::AssetPack;
use crate::hex::{hexes_in_radius, symmetric_start_coords};
use crate::state::{Counters, shuffle};
use crate::types::{Hero, HexCoord, ItemInstance, RuinState, Side, Tile};

/// Tile configs express `ring` for the default radius-3 board; other radii are
/// normalized so "ring 1 = near the center" keeps its meaning.
pub fn normalized_ring(ring: i32, radius: i32) -> i32 {
    if radius <= 0 || radius == 3 {
        ring
    } else {
        ((ring as f32) * 3.0 / radius as f32).ceil() as i32
    }
}

/// Generate the board, fully visible from the start. Players' first heroes wait
/// on their home tiles and ruins are scattered over the rest of the map.
pub fn generate_map(pack: &AssetPack, radius: i32, factions: &[String], classes: &[String], rng: &mut ChaCha8Rng, ids: &mut Counters) -> BTreeMap<String, Tile> {
    let mut tiles = BTreeMap::new();
    let center = HexCoord::CENTER;
    let mut center_tile = make_tile(pack, center, &pack.center_tile().cloned().unwrap_or_default());
    if let Some(cfg) = pack.tiles.get(&center_tile.config_id) {
        center_tile.heroes = spawn_neutrals(pack, &cfg.guards, ids);
    }
    tiles.insert(center.key(), center_tile);

    let starts = symmetric_start_coords(radius, factions.len());
    for (p, faction) in factions.iter().enumerate() {
        let mut tile = make_tile(pack, starts[p], &pack.factions[faction].required.start_tile);
        tile.palace_of = Some(p);
        tile.heroes.push(starting_hero(pack, &classes[p], p, 1, ids));
        tiles.insert(starts[p].key(), tile);
    }

    for coord in hexes_in_radius(radius) {
        if tiles.contains_key(&coord.key()) {
            continue;
        }
        let config_id = pick_tile(pack, normalized_ring(coord.ring(), radius), rng);
        let mut tile = make_tile(pack, coord, &config_id);
        if let Some(cfg) = pack.tiles.get(&config_id) {
            tile.heroes = spawn_neutrals(pack, &cfg.guards, ids);
        }
        tiles.insert(coord.key(), tile);
    }
    place_ruins(pack, radius, &mut tiles, rng);
    tiles
}

/// Level 2 ruins lie in the inner half of the map, level 1 ruins outside it.
fn place_ruins(pack: &AssetPack, radius: i32, tiles: &mut BTreeMap<String, Tile>, rng: &mut ChaCha8Rng) {
    // The counts are for a radius-3 map; bigger maps get proportionally more.
    let scale = |n: usize| (n * tiles_in(radius)).div_ceil(tiles_in(3));
    for (level, count) in [(2, scale(pack.rules.ruins.level_2)), (1, scale(pack.rules.ruins.level_1))] {
        let pool: Vec<(&String, i32)> = pack.ruins.iter().filter(|(_, r)| r.required.level == level).map(|(id, r)| (id, r.required.weight)).collect();
        let mut free: Vec<String> = tiles
            .iter()
            .filter(|(_, t)| t.palace_of.is_none() && t.ruin.is_none() && t.coord != HexCoord::CENTER)
            .filter(|(_, t)| (normalized_ring(t.coord.ring(), radius) <= if level == 2 { 1 } else { 3 }) && (level == 2 || t.coord.ring() > 1))
            .map(|(k, _)| k.clone())
            .collect();
        shuffle(&mut free, rng);
        for key in free.into_iter().take(count) {
            let Some(id) = pick_weighted(&pool, rng) else { break };
            tiles.get_mut(&key).unwrap().ruin = Some(RuinState { config_id: id, explored: false });
        }
    }
}

fn tiles_in(radius: i32) -> usize {
    (3 * radius * (radius + 1) + 1) as usize
}

fn make_tile(pack: &AssetPack, coord: HexCoord, config_id: &str) -> Tile {
    let nodes = pack.tiles.get(config_id).map(|t| expand(&t.nodes)).unwrap_or_default();
    Tile {
        coord,
        config_id: config_id.to_string(),
        palace_of: None,
        stock: pack.production(&nodes).scaled(pack.rules.economy.starting_rounds),
        nodes,
        ruin: None,
        loot: vec![],
        heroes: vec![],
    }
}

/// `{ a = 2, b = 1 }` as `[a, a, b]`.
pub fn expand(counts: &BTreeMap<String, i32>) -> Vec<String> {
    counts.iter().flat_map(|(id, n)| std::iter::repeat_n(id.clone(), (*n).max(0) as usize)).collect()
}

pub fn new_item(pack: &AssetPack, id: &str, ids: &mut Counters) -> ItemInstance {
    ItemInstance { uid: ids.uid(), config_id: id.to_string(), uses: pack.item(id).map(|i| i.required.uses).unwrap_or(1) }
}

/// A hero without items.
pub fn new_hero(pack: &AssetPack, id: &str, owner: Side, index: u32, ids: &mut Counters) -> Hero {
    Hero {
        id: ids.hero(),
        owner,
        index,
        config_id: id.to_string(),
        hp: pack.hero(id).map(|h| h.stats.hp).unwrap_or(1),
        entry_order: ids.entry(),
        retreated: false,
        items: vec![],
    }
}

/// A player's first hero, carrying the basic items of its class.
pub fn starting_hero(pack: &AssetPack, class: &str, player: usize, index: u32, ids: &mut Counters) -> Hero {
    let mut hero = new_hero(pack, class, Side::Player(player), index, ids);
    for item in pack.hero(class).map(|h| h.starting_items.as_slice()).unwrap_or_default() {
        hero.items.push(new_item(pack, item, ids));
    }
    hero.hp = crate::combat::stats(&hero, pack).hp;
    hero
}

/// Neutral creatures from a `{ pack or creature = count }` table.
pub fn spawn_neutrals(pack: &AssetPack, groups: &BTreeMap<String, i32>, ids: &mut Counters) -> Vec<Hero> {
    let mut out = Vec::new();
    for id in expand(groups) {
        let members = match pack.packs.get(&id) {
            Some(p) => expand(&p.heroes),
            None => vec![id],
        };
        for m in members {
            let index = ids.neutral_index();
            out.push(new_hero(pack, &m, Side::Neutral, index, ids));
        }
    }
    out
}

pub fn pick_weighted(pool: &[(&String, i32)], rng: &mut ChaCha8Rng) -> Option<String> {
    let total: i32 = pool.iter().map(|(_, w)| (*w).max(1)).sum();
    if total <= 0 {
        return None;
    }
    let mut roll = rng.gen_range(0..total);
    for (id, w) in pool {
        if roll < (*w).max(1) {
            return Some((*id).clone());
        }
        roll -= (*w).max(1);
    }
    None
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
    pick_weighted(&pool, rng).unwrap_or_default()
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
        let classes = vec!["berserk".to_string(), "rogue".to_string()];
        let tiles = generate_map(&pack, 3, &factions, &classes, &mut rng, &mut ids);
        assert_eq!(tiles.len(), 37);
        let homes: Vec<_> = tiles.values().filter(|t| t.palace_of.is_some()).collect();
        assert_eq!(homes.len(), 2);
        for t in homes {
            assert_eq!(t.coord.ring(), 3);
            assert_eq!(t.heroes.len(), 1);
            assert!(t.heroes[0].items.len() >= 4, "the first hero is equipped");
        }
        for level in [1, 2] {
            let n = tiles.values().filter_map(|t| t.ruin.as_ref()).filter(|r| pack.ruins[&r.config_id].required.level == level).count();
            assert_eq!(n, if level == 1 { pack.rules.ruins.level_1 } else { pack.rules.ruins.level_2 });
        }
        // Most tiles yield only a little food or wood.
        let plain = tiles.values().filter(|t| {
            let p = pack.production(&t.nodes);
            p.metal == 0 && p.salt == 0 && p.total() <= 3
        });
        assert!(plain.count() > 18);
    }
}
