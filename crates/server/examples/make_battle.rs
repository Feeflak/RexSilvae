//! Dev helper: write a saved game that is mid-battle, for testing the combat UI.
//!   cargo run -p rexsilvae-server --example make_battle -- data/lobby_TEST.toml [solo]
//! With `solo`, Alice is alone and also commands the enemy.
use rexsilvae_shared::map_gen::{spawn_neutrals, starting_hero};
use rexsilvae_shared::state::{GameState, Settings, load_default_assets};

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "data/lobby_TEST.toml".into());
    let assets = load_default_assets().expect("assets");
    let players = if std::env::args().nth(2).as_deref() == Some("solo") { 1 } else { 2 };
    let take = |list: [&str; 2]| list[..players].iter().map(|s| s.to_string()).collect();
    let (names, factions, classes) = (take(["Alice", "Bob"]), take(["mole_guild", "cat_republic"]), take(["berserk", "paladin"]));
    let mut s = GameState::new(Settings::from_rules(&assets), names, factions, classes, &assets, 7);
    // Alice's hero and two friends meet a Coalition patrol next to home.
    let home = s.tiles.values().find(|t| t.palace_of == Some(0)).unwrap().coord;
    let target = home.neighbors().into_iter().find(|c| s.tile(*c).is_some()).unwrap();
    let guards = spawn_neutrals(&assets, &[("coalition_patrol".to_string(), 1)].into(), &mut s.ids);
    let mut party = std::mem::take(&mut s.tile_mut(home).unwrap().heroes);
    party.push(starting_hero(&assets, "rogue", 0, 2, &mut s.ids));
    party.push(starting_hero(&assets, "blood_occultist", 0, 3, &mut s.ids));
    let t = s.tile_mut(target).unwrap();
    t.heroes = guards;
    t.heroes.extend(party);
    s.begin_combat(&assets);
    s.save_file(std::path::Path::new(&path)).unwrap();
    println!("wrote {path}: battle at {target}");
}
