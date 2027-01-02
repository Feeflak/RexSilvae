//! The 3D table: hex tiles, resource nodes, ruins, palaces, the
//! Heartwood, hero banners, what lies on each tile, station props and world-anchored labels.

use std::collections::{HashMap, HashSet};
use std::f32::consts::{PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
use bevy::light::NotShadowCaster;
use bevy::math::Affine2;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use rexsilvae_shared::assets::AssetPack;
use rexsilvae_shared::types::{Hero, HexCoord, Side, Tile};

use crate::camera::{CamRig, MainCamera, station_pos, world};
use crate::gfx::Gfx;
use crate::stations::market_mat;
use crate::theme::*;
use crate::{Client, Screen, UiAction, View};

const TILE_R: f32 = 0.95;
const TILE_H: f32 = 0.16;

pub struct BoardPlugin;

impl Plugin for BoardPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Highlights>()
            .init_resource::<BoardCache>()
            .add_systems(Startup, setup_banner)
            .add_systems(Startup, (setup_meshes, setup_table).chain())
            .add_systems(
                Update,
                (sync_board, sync_stock_labels, animate_pop, animate_highlights, position_labels)
                    .chain()
                    .run_if(in_state(Screen::Game)),
            )
            .add_systems(Update, hide_labels.run_if(not(in_state(Screen::Game))))
            .add_systems(OnExit(Screen::Game), clear_board);
    }
}

/// Valid targets to flash (set by the play state machine).
#[derive(Resource, Default, PartialEq)]
pub struct Highlights {
    pub tiles: HashSet<HexCoord>,
    pub heroes: HashSet<u64>,
    pub selected_hero: Option<u64>,
    pub selected_tile: Option<HexCoord>,
}

#[derive(Resource, Default)]
struct BoardCache {
    tile_mats: HashMap<String, Handle<StandardMaterial>>,
    color_mats: HashMap<String, Handle<StandardMaterial>>,
}

#[derive(Resource)]
pub struct BoardMeshes {
    top: Handle<Mesh>,
    bottom: Handle<Mesh>,
    side: Handle<Mesh>,
    ring: Handle<Mesh>,
    flash: Handle<Mesh>,
    reverse_mat: Handle<StandardMaterial>,
    side_mat: Handle<StandardMaterial>,
    flash_mat: Handle<StandardMaterial>,
    select_mat: Handle<StandardMaterial>,
    cone: Handle<Mesh>,
    roof: Handle<Mesh>,
    cyl: Handle<Mesh>,
    cube: Handle<Mesh>,
    ball: Handle<Mesh>,
    rock: Handle<Mesh>,
    /// Flat markers for the low-detail map: a few triangles each.
    triangle: Handle<Mesh>,
    square: Handle<Mesh>,
    disc: Handle<Mesh>,
    flat_reverse_mat: Handle<StandardMaterial>,
}

#[derive(Component)]
pub struct TileVisual {
    pub coord: HexCoord,
    content_sig: String,
    hero_sig: String,
}

#[derive(Component)]
struct TileContent;

#[derive(Component)]
struct TileHeroes;

#[derive(Component)]
struct OwnerRing;

#[derive(Component)]
struct FlashRing(HexCoord);

#[derive(Component)]
pub struct BannerVisual {
    pub hero: u64,
}

/// What lies on a tile, and the text it was built from.
#[derive(Component)]
struct StockLabel(HexCoord, String);

#[derive(Component)]
struct PopIn {
    t: f32,
    delay: f32,
    target: Vec3,
}

/// UI label pinned to a 3D position.
#[derive(Component)]
pub struct WorldLabel {
    pub pos: Vec3,
    pub views: &'static [View],
}

#[derive(Component)]
struct BoardEntity;

/// Unlit colour for the flat map pieces.
fn flat_mat(cache: &mut BoardCache, mats: &mut Assets<StandardMaterial>, hex: &str) -> Handle<StandardMaterial> {
    cache
        .color_mats
        .entry(format!("flat{hex}"))
        .or_insert_with(|| mats.add(StandardMaterial { base_color: hex_color(hex), unlit: true, ..default() }))
        .clone()
}

/// A polygon lying on a tile, `size` across, `layer` steps above it.
fn flat(mesh: &Handle<Mesh>, mat: Handle<StandardMaterial>, at: Vec2, size: f32, layer: u8) -> impl Bundle {
    let t = Transform::from_xyz(at.x, 0.004 * layer as f32, at.y).with_scale(Vec3::splat(size));
    (Mesh3d(mesh.clone()), MeshMaterial3d(mat), t, NotShadowCaster)
}

fn color_mat(cache: &mut BoardCache, mats: &mut Assets<StandardMaterial>, hex: &str) -> Handle<StandardMaterial> {
    cache
        .color_mats
        .entry(hex.to_string())
        .or_insert_with(|| mats.add(StandardMaterial { base_color: hex_color(hex), perceptual_roughness: 0.85, ..default() }))
        .clone()
}

// ------------------------------------------------------------------- meshes

fn corner(i: usize, r: f32) -> Vec3 {
    let a = i as f32 * TAU / 6.0;
    Vec3::new(r * a.cos(), 0.0, r * a.sin())
}

fn hex_face(r: f32, y: f32, up: bool) -> Mesh {
    let mut pos = vec![[0.0, y, 0.0]];
    let mut uv = vec![[0.5, 0.5]];
    for i in 0..6 {
        let c = corner(i, r);
        pos.push([c.x, y, c.z]);
        let (u, v) = (0.5 + c.x / (2.0 * r), 0.5 + c.z / (2.0 * r));
        uv.push(if up { [u, v] } else { [u, 1.0 - v] });
    }
    let n = if up { [0.0, 1.0, 0.0] } else { [0.0, -1.0, 0.0] };
    let mut idx = Vec::new();
    for i in 0..6u32 {
        let (a, b) = (1 + i, 1 + (i + 1) % 6);
        if up { idx.extend([0, b, a]) } else { idx.extend([0, a, b]) }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![n; 7])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(idx))
}

