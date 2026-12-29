//! Table stations made of real 3D cards: the Market (three rows, deck pile on
//! the left, discard pile on the right), your Deck, and the Army plates.

use bevy::prelude::*;
use rexsilvae_shared::assets::{CardPick, TileTarget};
use rexsilvae_shared::state::GameView;
use rexsilvae_shared::types::{Army, CardKind, Side, TileState, UnitClass};

use crate::board::WorldLabel;
use crate::camera::station_pos;
use crate::cards::BoardFace;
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
pub struct StationLabel(pub View);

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

/// Layout of `ArmyBoard.svg` in world units (1000 SVG units each), relative to
/// the board's centre.
pub mod army_board {
    use bevy::math::Vec2;

    pub const SIZE: Vec2 = Vec2::new(6.64, 3.08);
    /// Card slot centres: two for melee (swords), then two for ranged (bows).
    pub const SLOT_X: [f32; 4] = [-1.02, 0.21, 1.44, 2.63];
    pub const SLOT_TOP: f32 = -0.987;
    /// Room below the first card for the stacked ones.
    pub const STACK: f32 = 0.9;
    /// Longest stack that still shows every card's stats.
    pub const FULL_STACK: usize = 5;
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

pub fn label(commands: &mut Commands, fonts: &Fonts, view: View, pos: Vec3, text: String, color: Color, size: f32) {
    commands.spawn((
        StationLabel(view),
        WorldLabel { pos, views: match view {
            View::Combat => &[View::Combat],
            _ => &[View::Market, View::Deck, View::Army],
        } },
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
    mut meshes: ResMut<Assets<Mesh>>,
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
        let mut sp = Spawn3d { tex: &mut tex, images: &mut images, mats: &mut mats, meshes: &mut meshes, ca: &ca };
        let mut new_labels: Vec<(Vec3, String, Color, f32)> = Vec::new();
        commands
            .spawn((StationRoot(v), Transform::from_translation(center), Visibility::default()))
            .with_children(|root| match v {
                View::Market => market(root, &mut sp, view, assets, &play, step, &mut new_labels),
                View::Deck => deck(root, &mut sp, view, assets, &play, step, &mut new_labels),
                View::Army => armies(root, &mut sp, view, assets, step, &mut new_labels),
                _ => {}
            });
        for (pos, text, color, size) in new_labels {
            label(&mut commands, &fonts, v, center + pos, text, color, size);
        }
    }
}

pub type Labels = Vec<(Vec3, String, Color, f32)>;

fn market(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, view: &GameView, assets: &rexsilvae_shared::assets::AssetPack, play: &Play, step: Option<Step>, labels: &mut Labels) {
    let filter = match step {
        Some(Step::Market(f)) => Some(f),
        _ => None,
    };
    let hv = hover_of(&assets.ui.market);
    let buyer = play.sel.as_ref().and_then(|s| assets.card(&s.config_id));
    let discount = buyer.and_then(|c| c.parsed.effect.buy_from_market.as_ref()).map(|m| m.discount.clone()).unwrap_or_default();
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
            let mut total = buyer.map(|c| c.parsed.cost.clone()).unwrap_or_default();
            total.add_all(&assets.market_price(kind, id).unwrap_or_default().discounted(&discount));
            let can = filter.is_some_and(|f| f.is_none_or(|k| k == kind)) && affordable(view, &total);
            let glow = if can { GlowState::Flash } else { GlowState::None };
            let x = market_mat::FIRST_SLOT_X + i as f32 * step;
            let key = CardKey { kind, id: id.clone(), price: kind == CardKind::Action };
            sp.card(root, key, table_card(x, z, i as f32 * 0.002, hv, glow), filter.is_some() && !can, (UiAction::Market(kind, i),));
        }
        // Discard pile: top card face up on a stack as tall as the cards below it.
        let Some(discards) = view.market.discards.get(kind.as_str()) else { continue };
        let label_z = z + H * 0.42;
        labels.push((Vec3::new(market_mat::DECK_X, 0.3, label_z), format!("Deck · {deck_n}"), GOLD, 13.0));
        labels.push((Vec3::new(market_mat::DISCARD_X, 0.3, label_z), format!("Discard · {}", discards.len()), GOLD, 13.0));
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
    let quad = sp.meshes.add(Plane3d::new(Vec3::Y, Vec2::splat(0.5)));
    let mut z = -3.6;
    for side in sides {
        let list: Vec<&Army> = view
            .tiles
            .values()
            .filter(|t| t.state != TileState::FaceDown)
            .flat_map(|t| t.armies.iter().filter(|a| a.owner == side))
            .collect();
        if list.is_empty() && side == Side::Neutral {
            continue;
        }
        // Flow plates into rows, then centre each row.
        let mut rows: Vec<Vec<(&Army, f32, f32)>> = vec![vec![]];
        let mut used = 0.0;
        for army in list {
            let (w, d) = (army_board::SIZE.x, army_board::SIZE.y);
            if used + w > max_w && !rows.last().unwrap().is_empty() {
                rows.push(vec![]);
                used = 0.0;
            }
            used += w + 0.6;
            rows.last_mut().unwrap().push((army, w, d));
        }
        for row in rows {
            if row.is_empty() {
                continue;
            }
            let total: f32 = row.iter().map(|r| r.1).sum::<f32>() + 0.6 * (row.len() - 1) as f32;
            let mut x = -total / 2.0;
            let mut depth: f32 = 0.0;
            for (army, w, d) in row {
                let flash = valid.contains(&army.id);
                let border = flash.then(|| sp.ca.glow_mat.clone());
                let look = PlateLook { border, click: flash, hits: None };
                plate(root, sp, assets, view, army, Vec3::new(x + w / 2.0, 0.0, z + d / 2.0), &quad, look, labels);
                x += w + 0.6;
                depth = depth.max(d);
            }
            z += depth + 1.0;
        }
        z += 0.8;
    }
}

/// Unit indices for the two slots of a class: each type stays together, and
/// long stacks spill into the other slot.
fn columns(army: &Army, assets: &rexsilvae_shared::assets::AssetPack, melee: bool) -> [Vec<usize>; 2] {
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, u) in army.units.iter().enumerate() {
        if (assets.unit_class(&u.config_id) == UnitClass::Melee) != melee {
            continue;
        }
        match groups.iter_mut().find(|(id, _)| *id == u.config_id) {
            Some((_, v)) => v.push(i),
            None => groups.push((&u.config_id, vec![i])),
        }
    }
    groups.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    let mut cols: [Vec<usize>; 2] = Default::default();
    for (_, units) in groups {
        let shorter = usize::from(cols[1].len() < cols[0].len());
        cols[shorter].extend(units);
    }
    loop {
        let long = usize::from(cols[1].len() > cols[0].len());
        if cols[long].len() <= army_board::FULL_STACK || cols[long].len() - cols[1 - long].len() < 2 {
            return cols;
        }
        let moved = cols[long].pop().unwrap();
        cols[1 - long].push(moved);
    }
}

