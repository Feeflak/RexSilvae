//! Table stations made of real 3D cards: the Market (three rows, deck pile on
//! the left, discard pile on the right), your Deck, and the Army plates.

use bevy::prelude::*;
use rexsilvae_shared::assets::{CardPick, TileTarget};
use rexsilvae_shared::map_gen::army_supply_cost;
use rexsilvae_shared::state::GameView;
use rexsilvae_shared::types::{Army, CardKind, Side, TileState, UnitClass};

use crate::board::WorldLabel;
use crate::camera::station_pos;
use crate::card3d::{Card3d, CardAssets, CardKey, CardTextures, GlowState, H, Spawn3d, W, pile_height};
use crate::play::{Play, Step, affordable, compute_step, valid_armies};
use crate::theme::*;
use crate::{Client, Screen, UiAction, View};

pub struct StationsPlugin;

impl Plugin for StationsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, build_stations.run_if(in_state(Screen::Game)))
            .add_systems(OnExit(Screen::Game), |mut c: Commands, q: Query<Entity, Or<(With<StationRoot>, With<StationLabel>)>>| {
                for e in &q {
                    c.entity(e).despawn();
                }
            });
    }
}

#[derive(Component)]
struct StationRoot(View);

#[derive(Component)]
struct StationLabel(View);

const TABLE_Y: f32 = 0.02;

/// Layout of `market_background.png`, in world units (1000 SVG units each),
/// relative to the market station.
pub mod market_mat {
    use bevy::math::Vec2;

    pub const SIZE: Vec2 = Vec2::new(10.445, 5.807);
    pub const DECK_X: f32 = -4.355;
    pub const FIRST_SLOT_X: f32 = -2.77;
    pub const SLOT_STEP: f32 = 1.385;
    pub const SLOTS: usize = 5;
    pub const DISCARD_X: f32 = 4.355;
    pub const ROW_STEP: f32 = 1.819;
}

/// Hover behaviour of a table card: rise toward the camera and grow a little.
#[derive(Clone, Copy)]
struct Hover(Vec3, f32);

fn hover_of(t: &rexsilvae_shared::ui_config::TableUi) -> Hover {
    Hover(Vec3::new(0.0, t.hover_lift, t.hover_lift * 0.6), t.hover_scale)
}

fn rest(x: f32, z: f32, y: f32) -> Transform {
    Transform::from_xyz(x, TABLE_Y + y, z)
}

fn table_card(x: f32, z: f32, y: f32, h: Hover, glow: GlowState) -> Card3d {
    Card3d { rest: rest(x, z, y), hover_offset: h.0, hover_scale: h.1, glow, delay: 0.0, spawn_from: None }
}

fn label(commands: &mut Commands, fonts: &Fonts, view: View, pos: Vec3, text: String, color: Color, size: f32) {
    commands.spawn((
        StationLabel(view),
        WorldLabel { pos, views: &[View::Market, View::Deck, View::Army] },
        Node { position_type: PositionType::Absolute, padding: UiRect::axes(px(10), px(3)), border_radius: BorderRadius::all(px(8)), ..default() },
        BackgroundColor(Color::srgba(0.05, 0.07, 0.05, 0.82)),
        GlobalZIndex(-3),
        Pickable::IGNORE,
        Text::new(text),
        font(&fonts.bold, size),
        TextColor(color),
    ));
}

