//! Target legality, shared by the server (validation) and the client
//! (flashing only valid targets, spec 11.3). Works on the plain tile map so the
//! client can run it on its filtered `GameView`.

use std::collections::{BTreeMap, VecDeque};

use crate::assets::{AssetPack, EffectSpec, TileTarget};
use crate::types::{Hero, HexCoord, ItemInstance, Resources, Side, Tile};

pub type Tiles = BTreeMap<String, Tile>;

pub fn find_hero(tiles: &Tiles, hero: u64) -> Option<(&Tile, &Hero)> {
    tiles.values().find_map(|t| t.heroes.iter().find(|h| h.id == hero).map(|h| (t, h)))
}

/// All heroes of player `p`, in the order they joined.
pub fn own_heroes(tiles: &Tiles, p: usize) -> Vec<(u64, HexCoord)> {
    let mut out: Vec<_> =
        tiles.values().flat_map(|t| t.heroes.iter().filter(|h| h.owner == Side::Player(p)).map(move |h| (h.id, t.coord))).collect();
    out.sort();
    out
}

/// Heroes of player `p` a card may be used on. Gathering needs a tile free of
/// enemies.
pub fn hero_targets(tiles: &Tiles, p: usize, effect: &EffectSpec) -> Vec<u64> {
    let free = |c: HexCoord| tiles.get(&c.key()).is_some_and(|t| !t.has_hostile_to(Side::Player(p)));
    own_heroes(tiles, p).into_iter().filter(|(_, c)| !effect.gather || free(*c)).map(|(h, _)| h).collect()
}

/// Worn or broken items of player `p`, carried or in the stash, that a card
/// can mend, with what that costs.
pub fn repair_targets(tiles: &Tiles, p: usize, stash: &[ItemInstance], discount: &Resources, assets: &AssetPack) -> Vec<(u64, Resources)> {
    let carried = tiles.values().flat_map(|t| &t.heroes).filter(|h| h.owner == Side::Player(p)).flat_map(|h| &h.items);
    carried
        .chain(stash)
        .filter_map(|i| {
            let cfg = assets.item(&i.config_id).filter(|c| i.uses < c.required.uses)?;
            Some((i.uid, cfg.repair_cost(discount)?))
        })
        .collect()
}

/// Tiles reachable within `steps` moves.
pub fn move_destinations(tiles: &Tiles, hero: u64, steps: i32) -> Vec<HexCoord> {
    let Some((start, _)) = find_hero(tiles, hero) else { return vec![] };
    let start = start.coord;
    let mut seen: BTreeMap<HexCoord, i32> = BTreeMap::from([(start, 0)]);
    let mut queue = VecDeque::from([start]);
    while let Some(c) = queue.pop_front() {
        let d = seen[&c];
        if d >= steps {
            continue;
        }
        for n in c.neighbors() {
            if !seen.contains_key(&n) && tiles.contains_key(&n.key()) {
                seen.insert(n, d + 1);
                queue.push_back(n);
            }
        }
    }
    seen.into_keys().filter(|c| *c != start).collect()
}

/// Valid tiles for a target kind (`hero` is needed for MoveDestination).
pub fn tile_targets(tiles: &Tiles, p: usize, kind: TileTarget, hero: Option<u64>, reach: i32) -> Vec<HexCoord> {
    let mine = |t: &&Tile| t.heroes.iter().any(|h| h.owner == Side::Player(p));
    match kind {
        TileTarget::MoveDestination => hero.map(|h| move_destinations(tiles, h, reach)).unwrap_or_default(),
        TileTarget::Ruin => {
            tiles.values().filter(mine).filter(|t| t.ruin.as_ref().is_some_and(|r| !r.explored)).map(|t| t.coord).collect()
        }
        TileTarget::HeroTile => tiles.values().filter(mine).filter(|t| !t.has_hostile_to(Side::Player(p))).map(|t| t.coord).collect(),
    }
}

/// Adjacent tiles without enemies — legal retreat targets.
pub fn retreat_targets(tiles: &Tiles, side: Side, from: HexCoord) -> Vec<HexCoord> {
    from.neighbors().into_iter().filter(|n| tiles.get(&n.key()).is_some_and(|t| !t.has_hostile_to(side))).collect()
}