fn hex_side(r: f32, h: f32) -> Mesh {
    let (mut pos, mut nor, mut uv, mut idx) = (vec![], vec![], vec![], vec![]);
    for i in 0..6 {
        let (a, b) = (corner(i, r), corner((i + 1) % 6, r));
        let n = ((a + b) * 0.5).normalize();
        let base = pos.len() as u32;
        for p in [a + Vec3::Y * h / 2.0, b + Vec3::Y * h / 2.0, b - Vec3::Y * h / 2.0, a - Vec3::Y * h / 2.0] {
            pos.push(p.to_array());
            nor.push(n.to_array());
        }
        uv.extend([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nor)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(idx))
}

fn hex_ring(r_in: f32, r_out: f32) -> Mesh {
    let (mut pos, mut idx) = (vec![], vec![]);
    for i in 0..6 {
        pos.push(corner(i, r_in).to_array());
        pos.push(corner(i, r_out).to_array());
    }
    for i in 0..6u32 {
        let (a, b, c, d) = (2 * i, 2 * i + 1, 2 * ((i + 1) % 6), 2 * ((i + 1) % 6) + 1);
        idx.extend([a, c, b, b, c, d]);
    }
    let n = pos.len();
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; n])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; n])
        .with_inserted_indices(Indices::U32(idx))
}

fn setup_meshes(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut mats: ResMut<Assets<StandardMaterial>>, server: Res<AssetServer>, root: Res<AssetsRoot>) {
    let reverse = root.art("tiles", "reverse_art.png").map(|p| server.load(p));
    let unlit = |c: Color| StandardMaterial { base_color: c, unlit: true, cull_mode: None, double_sided: true, alpha_mode: AlphaMode::Blend, ..default() };
    let reverse_color = if reverse.is_some() { Color::WHITE } else { Color::srgb(0.18, 0.29, 0.2) };
    // An n-sided polygon of diameter 1, facing up.
    let mut polygon = |sides: u32, turn: f32| {
        meshes.add(Circle::new(0.5).mesh().resolution(sides).build().rotated_by(Quat::from_rotation_x(-PI / 2.0)).rotated_by(Quat::from_rotation_y(turn)))
    };
    let (triangle, square, disc) = (polygon(3, 0.0), polygon(4, PI / 4.0), polygon(10, 0.0));
    commands.insert_resource(BoardMeshes {
        top: meshes.add(hex_face(TILE_R, TILE_H / 2.0, true)),
        bottom: meshes.add(hex_face(TILE_R, -TILE_H / 2.0, false)),
        side: meshes.add(hex_side(TILE_R, TILE_H)),
        ring: meshes.add(hex_ring(TILE_R * 0.86, TILE_R * 0.99)),
        flash: meshes.add(hex_ring(TILE_R * 0.78, TILE_R * 1.0)),
        reverse_mat: mats.add(StandardMaterial {
            base_color: reverse_color,
            base_color_texture: reverse.clone(),
            perceptual_roughness: 0.9,
            ..default()
        }),
        side_mat: mats.add(StandardMaterial { base_color: Color::srgb(0.32, 0.24, 0.16), perceptual_roughness: 0.95, ..default() }),
        flash_mat: mats.add(unlit(FLASH.with_alpha(0.8))),
        select_mat: mats.add(unlit(Color::srgba(1.0, 1.0, 1.0, 0.95))),
        cone: meshes.add(Cone::new(0.5, 1.0).mesh().resolution(7)),
        roof: meshes.add(Cone::new(0.5, 1.0).mesh().resolution(4)),
        cyl: meshes.add(Cylinder::new(0.5, 1.0).mesh().resolution(8)),
        cube: meshes.add(Cuboid::new(1.0, 1.0, 1.0)),
        ball: meshes.add(Sphere::new(0.5).mesh().ico(1).unwrap()),
        rock: meshes.add(Sphere::new(0.5).mesh().ico(0).unwrap()),
        triangle,
        square,
        disc,
        flat_reverse_mat: mats.add(StandardMaterial { base_color: reverse_color, base_color_texture: reverse, unlit: true, ..default() }),
    });
}

fn part(m: &BoardMeshes, mesh: &Handle<Mesh>, mat: Handle<StandardMaterial>, t: Transform) -> impl Bundle {
    let _ = m;
    (Mesh3d(mesh.clone()), MeshMaterial3d(mat), t)
}

// -------------------------------------------------------------------- table

const TABLE_SIZE: Vec2 = Vec2::new(84.0, 96.0);
/// World units covered by one repeat of the table texture.
const TABLE_TILE: f32 = 16.0;

/// The printed market mat (rendered from `MarketBackground.svg`).
fn market_material(commands: &mut Commands, mats: &mut Assets<StandardMaterial>, server: &AssetServer, root: &AssetsRoot) -> Handle<StandardMaterial> {
    // Unlit, so the printed colours come out as drawn.
    let material = mats.add(StandardMaterial { base_color: Color::srgb(0.29, 0.35, 0.27), unlit: true, ..default() });
    if root.exists("market_background.png") {
        let texture = load_smooth(commands, server, "market_background.png".into());
        if let Some(mut m) = mats.get_mut(&material) {
            m.base_color = Color::WHITE;
            m.base_color_texture = Some(texture);
        }
    }
    material
}

/// Wood from `assets/table_texture` (colour, normal and AO/roughness/metal maps).
fn table_material(commands: &mut Commands, mats: &mut Assets<StandardMaterial>, server: &AssetServer, root: &AssetsRoot) -> Handle<StandardMaterial> {
    let mut pending = Vec::new();
    let mut load = |name: &str, is_srgb: bool| {
        let path = root.art("table_texture", name)?;
        let handle: Handle<Image> = server
            .load_builder()
            .with_settings(move |s: &mut ImageLoaderSettings| {
                s.is_srgb = is_srgb;
                let mut sampler = ImageSamplerDescriptor::linear();
                sampler.set_address_mode(ImageAddressMode::Repeat).set_anisotropic_filter(8);
                s.sampler = ImageSampler::Descriptor(sampler);
            })
            .load(path);
        pending.push(handle.clone());
        Some(handle)
    };
    let colour = load("diff_2k.jpg", true);
    let normal = load("norm_2k.jpg", false);
    let arm = load("arm_2k.jpg", false);
    let material = mats.add(StandardMaterial {
        base_color: if colour.is_some() { Color::WHITE } else { Color::srgb(0.30, 0.20, 0.12) },
        base_color_texture: colour,
        normal_map_texture: normal,
        occlusion_texture: arm.clone(),
        perceptual_roughness: if arm.is_some() { 1.0 } else { 0.8 },
        metallic: if arm.is_some() { 1.0 } else { 0.0 },
        metallic_roughness_texture: arm,
        uv_transform: Affine2::from_scale(TABLE_SIZE / TABLE_TILE),
        ..default()
    });
    queue_mipmaps(commands, pending);
    material
}