#[allow(clippy::too_many_arguments)]
fn build_stations(
    mut commands: Commands,
    client: Res<Client>,
    play: Res<Play>,
    fonts: Res<Fonts>,
    mut tex: ResMut<CardTextures>,
    mut images: ResMut<Assets<Image>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    ca: Option<Res<CardAssets>>,
    roots: Query<(Entity, &StationRoot)>,
    labels: Query<(Entity, &StationLabel)>,
    mut keys: Local<[String; 3]>,
) {
    let (Some(view), Some(assets), Some(ca)) = (&client.view, &client.assets, ca) else { return };
    let step = play.sel.as_ref().map(|s| compute_step(s, assets, view));
    let res_sig = format!("{:?}", view.players[view.for_player].resources);
    let sel_sig = format!("{:?}|{:?}", step, play.sel.as_ref().map(|s| &s.action));
    let market_key = format!("{:?}|{:?}|{:?}|{res_sig}|{sel_sig}", view.market.hands, view.market.discards, view.market.decks.values().map(|d| d.len()).collect::<Vec<_>>());
    let deck_key = format!("{:?}|{:?}|{:?}|{:?}|{sel_sig}", view.me.deck, view.me.discard.iter().map(|c| c.uid).collect::<Vec<_>>(), view.me.reserved.iter().map(|c| c.uid).collect::<Vec<_>>(), view.me.destroyed.len());
    let army_key = format!(
        "{:?}|{sel_sig}",
        view.tiles.values().filter(|t| t.state != TileState::FaceDown).map(|t| (t.coord, &t.armies)).collect::<Vec<_>>()
    );
    let new_keys = [market_key, deck_key, army_key];
    for (i, v) in [View::Market, View::Deck, View::Army].into_iter().enumerate() {
        if keys[i] == new_keys[i] {
            continue;
        }
        keys[i] = new_keys[i].clone();
        for (e, r) in &roots {
            if r.0 == v {
                commands.entity(e).despawn();
            }
        }
        for (e, l) in &labels {
            if l.0 == v {
                commands.entity(e).despawn();
            }
        }
        let center = station_pos(v);
        let mut sp = Spawn3d { tex: &mut tex, images: &mut images, mats: &mut mats, ca: &ca };
        let mut new_labels: Vec<(Vec3, String, Color, f32)> = Vec::new();
        commands
            .spawn((StationRoot(v), Transform::from_translation(center), Visibility::default()))
            .with_children(|root| match v {
                View::Market => market(root, &mut sp, view, assets, step),
                View::Deck => deck(root, &mut sp, view, assets, &play, step, &mut new_labels),
                View::Army => armies(root, &mut sp, view, assets, step, &mut new_labels),
                _ => {}
            });
        for (pos, text, color, size) in new_labels {
            label(&mut commands, &fonts, v, center + pos, text, color, size);
        }
    }
}

type Labels = Vec<(Vec3, String, Color, f32)>;

fn market(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, view: &GameView, assets: &rexsilvae_shared::assets::AssetPack, step: Option<Step>) {
    let filter = match step {
        Some(Step::Market(f)) => Some(f),
        _ => None,
    };
    let hv = hover_of(&assets.ui.market);
    for (row, kind) in CardKind::ALL.into_iter().enumerate() {
        let z = (row as f32 - 1.0) * market_mat::ROW_STEP;
        let deck_n = view.market.decks.get(kind.as_str()).map(|d| d.len()).unwrap_or(0);
        // Empty piles are left out: the mat already draws the slot.
        if deck_n > 0 {
            sp.pile(root, kind, deck_n, Vec3::new(market_mat::DECK_X, TABLE_Y, z), ());
        }
        let hand = view.market.hand(kind);
        // More cards than the mat has slots overlap instead of running into the discard.
        let step = spread(hand.len(), market_mat::SLOT_STEP * (market_mat::SLOTS - 1) as f32, market_mat::SLOT_STEP);
        for (i, id) in hand.iter().enumerate() {
            let price = assets.market_price(kind, id).unwrap_or_default();
            let can = filter.is_some_and(|f| f.is_none_or(|k| k == kind)) && affordable(view, &price);
            let glow = if can { GlowState::Flash } else { GlowState::None };
            let x = market_mat::FIRST_SLOT_X + i as f32 * step;
            let key = CardKey { kind, id: id.clone(), price: kind == CardKind::Action };
            sp.card(root, key, table_card(x, z, i as f32 * 0.002, hv, glow), filter.is_some() && !can, (UiAction::Market(kind, i),));
        }
        // Discard pile: top card face up on a stack as tall as the cards below it.
        let Some(discards) = view.market.discards.get(kind.as_str()) else { continue };
        let Some(top) = discards.last() else { continue };
        let mut height = 0.0;
        if discards.len() > 1 {
            sp.pile(root, kind, discards.len() - 1, Vec3::new(market_mat::DISCARD_X, TABLE_Y, z), ());
            height = pile_height(discards.len() - 1);
        }
        let card = table_card(market_mat::DISCARD_X, z, height, hv, GlowState::None);
        sp.card(root, CardKey { kind, id: top.clone(), price: false }, card, true, ());
    }
}

