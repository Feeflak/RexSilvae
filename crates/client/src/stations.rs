//! Table stations made of real 3D cards: the Market (one deck on the left, the
//! cards on offer, the discard pile on the right), your Deck, and the Heroes.

use bevy::prelude::*;
use rexsilvae_shared::assets::{AssetPack, CardPick};
use rexsilvae_shared::state::GameView;
use rexsilvae_shared::types::{CardKind, Effects, Hero, ItemInstance, Side, Slot};

use crate::board::WorldLabel;
use crate::camera::{CamRig, station_pos};
use crate::cards::{BoardFace, hero_board};
use crate::card3d::{Card3d, CardAssets, CardKey, CardTextures, GlowState, H, Spawn3d, W, pile_height};
use crate::play::{Play, Step, affordable, can_equip, compute_step, valid_heroes, valid_items};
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

    pub const SIZE: Vec2 = Vec2::new(10.445, 4.2);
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

pub fn label(commands: &mut Commands, fonts: &Fonts, view: View, pos: Vec3, text: String, color: Color, size: f32) {
    commands.spawn((
        StationLabel(view),
        WorldLabel { pos, views: match view {
            View::Combat => &[View::Combat],
            _ => &[View::Market, View::Deck, View::Heroes],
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
    mut rig: ResMut<CamRig>,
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
    let step = play.sel.as_ref().map(|s| compute_step(s, assets));
    let res_sig = format!("{:?}", view.players[view.for_player].resources);
    let sel_sig = format!("{:?}|{:?}", step, play.sel.as_ref().map(|s| &s.action));
    let market_key = format!("{:?}|{:?}|{}|{res_sig}|{sel_sig}", view.market.hand, view.market.discard.last(), view.market.deck_count);
    let deck_key = format!("{:?}|{:?}|{:?}|{:?}|{sel_sig}", view.me.deck, view.me.discard.iter().map(|c| c.uid).collect::<Vec<_>>(), view.me.reserved.iter().map(|c| c.uid).collect::<Vec<_>>(), view.me.destroyed.len());
    let heroes_key = format!("{:?}|{:?}|{:?}|{res_sig}|{sel_sig}", view.tiles.values().map(|t| &t.heroes).collect::<Vec<_>>(), view.me.stash, play.equip);
    let new_keys = [market_key, deck_key, heroes_key];
    for (i, v) in [View::Market, View::Deck, View::Heroes].into_iter().enumerate() {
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
                View::Heroes => rig.heroes_bottom = center.z + heroes(root, &mut sp, view, assets, &play, step, &mut new_labels),
                _ => {}
            });
        for (pos, text, color, size) in new_labels {
            label(&mut commands, &fonts, v, center + pos, text, color, size);
        }
    }
}

pub type Labels = Vec<(Vec3, String, Color, f32)>;

fn market(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, view: &GameView, assets: &AssetPack, play: &Play, step: Option<Step>, labels: &mut Labels) {
    let filter = match step {
        Some(Step::Market(f)) => Some(f),
        _ => None,
    };
    let hv = hover_of(&assets.ui.market);
    let buyer = play.sel.as_ref().and_then(|s| assets.card(&s.config_id));
    let discount = buyer.and_then(|c| c.parsed.effect.buy_from_market.as_ref()).map(|m| m.discount.clone()).unwrap_or_default();
    let label_z = H * 0.42;
    // Empty piles are left out: the mat already draws the slot.
    if view.market.deck_count > 0 {
        sp.pile(root, CardKind::Action, view.market.deck_count, Vec3::new(market_mat::DECK_X, TABLE_Y, 0.0), ());
    }
    labels.push((Vec3::new(market_mat::DECK_X, 0.3, label_z), format!("Deck · {}", view.market.deck_count), GOLD, 13.0));

    let hand = &view.market.hand;
    let rows: Vec<_> = hand.chunks(hand.len().div_ceil(2).max(market_mat::SLOTS)).collect();
    for (row, cards) in rows.iter().enumerate() {
        let z = (row as f32 - 0.5) * market_mat::ROW_STEP;
        // More cards than the mat has slots overlap instead of running into the discard.
        let step = spread(cards.len(), market_mat::SLOT_STEP * (market_mat::SLOTS - 1) as f32, market_mat::SLOT_STEP);
        for (i, card) in cards.iter().enumerate() {
            let index = row * rows[0].len() + i;
            let mut total = buyer.map(|c| c.parsed.cost.clone()).unwrap_or_default();
            total.add_all(&assets.market_price(card.kind, &card.id).unwrap_or_default().discounted(&discount));
            let can = filter.is_some_and(|f| f.is_none_or(|k| k == card.kind)) && affordable(view, &total);
            let glow = if can { GlowState::Flash } else { GlowState::None };
            let x = market_mat::FIRST_SLOT_X + i as f32 * step;
            let key = CardKey { kind: card.kind, id: card.id.clone(), price: true, uses: None };
            sp.card(root, key, table_card(x, z, i as f32 * 0.002, hv, glow), filter.is_some() && !can, (UiAction::Market(index),));
        }
    }

    // Discard pile: top card face up on a stack as tall as the cards below it.
    let discard = &view.market.discard;
    labels.push((Vec3::new(market_mat::DISCARD_X, 0.3, label_z), format!("Discard · {}", discard.len()), GOLD, 13.0));
    let Some(top) = discard.last() else { return };
    let mut height = 0.0;
    if discard.len() > 1 {
        sp.pile(root, CardKind::Action, discard.len() - 1, Vec3::new(market_mat::DISCARD_X, TABLE_Y, 0.0), ());
        height = pile_height(discard.len() - 1);
    }
    let key = CardKey { kind: top.kind, id: top.id.clone(), price: false, uses: None };
    sp.card(root, key, table_card(market_mat::DISCARD_X, 0.0, height, hv, GlowState::None), true, ());
}

fn spread(n: usize, max_width: f32, max_step: f32) -> f32 {
    if n <= 1 { max_step } else { (max_width / (n - 1) as f32).min(max_step) }
}

fn deck(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, view: &GameView, assets: &AssetPack, play: &Play, step: Option<Step>, labels: &mut Labels) {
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
        let key = CardKey::action(id);
        sp.card(root, key, table_card(first + i as f32 * s, z0, i as f32 * 0.004, hv, GlowState::None), false, ());
    }
    // Row 2: discard pile cards, pile on the right.
    let z1 = 0.0;
    let s = spread(view.me.discard.len(), width, max_step);
    for (i, c) in view.me.discard.iter().enumerate() {
        let picked = play.sel.as_ref().is_some_and(|s| s.action.cards.contains(&c.uid));
        let glow = if picked { GlowState::Selected } else if destroying { GlowState::Flash } else { GlowState::None };
        let key = CardKey::action(&c.config_id);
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
        let key = CardKey::action(&c.config_id);
        sp.card(root, key, table_card(left + i as f32 * max_step, z2, 0.0, hv, GlowState::None), false, (UiAction::HandCard(c.uid),));
    }
    if !view.me.destroyed.is_empty() {
        let dx = left + 4.0;
        labels.push((Vec3::new(dx, 0.5, z2 - H * 0.62), format!("Destroyed · {}", view.me.destroyed.len()), MUTED, 13.0));
        let s = spread(view.me.destroyed.len(), 6.0, max_step);
        for (i, c) in view.me.destroyed.iter().enumerate() {
            let key = CardKey::action(&c.config_id);
            sp.card(root, key, table_card(dx + i as f32 * s, z2, i as f32 * 0.004, hv, GlowState::None), true, ());
        }
    }
}

/// Every hero in play, yours first, with your stash above them. Returns where
/// the list ends.
fn heroes(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, view: &GameView, assets: &AssetPack, play: &Play, step: Option<Step>, labels: &mut Labels) -> f32 {
    let valid: Vec<u64> = match step {
        Some(Step::Hero) => play.sel.as_ref().map(|s| valid_heroes(view, assets, s)).unwrap_or_default(),
        _ => vec![],
    };
    // A repair card waiting for its item, or already aimed at one.
    let repairs = if step == Some(Step::Item) { play.sel.as_ref().map(|s| valid_items(view, assets, s)).unwrap_or_default() } else { vec![] };
    let selected = play.equip.or(play.sel.as_ref().and_then(|s| s.action.item));
    let me = Side::Player(view.for_player);
    let mut sides: Vec<Side> = vec![me];
    sides.extend(view.players.iter().filter(|p| p.id != view.for_player).map(|p| Side::Player(p.id)));
    sides.push(Side::Neutral);
    let quad = sp.meshes.add(Plane3d::new(Vec3::Y, Vec2::splat(0.5)));
    // Boards sit in a fixed grid; each side starts a new row.
    const COLUMNS: usize = 3;
    const GAP: f32 = 0.6;
    let size = hero_board::SIZE;
    let left = -(COLUMNS as f32 * size.x + (COLUMNS - 1) as f32 * GAP) / 2.0;
    let mut z = -3.9;
    let hint = if view.me.stash.is_empty() { "Stash · empty (items you buy or find land here)" } else { "Stash · click an item, then a hero" };
    labels.push((Vec3::new(left + 2.0, 0.3, z - 0.95), hint.into(), GOLD, 13.0));
    let hover = hover_of_heroes(assets);
    let spacing = spread(view.me.stash.len(), 18.0, W * 1.12);
    for (i, item) in view.me.stash.iter().enumerate() {
        let glow = if selected == Some(item.uid) {
            GlowState::Selected
        } else if repairs.contains(&item.uid) {
            GlowState::Flash
        } else {
            GlowState::None
        };
        let card = table_card(left + W / 2.0 + i as f32 * spacing, z, i as f32 * 0.004, hover, glow);
        sp.card(root, item_key(item), card, item.uses == 0, (UiAction::Item(item.uid),));
    }
    z += 1.5;
    for side in sides {
        let mut list: Vec<(&Hero, _)> = view.tiles.values().flat_map(|t| t.heroes.iter().filter(|h| h.owner == side).map(move |h| (h, t.coord))).collect();
        list.sort_by_key(|(h, _)| h.index);
        if list.is_empty() {
            continue;
        }
        for row in list.chunks(COLUMNS) {
            for (col, (hero, at)) in row.iter().enumerate() {
                let flash = valid.contains(&hero.id) || can_equip(view, assets, play, hero);
                let x = left + col as f32 * (size.x + GAP) + size.x / 2.0;
                let look = PlateLook {
                    border: flash.then(|| sp.ca.glow_mat.clone()),
                    click: flash,
                    items: (side == me).then_some(ItemLook { flash: repairs.clone(), selected }),
                };
                let center = Vec3::new(x, 0.0, z + size.y / 2.0);
                plate(root, sp, assets, BoardFace::new(view, assets, hero, &Effects::default()), hero, center, &quad, look);
                labels.push((center + Vec3::new(0.0, 0.2, size.y / 2.0 + 0.2), format!("{} at {at}", crate::cards::hero_title(view, assets, hero)), INK, 11.0));
            }
            z += size.y + 1.0;
        }
        z += 0.8;
    }
    z
}

fn hover_of_heroes(assets: &AssetPack) -> Hover {
    let a = &assets.ui.heroes;
    Hover(Vec3::new(0.0, a.hover_lift, a.hover_lift * 0.6), a.hover_scale)
}

fn item_key(item: &ItemInstance) -> CardKey {
    CardKey { kind: CardKind::Item, id: item.config_id.clone(), price: false, uses: Some(item.uses) }
}

/// Clickable items on a board.
pub struct ItemLook {
    /// Items waiting to be chosen. Empty = all are clickable, none flash.
    pub flash: Vec<u64>,
    pub selected: Option<u64>,
}

/// How a hero board is presented.
#[derive(Default)]
pub struct PlateLook {
    /// Frame around the board.
    pub border: Option<Handle<StandardMaterial>>,
    /// Clicking the board selects the hero.
    pub click: bool,
    pub items: Option<ItemLook>,
}

#[allow(clippy::too_many_arguments)]
pub fn plate(root: &mut ChildSpawnerCommands, sp: &mut Spawn3d, assets: &AssetPack, face: BoardFace, hero: &Hero, center: Vec3, quad: &Handle<Mesh>, look: PlateLook) {
    let slab = sp.ca.slab.clone();
    let hover = hover_of_heroes(assets);
    let size = hero_board::SIZE;
    let mut plate = root.spawn((Transform::from_translation(center), Visibility::default()));
    if look.click {
        plate.insert(UiAction::Hero(hero.id));
    }
    plate.with_children(|p| {
        sp.board(p, face, size, quad.clone());
        if let Some(border) = look.border {
            // Four thin bars just outside the board's edges.
            const BAR: f32 = 0.07;
            let (hw, hd) = (size.x / 2.0 + BAR / 2.0, size.y / 2.0 + BAR / 2.0);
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
        let mut lay = |p: &mut ChildSpawnerCommands, key: CardKey, at: Vec2, scale: f32, glow: GlowState, dim: bool, action: Option<UiAction>| {
            let mut card = table_card(at.x, at.y, 0.05, hover, glow);
            card.rest.scale = Vec3::splat(scale);
            match action {
                Some(a) => sp.card(p, key, card, dim, a),
                None => sp.card(p, key, card, dim, ()),
            };
        };
        let key = CardKey { kind: CardKind::Hero, id: hero.config_id.clone(), price: false, uses: None };
        lay(p, key, hero_board::HERO_AT, hero_board::HERO_SCALE, GlowState::None, false, None);
        let mut utilities = 3;
        for item in &hero.items {
            let slot = match assets.item(&item.config_id).map(|i| i.required.slot) {
                Some(Slot::Primary) => 0,
                Some(Slot::Secondary) => 1,
                Some(Slot::Armor) => 2,
                _ => {
                    utilities += 1;
                    utilities - 1
                }
            };
            let Some(at) = hero_board::SLOTS.get(slot) else { continue };
            let (glow, action) = match &look.items {
                Some(l) if l.selected == Some(item.uid) => (GlowState::Selected, true),
                Some(l) if l.flash.contains(&item.uid) => (GlowState::Flash, true),
                Some(l) => (GlowState::None, l.flash.is_empty()),
                None => (GlowState::None, false),
            };
            lay(p, item_key(item), *at, hero_board::ITEM_SCALE, glow, item.uses == 0, action.then_some(UiAction::Item(item.uid)));
        }
    });
}