fn setup_table(
    mut commands: Commands,
    m: Res<BoardMeshes>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut cache: ResMut<BoardCache>,
    mut meshes: ResMut<Assets<Mesh>>,
    fonts: Res<Fonts>,
    server: Res<AssetServer>,
    root: Res<AssetsRoot>,
) {
    let wood = table_material(&mut commands, &mut mats, &server, &root);
    let slab = Mesh::from(Cuboid::new(TABLE_SIZE.x, 0.6, TABLE_SIZE.y)).with_generated_tangents().expect("cuboid has UVs");
    commands.spawn((Mesh3d(meshes.add(slab)), MeshMaterial3d(wood), Transform::from_xyz(0.0, -0.4, -1.0)));
    // Invisible click areas over the map and the card stations: clicking one in
    // the Overview flies there.
    let unseen = mats.add(StandardMaterial { base_color: Color::NONE, unlit: true, alpha_mode: AlphaMode::Blend, ..default() });
    commands.spawn((
        Mesh3d(meshes.add(Cylinder::new(9.5, 0.1).mesh().resolution(6))),
        MeshMaterial3d(unseen.clone()),
        Transform::from_xyz(0.0, -0.08, 0.0).with_rotation(Quat::from_rotation_y(PI / 6.0)),
        NotShadowCaster,
        UiAction::Nav(View::Map),
    ));
    for (v, size) in [(View::Deck, Vec2::new(15.0, 8.6)), (View::Heroes, Vec2::new(15.0, 18.0))] {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(size.x, 0.05, size.y))),
            MeshMaterial3d(unseen.clone()),
            Transform::from_translation(station_pos(v) + Vec3::new(if v == View::Deck { 0.4 } else { 0.0 }, -0.08, if v == View::Heroes { 1.0 } else { 0.0 })),
            NotShadowCaster,
            UiAction::Nav(v),
        ));
    }
    // The market has its own printed mat.
    let mat = market_material(&mut commands, &mut mats, &server, &root);
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::new(Vec3::Y, market_mat::SIZE / 2.0))),
        MeshMaterial3d(mat),
        Transform::from_translation(station_pos(View::Market) - Vec3::Y * 0.05),
        UiAction::Nav(View::Market),
    ));
    // Dice codex prop: a book and some dice.
    let book = color_mat(&mut cache, &mut mats, "#7a3b3b");
    let gold = color_mat(&mut cache, &mut mats, "#d4ac0d");
    let p = station_pos(View::Codex);
    commands
        .spawn((Transform::from_translation(p), Visibility::default(), UiAction::Nav(View::Codex)))
        .with_children(|s| {
            s.spawn(part(&m, &m.cube, book.clone(), Transform::from_xyz(-0.6, 0.15, 0.0).with_scale(Vec3::new(1.8, 0.3, 2.4)).with_rotation(Quat::from_rotation_y(-0.2))));
            s.spawn(part(&m, &m.cube, gold.clone(), Transform::from_xyz(-0.6, 0.31, 0.0).with_scale(Vec3::new(0.6, 0.02, 0.6)).with_rotation(Quat::from_rotation_y(-0.2))));
            for (i, c) in ["#c0392b", "#2980b9", "#8e44ad", "#27ae60", "#f39c12"].iter().enumerate() {
                let mat = color_mat(&mut cache, &mut mats, c);
                let a = i as f32 * 1.3;
                s.spawn(part(&m, &m.cube, mat, Transform::from_xyz(1.2 + a.cos() * 0.6, 0.2, a.sin() * 0.7).with_scale(Vec3::splat(0.38)).with_rotation(Quat::from_euler(EulerRot::XYZ, a, a * 0.7, 0.3))));
            }
        });

    for (v, title, pos) in [
        (View::Deck, "Deck", station_pos(View::Deck) + Vec3::new(0.0, 1.0, -5.2)),
        (View::Heroes, "Heroes", station_pos(View::Heroes) + Vec3::new(0.0, 1.0, -10.5)),
        (View::Market, "Market", station_pos(View::Market) + Vec3::new(0.0, 1.0, -4.6)),
        (View::Codex, "Combat Codex", station_pos(View::Codex) + Vec3::new(0.0, 2.0, 0.0)),
        (View::Map, "Map", Vec3::new(0.0, 0.5, -8.8)),
    ] {
        commands.spawn((
            WorldLabel { pos, views: &[View::Overview] },
            Node { position_type: PositionType::Absolute, padding: UiRect::axes(px(14), px(6)), border_radius: BorderRadius::all(px(10)), ..default() },
            BackgroundColor(Color::srgba(0.05, 0.08, 0.06, 0.8)),
            UiAction::Nav(v),
            Hoverable,
            BorderColor::all(Color::NONE),
            GlobalZIndex(-5),
            Text::new(title),
            font(&fonts.bold, 20.0),
            TextColor(GOLD),
        ));
    }
}

// --------------------------------------------------------------------- sync

fn clear_board(mut commands: Commands, q: Query<Entity, With<BoardEntity>>) {
    for e in &q {
        commands.entity(e).despawn();
    }
}