fn spread(n: usize, max_width: f32, max_step: f32) -> f32 {
    if n <= 1 { max_step } else { (max_width / (n - 1) as f32).min(max_step) }
}

fn deck(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, view: &GameView, assets: &rexsilvae_shared::assets::AssetPack, play: &Play, step: Option<Step>, labels: &mut Labels) {
    let cfg = &assets.ui.deck;
    let hv = hover_of(cfg);
    let max_step = W * cfg.card_spacing;
    let destroying = matches!(step, Some(Step::Cards(CardPick::Destroy(_))));
    let left = -6.0;
    let first = left + W * 1.35;
    let width = 10.0;
    // Row 1: the draw pile (left) and what it contains (order stays secret).
    let z0 = -cfg.row_spacing;
    sp.pile(root, CardKind::Action, view.me.deck.len(), Vec3::new(left, TABLE_Y, z0), (UiAction::None,));
    labels.push((Vec3::new(left, 0.5, z0 - H * 0.62), format!("Draw pile · {}", view.me.deck.len()), GOLD, 14.0));
    let s = spread(view.me.deck.len(), width, max_step);
    for (i, id) in view.me.deck.iter().enumerate() {
        let key = CardKey { kind: CardKind::Action, id: id.clone(), price: false };
        sp.card(root, key, table_card(first + i as f32 * s, z0, i as f32 * 0.004, hv, GlowState::None), false, ());
    }
    // Row 2: discard pile cards, pile on the right.
    let z1 = 0.0;
    let s = spread(view.me.discard.len(), width, max_step);
    for (i, c) in view.me.discard.iter().enumerate() {
        let picked = play.sel.as_ref().is_some_and(|s| s.action.cards.contains(&c.uid));
        let glow = if picked { GlowState::Selected } else if destroying { GlowState::Flash } else { GlowState::None };
        let key = CardKey { kind: CardKind::Action, id: c.config_id.clone(), price: false };
        let x = first + i as f32 * s;
        if destroying {
            sp.card(root, key, table_card(x, z1, i as f32 * 0.004, hv, glow), false, (UiAction::PileCard(c.uid),));
        } else {
            sp.card(root, key, table_card(x, z1, i as f32 * 0.004, hv, glow), false, ());
        }
    }
    let pile_x = first + width + W * 1.3;
    sp.pile(root, CardKind::Action, view.me.discard.len(), Vec3::new(pile_x, TABLE_Y, z1), ());
    labels.push((Vec3::new(pile_x, 0.5, z1 - H * 0.62), format!("Discard · {}", view.me.discard.len()), GOLD, 14.0));
    // Row 3: stored (off-hand) and destroyed cards.
    let z2 = cfg.row_spacing;
    labels.push((Vec3::new(left, 0.5, z2 - H * 0.62), format!("Stored {}/{}", view.me.reserved.len(), view.me.reserve_slots), GOLD, 14.0));
    for (i, c) in view.me.reserved.iter().enumerate() {
        let key = CardKey { kind: CardKind::Action, id: c.config_id.clone(), price: false };
        sp.card(root, key, table_card(left + i as f32 * max_step, z2, 0.0, hv, GlowState::None), false, (UiAction::HandCard(c.uid),));
    }
    if !view.me.destroyed.is_empty() {
        let dx = left + 4.0;
        labels.push((Vec3::new(dx, 0.5, z2 - H * 0.62), format!("Destroyed · {}", view.me.destroyed.len()), MUTED, 13.0));
        let s = spread(view.me.destroyed.len(), 6.0, max_step);
        for (i, c) in view.me.destroyed.iter().enumerate() {
            let key = CardKey { kind: CardKind::Action, id: c.config_id.clone(), price: false };
            sp.card(root, key, table_card(dx + i as f32 * s, z2, i as f32 * 0.004, hv, GlowState::None), true, ());
        }
    }
}