/// Damage being assigned to a board's units.
pub struct Hits<'a> {
    /// Units that may take the next point.
    pub legal: &'a [usize],
    /// Points already assigned, per unit.
    pub damage: &'a [(usize, i32)],
}

/// How an army board is presented.
#[derive(Default)]
pub struct PlateLook<'a> {
    /// Frame around the board.
    pub border: Option<Handle<StandardMaterial>>,
    /// Clicking the board selects the army.
    pub click: bool,
    /// Present while this board's units take damage.
    pub hits: Option<Hits<'a>>,
}

#[allow(clippy::too_many_arguments)]
pub fn plate(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, assets: &rexsilvae_shared::assets::AssetPack, view: &GameView, army: &Army, center: Vec3, quad: &Handle<Mesh>, look: PlateLook, labels: &mut Labels) {
    let slab = sp.ca.slab.clone();
    let mut plate = root.spawn((Transform::from_translation(center), Visibility::default()));
    if look.click {
        plate.insert(UiAction::Army(army.id));
    }
    plate.with_children(|p| {
        sp.board(p, BoardFace::new(view, assets, army), army_board::SIZE, quad.clone());
        if let Some(border) = look.border {
            // Four thin bars just outside the board's edges.
            const BAR: f32 = 0.07;
            let (hw, hd) = (army_board::SIZE.x / 2.0 + BAR / 2.0, army_board::SIZE.y / 2.0 + BAR / 2.0);
            for (at, size) in [
                (Vec2::new(0.0, -hd), Vec2::new(2.0 * hw + BAR, BAR)),
                (Vec2::new(0.0, hd), Vec2::new(2.0 * hw + BAR, BAR)),
                (Vec2::new(-hw, 0.0), Vec2::new(BAR, 2.0 * hd - BAR)),
                (Vec2::new(hw, 0.0), Vec2::new(BAR, 2.0 * hd - BAR)),
            ] {
                let bar = Transform::from_xyz(at.x, 0.03, at.y).with_scale(Vec3::new(size.x / (W * 0.96), 4.0, size.y / (H * 0.96)));
                p.spawn((Mesh3d(slab.clone()), MeshMaterial3d(border.clone()), bar, Pickable::IGNORE));
            }
        }
        // Unit cards cascade downward in their slots, so the stats along the
        // bottom edge of every covered card stay readable.
        let slots = columns(army, assets, true).into_iter().chain(columns(army, assets, false));
        for (col, units) in slots.enumerate() {
            let x = army_board::SLOT_X[col];
            let n = units.len();
            let step = if n <= 1 { 0.0 } else { assets.ui.army.cascade.min(army_board::STACK / (n - 1) as f32) };
            for (k, &i) in units.iter().enumerate() {
                let u = &army.units[i];
                // Later cards sit higher on the board (lower z) and on top.
                let cz = army_board::SLOT_TOP + 0.03 + H / 2.0 + (n - 1 - k) as f32 * step;
                let a = &assets.ui.army;
                let legal = look.hits.as_ref().is_some_and(|h| h.legal.contains(&i));
                let hover = Hover(Vec3::new(0.0, a.hover_lift, a.hover_lift * 0.6), a.hover_scale);
                let glow = if legal { GlowState::Flash } else { GlowState::None };
                let card = table_card(x, cz, 0.05 + k as f32 * 0.006, hover, glow);
                let key = CardKey { kind: CardKind::Unit, id: u.config_id.clone(), price: false };
                let dealt = look.hits.as_ref().map_or(0, |h| h.damage.iter().filter(|(j, _)| *j == i).map(|(_, d)| d).sum::<i32>());
                if look.hits.is_some() {
                    sp.card(p, key, card, dealt >= u.hp, (UiAction::HitUnit(i),));
                } else {
                    sp.card(p, key, card, false, ());
                }
                let max = assets.unit(&u.config_id).map(|c| c.stats.hp).unwrap_or(u.hp);
                if dealt > 0 || u.hp < max {
                    let text = if dealt > 0 { format!("♥{} → {}", u.hp, u.hp - dealt) } else { format!("♥{}/{max}", u.hp) };
                    let color = if dealt > 0 { FLASH } else { Color::srgb(1.0, 0.5, 0.45) };
                    labels.push((center + Vec3::new(x + W * 0.2, 0.3, cz + H * 0.42), text, color, if dealt > 0 { 15.0 } else { 11.0 }));
                }
            }
        }
    });
}