fn tile_material(cache: &mut BoardCache, mats: &mut Assets<StandardMaterial>, server: &AssetServer, root: &AssetsRoot, assets: &AssetPack, tile: &Tile, unlit: bool) -> Handle<StandardMaterial> {
    let key = format!("{}{}", tile.config_id, if unlit { "/flat" } else { "" });
    if let Some(h) = cache.tile_mats.get(&key) {
        return h.clone();
    }
    let cfg = assets.tiles.get(&tile.config_id);
    let tex = cfg.and_then(|c| root.art(&format!("tiles/tiles/{}", tile.config_id), &c.required.ilustration)).map(|p| server.load(p));
    let color = cfg.map(|c| hex_color(&c.required.color)).unwrap_or(Color::srgb(0.35, 0.55, 0.3));
    let h = mats.add(StandardMaterial {
        base_color: if tex.is_some() { Color::WHITE } else { color },
        base_color_texture: tex,
        perceptual_roughness: 0.9,
        unlit,
        ..default()
    });
    cache.tile_mats.insert(key, h.clone());
    h
}

fn content_sig(t: &Tile) -> String {
    format!("{}|{:?}|{:?}|{:?}", t.config_id, t.nodes, t.ruin, t.palace_of)
}

fn hero_sig(t: &Tile) -> String {
    t.heroes.iter().map(|h| format!("{}:{:?}", h.id, h.owner)).collect::<Vec<_>>().join(",")
}

#[allow(clippy::too_many_arguments)]
fn sync_board(
    mut commands: Commands,
    client: Res<Client>,
    m: Res<BoardMeshes>,
    mut cache: ResMut<BoardCache>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    server: Res<AssetServer>,
    root: Res<AssetsRoot>,
    mut tiles: Query<(Entity, &mut TileVisual, &Children)>,
    mut banner: ResMut<Banner>,
    contents: Query<Entity, With<TileContent>>,
    hero_groups: Query<Entity, With<TileHeroes>>,
    rings: Query<Entity, With<OwnerRing>>,
    gfx: Res<Gfx>,
    mut seen: Local<u64>,
    mut built_flat: Local<bool>,
) {
    if *built_flat != gfx.flat_board {
        *built_flat = gfx.flat_board;
        *seen = 0;
        // Rebuild the whole map in the other style, starting next frame.
        if !tiles.is_empty() {
            for (e, ..) in &tiles {
                commands.entity(e).despawn();
            }
            return;
        }
    }
    if *seen == client.version {
        return;
    }
    *seen = client.version;
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let player_color = |p: usize| view.players.get(p).map(|pl| hex_color(&pl.color)).unwrap_or(Color::WHITE);
    let first_sync = tiles.is_empty();

    let mut existing: HashMap<HexCoord, Entity> = HashMap::new();
    for (e, tv, _) in &tiles {
        existing.insert(tv.coord, e);
    }

    let mut spawned_any = false;
    for tile in view.tiles.values() {
        let Some(&entity) = existing.get(&tile.coord) else {
            spawned_any = true;
            // New tile.
            let top = tile_material(&mut cache, &mut mats, &server, &root, assets, tile, gfx.flat_board);
            let mut ec = commands.spawn((
                BoardEntity,
                TileVisual { coord: tile.coord, content_sig: String::new(), hero_sig: String::new() },
                Transform::from_translation(world(tile.coord) + Vec3::Y * TILE_H / 2.0),
                Visibility::default(),
                UiAction::Tile(tile.coord),
            ));
            ec.with_children(|t| {
                t.spawn((Transform::default(), Visibility::default()))
                    .with_children(|b| {
                        b.spawn((Mesh3d(m.top.clone()), MeshMaterial3d(top)));
                        if gfx.flat_board {
                            b.spawn((Mesh3d(m.bottom.clone()), MeshMaterial3d(m.flat_reverse_mat.clone())));
                        } else {
                            b.spawn((Mesh3d(m.bottom.clone()), MeshMaterial3d(m.reverse_mat.clone())));
                            b.spawn((Mesh3d(m.side.clone()), MeshMaterial3d(m.side_mat.clone())));
                        }
                    });
                t.spawn((FlashRing(tile.coord), Mesh3d(m.flash.clone()), MeshMaterial3d(m.flash_mat.clone()), Transform::from_xyz(0.0, TILE_H / 2.0 + 0.03, 0.0), Visibility::Hidden, Pickable::IGNORE));
            });
            continue;
        };
        let Ok((_, mut tv, children)) = tiles.get_mut(entity) else { continue };

        // Homes are ringed in their player's colour.
        for c in children.iter() {
            if rings.get(c).is_ok() {
                commands.entity(c).despawn();
            }
        }
        if let Some(owner) = tile.palace_of {
            let mat = mats.add(StandardMaterial { base_color: player_color(owner), emissive: (player_color(owner).to_linear() * 0.6), unlit: true, cull_mode: None, ..default() });
            commands.entity(entity).with_children(|t| {
                t.spawn((OwnerRing, Mesh3d(m.ring.clone()), MeshMaterial3d(mat), Transform::from_xyz(0.0, TILE_H / 2.0 + 0.012, 0.0), Pickable::IGNORE));
            });
        }

        let csig = content_sig(tile);
        if tv.content_sig != csig {
            tv.content_sig = csig;
            for c in children.iter() {
                if contents.get(c).is_ok() {
                    commands.entity(c).despawn();
                }
            }
            let mut content = commands.spawn((TileContent, Transform::from_xyz(0.0, TILE_H / 2.0, 0.0), Visibility::default()));
            content.with_children(|c| spawn_contents(c, &m, &mut cache, &mut mats, &server, &root, assets, tile, view.players.iter().map(|p| p.color.clone()).collect(), !first_sync, gfx.flat_board));
            let id = content.id();
            commands.entity(entity).add_child(id);
        }
        let hsig = hero_sig(tile);
        if tv.hero_sig != hsig {
            tv.hero_sig = hsig;
            for c in children.iter() {
                if hero_groups.get(c).is_ok() {
                    commands.entity(c).despawn();
                }
            }
            if tile.heroes.is_empty() {
                continue;
            }
            let mut group = commands.spawn((TileHeroes, Transform::from_xyz(0.0, TILE_H / 2.0, 0.0), Visibility::default()));
            let n = tile.heroes.len();
            group.with_children(|g| {
                for (i, hero) in tile.heroes.iter().enumerate() {
                    let offset = hero_offset(i, n, tile.coord == HexCoord::CENTER);
                    let color = match hero.owner {
                        Side::Player(p) => view.players.get(p).map(|pl| pl.color.clone()).unwrap_or_default(),
                        Side::Neutral => if hero.config_id.starts_with("coalition") { "#922b21".into() } else { "#7f8c8d".into() },
                    };
                    spawn_banner(g, &m, &mut banner, &mut cache, &mut mats, hero, &color, offset, gfx.flat_board);
                }
            });
            let gid = group.id();
            commands.entity(entity).add_child(gid);
        }
    }
    if spawned_any {
        // Children of new tiles exist next frame: run again to add contents.
        *seen = 0;
    }
}