fn armies(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, view: &GameView, assets: &rexsilvae_shared::assets::AssetPack, step: Option<Step>, labels: &mut Labels) {
    let valid: Vec<u64> = match step {
        Some(Step::Army { on_land }) => valid_armies(view, on_land),
        _ => vec![],
    };
    let _ = TileTarget::Build;
    let mut sides: Vec<Side> = vec![Side::Player(view.for_player)];
    sides.extend(view.players.iter().filter(|p| p.id != view.for_player).map(|p| Side::Player(p.id)));
    sides.push(Side::Neutral);
    let max_w = assets.ui.army.row_width;
    let mut z = -3.6;
    for side in sides {
        let list: Vec<(&rexsilvae_shared::types::Tile, &Army)> = view
            .tiles
            .values()
            .filter(|t| t.state != TileState::FaceDown)
            .flat_map(|t| t.armies.iter().filter(|a| a.owner == side).map(move |a| (t, a)))
            .collect();
        let heading = match side {
            Side::Player(p) if p == view.for_player => "Your armies".to_string(),
            Side::Player(p) => format!("{}'s armies", view.players[p].name),
            Side::Neutral => "Neutral forces".to_string(),
        };
        if list.is_empty() && side == Side::Neutral {
            continue;
        }
        labels.push((Vec3::new(0.0, 0.4, z - 0.3), heading, GOLD, 16.0));
        z += 0.7;
        // Flow plates into rows, then centre each row.
        let mut rows: Vec<Vec<(&rexsilvae_shared::types::Tile, &Army, f32, f32)>> = vec![vec![]];
        let mut used = 0.0;
        for (tile, army) in list {
            let (w, d) = plate_size(army, assets);
            if used + w > max_w && !rows.last().unwrap().is_empty() {
                rows.push(vec![]);
                used = 0.0;
            }
            used += w + 0.6;
            rows.last_mut().unwrap().push((tile, army, w, d));
        }
        for row in rows {
            if row.is_empty() {
                continue;
            }
            let total: f32 = row.iter().map(|r| r.2).sum::<f32>() + 0.6 * (row.len() - 1) as f32;
            let mut x = -total / 2.0;
            let mut depth: f32 = 0.0;
            for (tile, army, w, d) in row {
                let color = crate::cards::side_color(view, army.owner, army);
                let flash = valid.contains(&army.id);
                plate(root, sp, view, assets, army, Vec3::new(x + w / 2.0, 0.0, z + d / 2.0), w, d, color, flash, labels);
                let tname = assets.tiles.get(&tile.config_id).map(|t| t.required.title.as_str()).unwrap_or("?");
                labels.push((
                    Vec3::new(x + w / 2.0, 0.5, z - 0.05),
                    format!("{} · supply {} (cost {}) · {tname}", crate::cards::army_title(view, army), army.supply_stock, army_supply_cost(army, assets)),
                    INK,
                    12.0,
                ));
                x += w + 0.6;
                depth = depth.max(d);
            }
            z += depth + 1.0;
        }
        z += 0.8;
    }
}

