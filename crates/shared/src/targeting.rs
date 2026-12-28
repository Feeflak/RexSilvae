//! Target legality, shared by the server (validation) and the client
//! (flashing only valid targets, spec 11.3). Works on the plain tile map so the
//! client can run it on its filtered `GameView`.

use std::collections::{BTreeMap, VecDeque};

use crate::assets::{AssetPack, TileTarget};
use crate::types::{Army, HexCoord, Side, Tile, TileState};

pub type Tiles = BTreeMap<String, Tile>;

fn get(tiles: &Tiles, c: HexCoord) -> Option<&Tile> {
    tiles.get(&c.key())
}

pub fn find_army(tiles: &Tiles, army_id: u64) -> Option<(&Tile, &Army)> {
    tiles.values().find_map(|t| t.armies.iter().find(|a| a.id == army_id).map(|a| (t, a)))
}

/// All living armies of player `p`.
pub fn own_armies(tiles: &Tiles, p: usize) -> Vec<(u64, HexCoord)> {
    tiles
        .values()
        .flat_map(|t| t.armies.iter().filter(|a| a.owner == Side::Player(p) && a.is_alive()).map(move |a| (a.id, t.coord)))
        .collect()
}

/// Own armies standing on own integrated land (where market recruits arrive).
pub fn armies_on_own_land(tiles: &Tiles, p: usize) -> Vec<(u64, HexCoord)> {
    own_armies(tiles, p).into_iter().filter(|(_, c)| get(tiles, *c).is_some_and(|t| t.owner() == Some(p))).collect()
}

/// Revealed tiles reachable within `steps` moves through revealed tiles.
pub fn move_destinations(tiles: &Tiles, army_id: u64, steps: i32) -> Vec<HexCoord> {
    let Some((start, _)) = find_army(tiles, army_id) else { return vec![] };
    let start = start.coord;
    let mut seen: BTreeMap<HexCoord, i32> = BTreeMap::new();
    let mut queue = VecDeque::new();
    seen.insert(start, 0);
    queue.push_back(start);
    while let Some(c) = queue.pop_front() {
        let d = seen[&c];
        if d >= steps {
            continue;
        }
        for n in c.neighbors() {
            if seen.contains_key(&n) {
                continue;
            }
            if get(tiles, n).is_some_and(|t| t.is_revealed()) {
                seen.insert(n, d + 1);
                queue.push_back(n);
            }
        }
    }
    seen.into_keys().filter(|c| *c != start).collect()
}

/// Face-down tiles within `reach` of your land or any of your armies.
pub fn explore_targets(tiles: &Tiles, p: usize, reach: i32) -> Vec<HexCoord> {
    let anchors: Vec<HexCoord> = tiles
        .values()
        .filter(|t| t.owner() == Some(p) || t.armies.iter().any(|a| a.owner == Side::Player(p) && a.is_alive()))
        .map(|t| t.coord)
        .collect();
    tiles
        .values()
        .filter(|t| t.state == TileState::FaceDown)
        .filter(|t| anchors.iter().any(|a| a.distance(t.coord) <= reach.max(1)))
        .map(|t| t.coord)
        .collect()
}

/// Revealed tiles you could integrate: not yours, integrable, free of any other
/// living army, and adjacent to your land or occupied by your army (spec 4.2).
pub fn integrate_targets(tiles: &Tiles, p: usize, assets: &AssetPack) -> Vec<HexCoord> {
    tiles
        .values()
        .filter(|t| t.is_revealed() && t.owner() != Some(p))
        .filter(|t| assets.tiles.get(&t.config_id).is_none_or(|c| c.required.integrable))
        .filter(|t| !t.has_hostile_to(Side::Player(p)))
        .filter(|t| {
            let mine_here = t.armies.iter().any(|a| a.owner == Side::Player(p) && a.is_alive());
            let adjacent = t.coord.neighbors().iter().any(|n| get(tiles, *n).is_some_and(|nt| nt.owner() == Some(p)));
            mine_here || adjacent
        })
        .map(|t| t.coord)
        .collect()
}

pub fn own_tiles(tiles: &Tiles, p: usize) -> Vec<HexCoord> {
    tiles.values().filter(|t| t.owner() == Some(p)).map(|t| t.coord).collect()
}

/// Own tiles with a free building slot.
pub fn build_targets(tiles: &Tiles, p: usize, assets: &AssetPack) -> Vec<HexCoord> {
    tiles
        .values()
        .filter(|t| t.owner() == Some(p))
        .filter(|t| {
            let slots = assets
                .tiles
                .get(&t.config_id)
                .and_then(|c| c.required.building_slots)
                .unwrap_or(assets.rules.settings.building_slots);
            t.buildings.len() < slots
        })
        .map(|t| t.coord)
        .collect()
}

/// Valid tiles for a target kind (army needed for MoveDestination).
pub fn tile_targets(tiles: &Tiles, p: usize, kind: TileTarget, army: Option<u64>, reach: i32, assets: &AssetPack) -> Vec<HexCoord> {
    match kind {
        TileTarget::MoveDestination => army.map(|a| move_destinations(tiles, a, reach)).unwrap_or_default(),
        TileTarget::Explore => explore_targets(tiles, p, reach),
        TileTarget::Integrate => integrate_targets(tiles, p, assets),
        TileTarget::Build => build_targets(tiles, p, assets),
        TileTarget::OwnTile => own_tiles(tiles, p),
    }
}

/// Adjacent revealed tiles with no hostile living army — legal retreat targets.
pub fn retreat_targets(tiles: &Tiles, side: Side, from: HexCoord) -> Vec<HexCoord> {
    from.neighbors()
        .into_iter()
        .filter(|n| get(tiles, *n).is_some_and(|t| t.is_revealed() && !t.has_hostile_to(side)))
        .collect()
}
