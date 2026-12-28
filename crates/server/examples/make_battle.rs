//! Dev helper: write a saved game that is mid-battle, for testing the combat UI.
//!   cargo run -p rexsilvae-server --example make_battle -- data/lobby_TEST.toml
use rexsilvae_shared::state::{GameState, Settings, load_default_assets};
use rexsilvae_shared::types::{HexCoord, Side, TileState};

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "data/lobby_TEST.toml".into());
    let assets = load_default_assets().expect("assets");
    let mut s = GameState::new(Settings::from_rules(&assets), vec!["Alice".into(), "Bob".into()], vec!["mole_guild".into(), "cat_republic".into()], &assets, 7);
    // March Alice's starting army onto a revealed tile held by a Coalition patrol.
    let home = s.tiles.values().find(|t| t.owner() == Some(0)).unwrap().coord;
    let target = home.neighbors().into_iter().find(|c| s.tile(*c).is_some()).unwrap();
    let mut army = s.tile_mut(home).unwrap().armies.remove(0);
    army.entry_order = s.ids.entry();
    let patrol = rexsilvae_shared::map_gen::neutral_army(&assets, "coalition_patrol", 1, &mut s.ids).unwrap();
    let t = s.tile_mut(target).unwrap();
    t.state = TileState::Revealed;
    t.armies.clear();
    t.armies.push(patrol);
    t.armies.push(army);
    let _ = (HexCoord::CENTER, Side::Neutral);
    s.begin_combat(&assets);
    s.save_file(std::path::Path::new(&path)).unwrap();
    println!("wrote {path}: battle at {target}");
}