/// Show on the map what has piled up on every tile.
fn sync_stock_labels(mut commands: Commands, client: Res<Client>, fonts: Res<Fonts>, icons: Res<Icons>, labels: Query<(Entity, &StockLabel)>, mut seen: Local<u64>) {
    if *seen == client.version && !labels.is_empty() {
        return;
    }
    *seen = client.version;
    let Some(view) = &client.view else { return };
    let mut shown: HashMap<HexCoord, (Entity, &str)> = labels.iter().map(|(e, l)| (l.0, (e, l.1.as_str()))).collect();
    for tile in view.tiles.values() {
        let mut sig = tile.stock.describe();
        if !tile.loot.is_empty() {
            sig += &format!(", {} items", tile.loot.len());
        }
        match shown.remove(&tile.coord) {
            Some((_, old)) if old == sig => continue,
            Some((e, _)) => commands.entity(e).despawn(),
            None => {}
        }
        let empty = tile.stock.is_empty() && tile.loot.is_empty();
        commands
            .spawn((
                BoardEntity,
                StockLabel(tile.coord, sig),
                WorldLabel { pos: world(tile.coord) + Vec3::new(0.0, TILE_H, 0.66), views: &[View::Map] },
                Node { position_type: PositionType::Absolute, column_gap: px(4), padding: UiRect::axes(px(5), px(1)), border_radius: BorderRadius::all(px(7)), align_items: AlignItems::Center, ..default() },
                BackgroundColor(Color::srgba(0.05, 0.07, 0.05, if empty { 0.0 } else { 0.72 })),
                GlobalZIndex(-4),
                Pickable::IGNORE,
            ))
            .with_children(|l| {
                for (m, v) in tile.stock.nonzero() {
                    l.spawn((ImageNode::new(icons.get(m.key())), Node { width: px(15), height: px(15), ..default() }, Pickable::IGNORE));
                    l.spawn((bold(&fonts, v.to_string(), 13.0, INK), Pickable::IGNORE));
                }
                if !tile.loot.is_empty() {
                    l.spawn((bold(&fonts, format!("+{} items", tile.loot.len()), 12.0, GOLD), Pickable::IGNORE));
                }
            });
    }
    for (e, _) in shown.into_values() {
        commands.entity(e).despawn();
    }
}

fn hero_offset(i: usize, n: usize, center: bool) -> Vec3 {
    if center {
        let a = i as f32 * TAU / n.max(1) as f32 + 0.6;
        return Vec3::new(a.cos() * 0.6, 0.0, a.sin() * 0.6);
    }
    // The flag hangs to the right of its pole, so the group sits a little left.
    // Big parties stand closer together, in two rows.
    let per_row = if n > 4 { n.div_ceil(2) } else { n };
    let (row, col) = (i / per_row, i % per_row);
    let in_row = if row == 0 { per_row } else { n - per_row };
    let step = (1.1 / in_row.max(2) as f32).min(0.45);
    Vec3::new((col as f32 - (in_row as f32 - 1.0) / 2.0) * step - 0.16, 0.0, 0.3 - row as f32 * 0.38)
}

/// The hero banner modelled in Onshape, prepared by `tools/make_banner.py`.
#[derive(Resource)]
struct Banner {
    pole: Handle<Mesh>,
    flag: Handle<Mesh>,
    number: Handle<Mesh>,
    wood: Handle<StandardMaterial>,
    cloth: StandardMaterial,
    cloth_by_color: HashMap<String, Handle<StandardMaterial>>,
    numbers: Handle<Image>,
    number_mats: HashMap<(u32, bool), Handle<StandardMaterial>>,
    /// Number decal for flat banners.
    plate: Handle<Mesh>,
}