/// Group units by type within a class row.
fn groups<'a>(army: &'a Army, assets: &rexsilvae_shared::assets::AssetPack, melee: bool) -> Vec<(String, Vec<(usize, &'a rexsilvae_shared::types::UnitInstance)>)> {
    let mut out: Vec<(String, Vec<(usize, &rexsilvae_shared::types::UnitInstance)>)> = Vec::new();
    for (i, u) in army.units.iter().enumerate() {
        let is_melee = assets.unit_class(&u.config_id) == UnitClass::Melee;
        if is_melee != melee {
            continue;
        }
        match out.iter_mut().find(|(id, _)| *id == u.config_id) {
            Some((_, v)) => v.push((i, u)),
            None => out.push((u.config_id.clone(), vec![(i, u)])),
        }
    }
    out
}

fn cascade_step(n: usize, cascade: f32) -> f32 {
    if n <= 1 { 0.0 } else { cascade.min(1.6 / (n - 1) as f32) }
}

fn plate_size(army: &Army, assets: &rexsilvae_shared::assets::AssetPack) -> (f32, f32) {
    let r = groups(army, assets, false);
    let m = groups(army, assets, true);
    let cols = r.len().max(m.len()).max(1);
    let depth_of = |g: &Vec<(String, Vec<(usize, &rexsilvae_shared::types::UnitInstance)>)>| {
        g.iter().map(|(_, v)| cascade_step(v.len(), assets.ui.army.cascade) * (v.len().saturating_sub(1)) as f32).fold(0.0, f32::max) + H
    };
    let rows_depth = (if r.is_empty() { 0.0 } else { depth_of(&r) + 0.25 }) + (if m.is_empty() { 0.0 } else { depth_of(&m) });
    (cols as f32 * W * 1.08 + 0.4, rows_depth.max(H) + 0.5)
}

#[allow(clippy::too_many_arguments)]
fn plate(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, view: &GameView, assets: &rexsilvae_shared::assets::AssetPack, army: &Army, center: Vec3, w: f32, d: f32, color: Color, flash: bool, labels: &mut Labels) {
    let wood = sp.mats.add(StandardMaterial { base_color: Color::srgb(0.33, 0.23, 0.15), perceptual_roughness: 0.85, ..default() });
    let strip = sp.mats.add(StandardMaterial { base_color: color, unlit: true, ..default() });
    let slab = sp.ca.slab.clone();
    let glow = sp.ca.glow_mat.clone();
    let ranged = groups(army, assets, false);
    let melee = groups(army, assets, true);
    let mut plate = root.spawn((Transform::from_translation(center), Visibility::default()));
    if flash {
        plate.insert(UiAction::Army(army.id));
    }
    plate.with_children(|p| {
        p.spawn((Mesh3d(slab.clone()), MeshMaterial3d(wood), Transform::from_scale(Vec3::new(w / W, 6.0, d / H))));
        p.spawn((Mesh3d(slab.clone()), MeshMaterial3d(strip), Transform::from_xyz(0.0, 0.04, -d / 2.0 + 0.08).with_scale(Vec3::new(w / W, 1.0, 0.12 / H))));
        if flash {
            // Border around the plate: four thin bars just outside its edges.
            const BAR: f32 = 0.07;
            let (hw, hd) = (w * 0.48 + BAR / 2.0, d * 0.48 + BAR / 2.0);
            for (at, size) in [
                (Vec2::new(0.0, -hd), Vec2::new(2.0 * hw + BAR, BAR)),
                (Vec2::new(0.0, hd), Vec2::new(2.0 * hw + BAR, BAR)),
                (Vec2::new(-hw, 0.0), Vec2::new(BAR, 2.0 * hd - BAR)),
                (Vec2::new(hw, 0.0), Vec2::new(BAR, 2.0 * hd - BAR)),
            ] {
                let bar = Transform::from_xyz(at.x, 0.03, at.y).with_scale(Vec3::new(size.x / (W * 0.96), 4.0, size.y / (H * 0.96)));
                p.spawn((Mesh3d(slab.clone()), MeshMaterial3d(glow.clone()), bar, Pickable::IGNORE));
            }
        }
        // Unit cards: ranged row above the melee row; same-type units cascade so
        // only the stats strip of the cards underneath shows.
        let mut z = -d / 2.0 + 0.3 + H / 2.0;
        for row in [ranged, melee] {
            if row.is_empty() {
                continue;
            }
            let mut row_depth: f32 = 0.0;
            for (col, (unit_id, units)) in row.iter().enumerate() {
                let x = -w / 2.0 + 0.2 + W * 0.54 + col as f32 * W * 1.08;
                let step = cascade_step(units.len(), assets.ui.army.cascade);
                let n = units.len();
                for (k, (_, u)) in units.iter().enumerate() {
                    // Later cards sit higher on the plate (lower z) and on top.
                    let cz = z + (n - 1 - k) as f32 * step;
                    let a = &assets.ui.army;
                    let card = table_card(x, cz, 0.07 + k as f32 * 0.006, Hover(Vec3::new(0.0, a.hover_lift, a.hover_lift * 0.6), a.hover_scale), GlowState::None);
                    sp.card(p, CardKey { kind: CardKind::Unit, id: unit_id.clone(), price: false }, card, false, ());
                    let max = assets.unit(&u.config_id).map(|c| c.stats.hp).unwrap_or(u.hp);
                    if u.hp < max {
                        labels.push((center + Vec3::new(x + W * 0.3, 0.3, cz + H * 0.42), format!("♥{}/{max}", u.hp), Color::srgb(1.0, 0.5, 0.45), 11.0));
                    }
                }
                row_depth = row_depth.max(step * (n.saturating_sub(1)) as f32 + H);
            }
            z += row_depth + 0.25;
        }
    });
    let _ = view;
}
