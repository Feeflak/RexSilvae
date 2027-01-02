//! Balance report from simulated play. Not a pass/fail test:
//!   cargo test -p rexsilvae-shared --test balance -- --ignored --nocapture
mod bots;

use bots::*;
use rexsilvae_shared::assets::AssetPack;
use rexsilvae_shared::map_gen::{spawn_neutrals, starting_hero};
use rexsilvae_shared::targeting::own_heroes;
use rexsilvae_shared::types::{HexCoord, Phase, Side};

const FIGHTS: u64 = 300;

struct Outcome {
    won: f32,
    died: f32,
    rounds: f32,
    durability: f32,
}

fn fight(a: &AssetPack, team: &[&str], enemy: impl Fn(&mut rexsilvae_shared::state::GameState) -> Vec<rexsilvae_shared::types::Hero>) -> Outcome {
    let mut o = Outcome { won: 0.0, died: 0.0, rounds: 0.0, durability: 0.0 };
    for seed in 0..FIGHTS {
        let mut s = new_game(&["mole_guild", "raccoons", "zombie_fungus"], seed);
        for t in s.tiles.values_mut() {
            t.heroes.clear();
        }
        let at = HexCoord::new(1, 0);
        let foes = enemy(&mut s);
        s.tile_mut(at).unwrap().heroes.extend(foes);
        let heroes: Vec<_> = team.iter().map(|c| starting_hero(a, c, 0, 1, &mut s.ids)).collect();
        let ids: Vec<u64> = heroes.iter().map(|h| h.id).collect();
        let full: i32 = heroes.iter().flat_map(|h| &h.items).map(|i| i.uses).sum();
        s.tile_mut(at).unwrap().heroes.extend(heroes);
        s.begin_combat(a);
        o.rounds += run_combat(&mut s, a) as f32;
        let alive: Vec<_> = ids.iter().filter_map(|i| s.hero(*i)).collect();
        o.died += (ids.len() - alive.len()) as f32 / ids.len() as f32;
        o.won += f32::from(s.tile(at).unwrap().heroes.iter().any(|h| ids.contains(&h.id)));
        let left: i32 = alive.iter().flat_map(|h| &h.items).map(|i| i.uses).sum();
        o.durability += left as f32 / full as f32;
    }
    let n = FIGHTS as f32;
    Outcome { won: o.won / n * 100.0, died: o.died / n * 100.0, rounds: o.rounds / n, durability: o.durability / n * 100.0 }
}

#[test]
#[ignore]
fn report() {
    let a = assets();
    println!("\nStarting heroes against guards: won% / heroes lost% / combat rounds / durability left%");
    for pack in a.packs.keys() {
        let foes = |s: &mut rexsilvae_shared::state::GameState| spawn_neutrals(&a, &[(pack.clone(), 1)].into(), &mut s.ids);
        print!("{pack:>18}");
        for c in CLASSES {
            let o = fight(&a, &[c], foes);
            print!(" | {:.6} {:>3.0} {:>3.0} {:>4.1} {:>3.0}", c, o.won, o.died, o.rounds, o.durability);
        }
        let o = fight(&a, &["paladin", "berserk"], foes);
        println!(" | pal+ber {:>3.0} {:>3.0} {:>4.1} {:>3.0}", o.won, o.died, o.rounds, o.durability);
    }
    println!("\nClass duels: row's win% (rounds)");
    for x in CLASSES {
        print!("{x:>16}");
        for y in CLASSES {
            let o = fight(&a, &[x], |s| vec![starting_hero(&a, y, 1, 1, &mut s.ids)]);
            print!(" | {y:.6} {:>3.0} ({:>4.1})", o.won, o.rounds);
        }
        println!();
    }
    economy(&a);
    println!("\nWhole games, 4 bots, up to 15 rounds");
    let factions = ["raccoons", "zombie_fungus", "cat_republic", "mole_guild"];
    let (mut points, mut finished, mut rounds) = ([0u32; 4], 0, 0);
    let mut wealth = [0i32; 4];
    let mut heroes = [0usize; 4];
    for seed in 0..60 {
        let s = play_game(&factions, seed, 15, &a);
        finished += u32::from(s.phase == Phase::Finished);
        rounds += s.round;
        for p in 0..4 {
            points[p] += s.players[p].win_points;
            wealth[p] += s.players[p].resources.total();
            heroes[p] += own_heroes(&s.tiles, p).len();
        }
        let _ = Side::Neutral;
    }
    println!("finished {finished}/60, average last round {:.1}", rounds as f32 / 60.0);
    for p in 0..4 {
        println!("{:>14}: {:.1} points, {:.0} unspent materials, {:.1} heroes", factions[p], points[p] as f32 / 60.0, wealth[p] as f32 / 60.0, heroes[p] as f32 / 60.0);
    }
}

/// Average unspent materials and heroes per player as the game goes on.
fn economy(a: &AssetPack) {
    println!("\nAfter N rounds: unspent food/wood/metal/steel/salt, heroes, items carried");
    for rounds in [2, 4, 6, 9, 12] {
        let (mut r, mut heroes, mut items) = (rexsilvae_shared::types::Resources::default(), 0, 0);
        for seed in 0..40 {
            let s = play_game(&["raccoons", "zombie_fungus", "cat_republic", "mole_guild"], seed, rounds, a);
            for p in 0..4 {
                r.add_all(&s.players[p].resources);
                let mine = own_heroes(&s.tiles, p);
                heroes += mine.len();
                items += mine.iter().map(|(h, _)| s.hero(*h).unwrap().items.len()).sum::<usize>();
            }
        }
        let n = 160.0;
        let m = [r.food, r.wood, r.metal, r.steel, r.salt].map(|v| format!("{:.1}", v as f32 / n)).join(" / ");
        println!("{rounds:>3}: {m}   {:.1} heroes, {:.1} items", heroes as f32 / n, items as f32 / n);
    }
}

#[test]
#[ignore]
fn economy_report() {
    economy(&assets());
}