fn setup_banner(mut commands: Commands, mut mats: ResMut<Assets<StandardMaterial>>, mut meshes: ResMut<Assets<Mesh>>, server: Res<AssetServer>) {
    let mesh = |i: usize| server.load(GltfAssetLabel::Primitive { mesh: i, primitive: 0 }.from_asset("banner/game/banner.glb"));
    let mut textures = Vec::new();
    let mut surface = |name: &str| {
        let mut load = |map: &str, is_srgb: bool| {
            let texture: Handle<Image> = server
                .load_builder()
                .with_settings(move |s: &mut ImageLoaderSettings| {
                    s.is_srgb = is_srgb;
                    let mut sampler = ImageSamplerDescriptor::linear();
                    sampler.set_address_mode(ImageAddressMode::Repeat).set_anisotropic_filter(8);
                    s.sampler = ImageSampler::Descriptor(sampler);
                })
                .load(format!("banner/game/{name}_{map}.jpg"));
            textures.push(texture.clone());
            texture
        };
        let arm = load("arm", false);
        StandardMaterial {
            base_color_texture: Some(load("diff", true)),
            normal_map_texture: Some(load("norm", false)),
            occlusion_texture: Some(arm.clone()),
            metallic_roughness_texture: Some(arm),
            perceptual_roughness: 1.0,
            metallic: 0.0,
            ..default()
        }
    };
    let wood = mats.add(surface("wood"));
    let cloth = StandardMaterial { double_sided: true, cull_mode: None, uv_transform: Affine2::from_scale(Vec2::new(2.0, 1.3)), ..surface("cloth") };
    queue_mipmaps(&mut commands, textures);
    let numbers = load_smooth(&mut commands, &server, "banner/game/numbers.png".into());
    commands.insert_resource(Banner {
        pole: mesh(0),
        flag: mesh(1),
        number: mesh(2),
        wood,
        cloth,
        cloth_by_color: HashMap::new(),
        numbers,
        number_mats: HashMap::new(),
        plate: meshes.add(Plane3d::new(Vec3::Y, Vec2::splat(0.18))),
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_banner(g: &mut ChildSpawnerCommands, m: &BoardMeshes, banner: &mut Banner, cache: &mut BoardCache, mats: &mut Assets<StandardMaterial>, hero: &Hero, color: &str, offset: Vec3, is_flat: bool) {
    // The sheet holds 0-99, ten to a row.
    let index = hero.index % 100;
    let numbers = banner.numbers.clone();
    let number = banner
        .number_mats
        .entry((index, is_flat))
        .or_insert_with(|| {
            let cell = Vec2::new((index % 10) as f32, (index / 10) as f32) * 0.1;
            mats.add(StandardMaterial {
                base_color_texture: Some(numbers),
                uv_transform: Affine2::from_scale_angle_translation(Vec2::splat(0.1), 0.0, cell),
                alpha_mode: AlphaMode::Blend,
                perceptual_roughness: 1.0,
                unlit: is_flat,
                ..default()
            })
        })
        .clone();
    let root = (BannerVisual { hero: hero.id }, UiAction::Hero(hero.id), Transform::from_translation(offset), Visibility::default());
    if is_flat {
        let team = flat_mat(cache, mats, color);
        g.spawn(root).with_children(|b| {
            b.spawn(flat(&m.square, team, Vec2::ZERO, 0.45, 5));
            b.spawn((Mesh3d(banner.plate.clone()), MeshMaterial3d(number), Transform::from_xyz(0.0, 0.025, 0.0), NotShadowCaster));
        });
        return;
    }
    let cloth = banner
        .cloth_by_color
        .entry(color.to_string())
        .or_insert_with(|| mats.add(StandardMaterial { base_color: hex_color(color), ..banner.cloth.clone() }))
        .clone();
    g.spawn(root)
        .with_children(|b| {
            b.spawn((Mesh3d(banner.pole.clone()), MeshMaterial3d(banner.wood.clone())));
            b.spawn((Mesh3d(banner.flag.clone()), MeshMaterial3d(cloth)));
            b.spawn((Mesh3d(banner.number.clone()), MeshMaterial3d(number), NotShadowCaster));
            // The hero at the foot of the pole.
            let body = color_mat(cache, mats, color);
            b.spawn(part(m, &m.cyl, body.clone(), Transform::from_xyz(0.02, 0.07, 0.1).with_scale(Vec3::new(0.1, 0.14, 0.1))));
            b.spawn(part(m, &m.ball, body, Transform::from_xyz(0.02, 0.18, 0.1).with_scale(Vec3::splat(0.1))));
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_contents(
    c: &mut ChildSpawnerCommands,
    m: &BoardMeshes,
    cache: &mut BoardCache,
    mats: &mut Assets<StandardMaterial>,
    server: &AssetServer,
    root: &AssetsRoot,
    assets: &AssetPack,
    tile: &Tile,
    player_colors: Vec<String>,
    pop: bool,
    is_flat: bool,
) {
    let n = tile.nodes.len();
    let mut delay = 0.0;
    for (i, node_id) in tile.nodes.iter().enumerate() {
        let a = PI * 1.15 + i as f32 * (PI * 0.8 / n.max(1) as f32);
        let pos = Vec3::new(a.cos() * 0.52, 0.0, a.sin() * 0.52);
        let Some(cfg) = assets.nodes.get(node_id) else { continue };
        let mut e = c.spawn((Transform::from_translation(pos).with_scale(if pop { Vec3::ZERO } else { Vec3::ONE }), Visibility::default()));
        if pop {
            e.insert(PopIn { t: 0.0, delay, target: Vec3::ONE });
            delay += 0.12;
        }
        if is_flat {
            let mat = flat_mat(cache, mats, &cfg.required.color);
            let mesh = match cfg.required.shape.as_str() {
                "tree" => &m.triangle,
                "crystal" | "field" => &m.square,
                _ => &m.disc,
            };
            e.with_children(|n| {
                n.spawn(flat(mesh, mat, Vec2::ZERO, 0.32, 1));
            });
            continue;
        }
        let glb = cfg.required.models.iter().find_map(|mdl| root.art(&format!("tiles/nodes/{node_id}"), mdl));
        e.with_children(|n| {
            if let Some(path) = glb {
                n.spawn(WorldAssetRoot(server.load(GltfAssetLabel::Scene(0).from_asset(path))));
            } else {
                node_model(n, m, cache, mats, &cfg.required.shape, &cfg.required.color);
            }
        });
    }
    if let Some((ruin, cfg)) = tile.ruin.as_ref().and_then(|r| assets.ruins.get(&r.config_id).map(|c| (r, c))) {
        let level = cfg.required.level.max(1) as usize;
        // Gold glints on ruins nobody has explored yet.
        let (stone, top) = if ruin.explored { ("#6f6a60", "#57534b") } else { ("#a59c86", "#d4ac0d") };
        let at = Vec3::new(0.3, 0.0, -0.32);
        if is_flat {
            c.spawn(flat(&m.square, flat_mat(cache, mats, stone), at.xz(), 0.3 + 0.1 * level as f32, 2));
            c.spawn(flat(&m.triangle, flat_mat(cache, mats, top), at.xz(), 0.16 + 0.08 * level as f32, 3));
        } else {
            let (stone, top) = (color_mat(cache, mats, stone), color_mat(cache, mats, top));
            c.spawn((Transform::from_translation(at), Visibility::default())).with_children(|r| {
                // Broken columns; a second storey for level 2.
                for k in 0..3 + level {
                    let a = k as f32 * TAU / (3 + level) as f32;
                    let h = 0.16 + 0.1 * ((k * 7 % 4) as f32) / 3.0 + 0.08 * level as f32;
                    let (x, z) = (a.cos() * 0.19, a.sin() * 0.19);
                    r.spawn(part(m, &m.cyl, stone.clone(), Transform::from_xyz(x, h / 2.0, z).with_scale(Vec3::new(0.08, h, 0.08))));
                }
                r.spawn(part(m, &m.cube, stone.clone(), Transform::from_xyz(0.0, 0.03, 0.0).with_scale(Vec3::new(0.5, 0.06, 0.5))));
                r.spawn(part(m, &m.cube, stone, Transform::from_xyz(0.0, 0.12, 0.0).with_scale(Vec3::new(0.18, 0.18, 0.14))));
                for k in 0..level {
                    r.spawn(part(m, &m.roof, top.clone(), Transform::from_xyz(0.0, 0.3 + k as f32 * 0.14, 0.0).with_scale(Vec3::new(0.24 - 0.06 * k as f32, 0.18, 0.24 - 0.06 * k as f32))));
                }
            });
        }
    }
    if let Some(p) = tile.palace_of {
        let color = player_colors.get(p).cloned().unwrap_or("#888".into());
        if is_flat {
            let at = Vec2::new(0.0, -0.35);
            c.spawn(flat(&m.square, flat_mat(cache, mats, "#cfc6b0"), at, 0.55, 2));
            c.spawn(flat(&m.disc, flat_mat(cache, mats, &color), at, 0.3, 3));
        } else {
            palace(c, m, cache, mats, &color, Vec3::new(0.0, 0.0, -0.35));
        }
    }
    let model = assets.tiles.get(&tile.config_id).map(|t| t.required.model.as_str()).unwrap_or("");
    if model == "great_oak" {
        if is_flat {
            // Under the heroes, which stand in a circle around the centre.
            c.spawn(flat(&m.disc, flat_mat(cache, mats, "#7cb342"), Vec2::ZERO, 0.8, 1));
            c.spawn(flat(&m.disc, flat_mat(cache, mats, "#d4ac0d"), Vec2::ZERO, 0.35, 2));
        } else {
            great_oak(c, m, cache, mats);
        }
    }
}

fn node_model(n: &mut ChildSpawnerCommands, m: &BoardMeshes, cache: &mut BoardCache, mats: &mut Assets<StandardMaterial>, shape: &str, color: &str) {
    let col = color_mat(cache, mats, color);
    let trunk = color_mat(cache, mats, "#5d4037");
    match shape {
        "tree" => {
            for (k, (x, z, s)) in [(0.0, 0.0, 1.0), (0.13, 0.09, 0.75), (-0.12, 0.1, 0.65)].into_iter().enumerate() {
                let leaf = color_mat(cache, mats, if k == 1 { "#2e7d32" } else { color });
                n.spawn(part(m, &m.cyl, trunk.clone(), Transform::from_xyz(x, 0.06 * s, z).with_scale(Vec3::new(0.05 * s, 0.12 * s, 0.05 * s))));
                n.spawn(part(m, &m.cone, leaf, Transform::from_xyz(x, 0.25 * s, z).with_scale(Vec3::new(0.22 * s, 0.32 * s, 0.22 * s))));
            }
        }
        "bush" => {
            let green = color_mat(cache, mats, "#386641");
            for (x, z) in [(0.0, 0.0), (0.1, 0.06), (-0.09, 0.07)] {
                n.spawn(part(m, &m.ball, green.clone(), Transform::from_xyz(x, 0.07, z).with_scale(Vec3::splat(0.16))));
                n.spawn(part(m, &m.ball, col.clone(), Transform::from_xyz(x + 0.04, 0.13, z + 0.03).with_scale(Vec3::splat(0.05))));
            }
        }
        "field" => {
            for k in 0..3 {
                n.spawn(part(m, &m.cube, col.clone(), Transform::from_xyz(0.0, 0.02, -0.08 + k as f32 * 0.08).with_scale(Vec3::new(0.32, 0.04, 0.06))));
            }
            let cap = color_mat(cache, mats, "#b03a2e");
            n.spawn(part(m, &m.cyl, color_mat(cache, mats, "#efe6cf"), Transform::from_xyz(0.12, 0.06, 0.1).with_scale(Vec3::new(0.04, 0.1, 0.04))));
            n.spawn(part(m, &m.ball, cap, Transform::from_xyz(0.12, 0.12, 0.1).with_scale(Vec3::new(0.12, 0.06, 0.12))));
        }
        "pond" => {
            n.spawn(part(m, &m.cyl, col, Transform::from_xyz(0.0, 0.01, 0.0).with_scale(Vec3::new(0.38, 0.02, 0.3))));
            let reed = color_mat(cache, mats, "#6b8e23");
            for k in 0..4 {
                let a = k as f32 * 1.6;
                n.spawn(part(m, &m.cyl, reed.clone(), Transform::from_xyz(a.cos() * 0.19, 0.07, a.sin() * 0.15).with_scale(Vec3::new(0.015, 0.14, 0.015))));
            }
        }
        "crystal" => {
            for (x, z, h) in [(0.0, 0.0, 0.3), (0.09, 0.05, 0.2), (-0.08, 0.06, 0.18)] {
                n.spawn(part(m, &m.roof, col.clone(), Transform::from_xyz(x, h / 2.0, z).with_scale(Vec3::new(0.09, h, 0.09))));
            }
        }
        "hive" => {
            n.spawn(part(m, &m.cyl, trunk, Transform::from_xyz(0.0, 0.12, 0.0).with_scale(Vec3::new(0.06, 0.24, 0.06))));
            n.spawn(part(m, &m.ball, col, Transform::from_xyz(0.06, 0.2, 0.0).with_scale(Vec3::new(0.13, 0.17, 0.13))));
        }
        _ => {
            for (x, z, s) in [(0.0, 0.0, 0.22), (0.11, 0.07, 0.14), (-0.1, 0.08, 0.12)] {
                n.spawn(part(m, &m.rock, col.clone(), Transform::from_xyz(x, s * 0.35, z).with_scale(Vec3::new(s, s * 0.8, s)).with_rotation(Quat::from_rotation_y(x * 9.0))));
            }
        }
    }
}

fn palace(c: &mut ChildSpawnerCommands, m: &BoardMeshes, cache: &mut BoardCache, mats: &mut Assets<StandardMaterial>, color: &str, at: Vec3) {
    let stone = color_mat(cache, mats, "#cfc6b0");
    let roof = color_mat(cache, mats, color);
    c.spawn((Transform::from_translation(at), Visibility::default())).with_children(|p| {
        p.spawn(part(m, &m.cube, stone.clone(), Transform::from_xyz(0.0, 0.12, 0.0).with_scale(Vec3::new(0.5, 0.24, 0.32))));
        for (x, z) in [(-0.25, -0.16), (0.25, -0.16), (-0.25, 0.16), (0.25, 0.16)] {
            p.spawn(part(m, &m.cyl, stone.clone(), Transform::from_xyz(x, 0.18, z).with_scale(Vec3::new(0.1, 0.36, 0.1))));
            p.spawn(part(m, &m.cone, roof.clone(), Transform::from_xyz(x, 0.44, z).with_scale(Vec3::new(0.14, 0.18, 0.14))));
        }
        p.spawn(part(m, &m.roof, roof.clone(), Transform::from_xyz(0.0, 0.34, 0.0).with_scale(Vec3::new(0.48, 0.2, 0.36)).with_rotation(Quat::from_rotation_y(PI / 4.0))));
    });
}

fn great_oak(c: &mut ChildSpawnerCommands, m: &BoardMeshes, cache: &mut BoardCache, mats: &mut Assets<StandardMaterial>) {
    let bark = color_mat(cache, mats, "#4e342e");
    let leaf = color_mat(cache, mats, "#7cb342");
    let gold = mats.add(StandardMaterial { base_color: hex_color("#d4ac0d"), emissive: LinearRgba::rgb(0.6, 0.45, 0.05), metallic: 0.8, ..default() });
    c.spawn((Transform::default(), Visibility::default())).with_children(|o| {
        o.spawn(part(m, &m.cyl, bark, Transform::from_xyz(0.0, 0.35, 0.0).with_scale(Vec3::new(0.2, 0.7, 0.2))));
        for (y, s) in [(0.75, 0.9), (1.0, 0.7), (1.2, 0.45)] {
            o.spawn(part(m, &m.ball, leaf.clone(), Transform::from_xyz(0.0, y, 0.0).with_scale(Vec3::new(s, s * 0.6, s))));
        }
        // A golden crown floating above the Heartwood.
        for k in 0..5 {
            let a = k as f32 * TAU / 5.0;
            o.spawn(part(m, &m.cone, gold.clone(), Transform::from_xyz(a.cos() * 0.16, 1.62, a.sin() * 0.16).with_scale(Vec3::new(0.07, 0.16, 0.07))));
        }
        o.spawn(part(m, &m.cyl, gold, Transform::from_xyz(0.0, 1.53, 0.0).with_scale(Vec3::new(0.38, 0.05, 0.38))));
    });
}

// --------------------------------------------------------------- animation

fn animate_pop(mut commands: Commands, time: Res<Time>, rig: Res<CamRig>, mut q: Query<(Entity, &mut PopIn, &mut Transform)>) {
    for (e, mut p, mut tf) in &mut q {
        if p.delay > 0.0 {
            p.delay -= time.delta_secs() * rig.anim_speed;
            continue;
        }
        p.t = (p.t + time.delta_secs() * rig.anim_speed * 2.5).min(1.0);
        // Overshoot "pop".
        let s = 1.0 + (p.t * PI).sin() * 0.35 * (1.0 - p.t);
        tf.scale = p.target * p.t.powf(0.5) * s;
        if p.t >= 1.0 {
            tf.scale = p.target;
            commands.entity(e).remove::<PopIn>();
        }
    }
}

fn animate_highlights(
    time: Res<Time>,
    hl: Res<Highlights>,
    m: Res<BoardMeshes>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut rings: Query<(&FlashRing, &mut Visibility, &mut MeshMaterial3d<StandardMaterial>)>,
    mut banners: Query<(&BannerVisual, &mut Transform)>,
) {
    let pulse = (time.elapsed_secs() * 4.0).sin() * 0.5 + 0.5;
    if let Some(mut mat) = mats.get_mut(&m.flash_mat) {
        mat.base_color = FLASH.with_alpha(0.35 + 0.6 * pulse);
    }
    for (r, mut vis, mut mat) in &mut rings {
        let selected = hl.selected_tile == Some(r.0);
        let on = hl.tiles.contains(&r.0) || selected;
        *vis = if on { Visibility::Visible } else { Visibility::Hidden };
        let want = if selected { m.select_mat.clone() } else { m.flash_mat.clone() };
        if mat.0 != want {
            mat.0 = want;
        }
    }
    for (b, mut tf) in &mut banners {
        let s = if hl.selected_hero == Some(b.hero) {
            1.35
        } else if hl.heroes.contains(&b.hero) {
            1.0 + 0.25 * pulse
        } else {
            1.0
        };
        tf.scale = Vec3::splat(s);
    }
}

fn position_labels(
    rig: Res<CamRig>,
    ui_scale: Res<UiScale>,
    cam: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    mut labels: Query<(&WorldLabel, &mut Node, &mut Visibility, &ComputedNode)>,
) {
    let Ok((camera, cam_tf)) = cam.single() else { return };
    for (l, mut node, mut vis, computed) in &mut labels {
        let visible_view = l.views.contains(&rig.view);
        // Labels are drawn over everything, so keep the map's off the hand.
        let over_hand = |p: Vec2| l.views == [View::Map] && camera.logical_viewport_size().is_some_and(|v| p.y > v.y * 0.84);
        match camera.world_to_viewport(cam_tf, l.pos) {
            Ok(p) if visible_view && !over_hand(p) => {
                let size = computed.size() * computed.inverse_scale_factor();
                // Viewport positions are unscaled; `px` values are not.
                let p = p / ui_scale.0;
                node.left = px(p.x - size.x / 2.0);
                node.top = px(p.y - size.y / 2.0);
                *vis = Visibility::Visible;
            }
            _ => *vis = Visibility::Hidden,
        }
    }
}

fn hide_labels(mut labels: Query<&mut Visibility, With<WorldLabel>>) {
    for mut v in &mut labels {
        *v = Visibility::Hidden;
    }
}
