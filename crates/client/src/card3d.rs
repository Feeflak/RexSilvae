//! Physical 3D cards. Each card face is rendered once into a texture (from the
//! same layout code as the UI cards) by a short-lived offscreen camera, then put
//! on a thin card mesh that lies on the table, sits in the market rows, or is
//! held in the hand.

use std::collections::{HashMap, VecDeque};

use bevy::asset::RenderAssetUsages;
use bevy::camera::RenderTarget;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureDimension, TextureFormat};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::window::PrimaryWindow;
use rexsilvae_shared::types::CardKind;

use crate::cards::{BOARD_H, BOARD_W, BoardFace, CARD_H, CARD_W, Ctx, OrderFace, spawn_board, spawn_card, spawn_order};
use crate::theme::*;
use crate::Client;

/// Card size in world units (same aspect as the UI card).
pub const W: f32 = 1.0;
pub const H: f32 = W * CARD_H / CARD_W;
/// Corner radius of a card face (matches `spawn_card`).
const CORNER: f32 = 10.0 / CARD_W * W;
/// Width of the highlight border around a card.
const FRAME: f32 = 0.045;

/// Points around a rounded rectangle centred on the origin, `STEPS` per corner.
fn rounded_outline(size: Vec2, radius: f32) -> Vec<(Vec2, Vec2)> {
    const STEPS: u32 = 8;
    let centre = size / 2.0 - Vec2::splat(radius);
    let mut points = Vec::new();
    for (quadrant, sign) in [Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0), Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0)].into_iter().enumerate() {
        for step in 0..=STEPS {
            let a = (quadrant as f32 + step as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
            let out = Vec2::from_angle(a);
            points.push((centre * sign + out * radius, out));
        }
    }
    points
}

/// Triangle mesh from `(position, normal, uv)` vertices.
fn mesh(vertices: Vec<(Vec3, Vec3, Vec2)>, indices: Vec<u32>) -> Mesh {
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vertices.iter().map(|v| v.0).collect::<Vec<_>>())
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vertices.iter().map(|v| v.1).collect::<Vec<_>>())
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vertices.iter().map(|v| v.2).collect::<Vec<_>>())
        .with_inserted_indices(Indices::U32(indices))
}

/// Append a rounded rectangle at height `y`, facing up or down.
fn push_cap(vertices: &mut Vec<(Vec3, Vec3, Vec2)>, indices: &mut Vec<u32>, size: Vec2, radius: f32, y: f32, up: bool) {
    let normal = if up { Vec3::Y } else { -Vec3::Y };
    let outline = rounded_outline(size, radius);
    let (first, n) = (vertices.len() as u32, outline.len() as u32);
    vertices.push((Vec3::new(0.0, y, 0.0), normal, Vec2::splat(0.5)));
    vertices.extend(outline.iter().map(|(p, _)| (Vec3::new(p.x, y, p.y), normal, *p / size + 0.5)));
    for i in 0..n {
        let (a, b) = (first + 1 + i, first + 1 + (i + 1) % n);
        indices.extend(if up { [first, b, a] } else { [first, a, b] });
    }
}

/// A flat card face with rounded corners, facing +Y.
fn rounded_face(size: Vec2, radius: f32) -> Mesh {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    push_cap(&mut vertices, &mut indices, size, radius, 0.0, true);
    mesh(vertices, indices)
}

/// A card-shaped slab: rounded rectangle with thickness, for piles.
fn rounded_slab(size: Vec2, radius: f32, thickness: f32) -> Mesh {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    let h = thickness / 2.0;
    push_cap(&mut vertices, &mut indices, size, radius, h, true);
    push_cap(&mut vertices, &mut indices, size, radius, -h, false);
    let outline = rounded_outline(size, radius);
    let (first, n) = (vertices.len() as u32, outline.len() as u32);
    for (p, out) in outline {
        let normal = Vec3::new(out.x, 0.0, out.y);
        vertices.push((Vec3::new(p.x, h, p.y), normal, Vec2::ZERO));
        vertices.push((Vec3::new(p.x, -h, p.y), normal, Vec2::ZERO));
    }
    for i in 0..n {
        let (a, b) = (first + 2 * i, first + 2 * ((i + 1) % n));
        indices.extend([a, b, a + 1, a + 1, b, b + 1]);
    }
    mesh(vertices, indices)
}

/// Flat ring following the outline of a rounded rectangle, facing +Y.
fn rounded_frame(size: Vec2, radius: f32, width: f32) -> Mesh {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for (p, out) in rounded_outline(size, radius) {
        for p in [p, p + out * width] {
            vertices.push((Vec3::new(p.x, 0.0, p.y), Vec3::Y, Vec2::ZERO));
        }
    }
    let pairs = vertices.len() as u32 / 2;
    for i in 0..pairs {
        let (a, b) = (2 * i, 2 * ((i + 1) % pairs));
        indices.extend([a, b, a + 1, a + 1, b, b + 1]);
    }
    mesh(vertices, indices)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CardKey {
    pub kind: CardKind,
    pub id: String,
    /// Show the market price on the face.
    pub price: bool,
    /// Durability left, for an item somebody owns.
    pub uses: Option<i32>,
}

impl CardKey {
    pub fn action(id: &str) -> Self {
        Self { kind: CardKind::Action, id: id.to_string(), price: false, uses: None }
    }
}

/// Anything drawn once into a texture by an offscreen camera.
#[derive(Clone, PartialEq, Eq, Hash)]
enum FaceKey {
    Card(CardKey),
    Board(BoardFace),
    Order(OrderFace),
}

impl FaceKey {
    /// Faces that change all the time during a game; only the latest are kept.
    fn is_transient(&self) -> bool {
        !matches!(self, FaceKey::Card(CardKey { uses: None, .. }))
    }
}

const MAX_TRANSIENT: usize = 96;

#[derive(Resource, Default)]
pub struct CardTextures {
    map: HashMap<FaceKey, Handle<Image>>,
    pending: Vec<(FaceKey, Handle<Image>)>,
    mats: HashMap<(AssetId<Image>, bool), Handle<StandardMaterial>>,
    /// Transient faces, oldest first.
    transient: VecDeque<FaceKey>,
    /// Texture pixels per card layout pixel, chosen from the screen size.
    scale: Option<f32>,
    /// Faces read back from the GPU, waiting to replace their render targets.
    captured: Vec<(Handle<Image>, Image)>,
}

#[derive(Resource)]
pub struct CardAssets {
    pub face: Handle<Mesh>,
    pub glow: Handle<Mesh>,
    pub slab: Handle<Mesh>,
    /// Rounded card-shaped slab for piles.
    pub stack: Handle<Mesh>,
    pub back_mats: HashMap<CardKind, Handle<StandardMaterial>>,
    pub glow_mat: Handle<StandardMaterial>,
    pub select_mat: Handle<StandardMaterial>,
    pub slot_mat: Handle<StandardMaterial>,
    pub pile_mats: HashMap<CardKind, Handle<StandardMaterial>>,
}

/// Behaviour of a 3D card: where it rests and how it reacts to hovering.
#[derive(Component, Clone)]
pub struct Card3d {
    pub rest: Transform,
    /// Offset (in parent space) and scale applied while hovered.
    pub hover_offset: Vec3,
    pub hover_scale: f32,
    pub glow: GlowState,
    /// Seconds to wait before flying in (deal animation).
    pub delay: f32,
    pub spawn_from: Option<Vec3>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum GlowState {
    #[default]
    None,
    Flash,
    Selected,
}

#[derive(Component)]
struct GlowPlane;

#[derive(Component)]
struct RenderJob {
    root: Entity,
    frames: u32,
    waits: Vec<UntypedHandle>,
    target: Handle<Image>,
    capturing: bool,
}

pub struct Card3dPlugin;

impl Plugin for Card3dPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CardTextures>()
            .add_systems(Startup, setup_card_assets)
            .add_systems(Update, (choose_texture_scale, start_render_jobs, finish_render_jobs, apply_captures, animate_cards, animate_glow).chain());
    }
}

fn setup_card_assets(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut mats: ResMut<Assets<StandardMaterial>>, server: Res<AssetServer>, root: Res<AssetsRoot>) {
    let unlit = |c: Color| StandardMaterial { base_color: c, unlit: true, alpha_mode: AlphaMode::Blend, cull_mode: None, ..default() };
    let mut pile_mats = HashMap::new();
    let mut back_mats = HashMap::new();
    for (k, folder, c) in [(CardKind::Action, "action_cards", "#3b5a40"), (CardKind::Item, "item_cards", "#3b4a7a"), (CardKind::Hero, "hero_cards", "#6a3b3b")] {
        let material = mats.add(StandardMaterial { base_color: hex_color(c), unlit: true, ..default() });
        if let Some(path) = root.art(folder, "reverse_art.png") {
            let back = load_smooth(&mut commands, &server, path);
            if let Some(mut m) = mats.get_mut(&material) {
                m.base_color = Color::WHITE;
                m.base_color_texture = Some(back);
            }
        }
        back_mats.insert(k, material);
        pile_mats.insert(k, mats.add(StandardMaterial { base_color: hex_color(c), perceptual_roughness: 0.8, ..default() }));
    }
    commands.insert_resource(CardAssets {
        // Slightly rounder than the texture, so its transparent corners are cut off.
        face: meshes.add(rounded_face(Vec2::new(W, H), CORNER * 1.06)),
        glow: meshes.add(rounded_frame(Vec2::new(W, H), CORNER, FRAME)),
        slab: meshes.add(Cuboid::new(W * 0.96, 0.012, H * 0.96)),
        stack: meshes.add(rounded_slab(Vec2::new(W, H) * 0.96, CORNER * 0.96, 0.012)),
        back_mats,
        glow_mat: mats.add(unlit(FLASH)),
        select_mat: mats.add(unlit(Color::WHITE)),
        slot_mat: mats.add(unlit(Color::srgba(0.0, 0.0, 0.0, 0.35))),
        pile_mats,
    });
}

impl CardTextures {
    /// Texture for a card face; rendered on demand.
    pub fn texture(&mut self, images: &mut Assets<Image>, key: CardKey) -> Handle<Image> {
        self.face_texture(images, FaceKey::Card(key))
    }

    fn face_texture(&mut self, images: &mut Assets<Image>, key: FaceKey) -> Handle<Image> {
        if let Some(h) = self.map.get(&key) {
            return h.clone();
        }
        let (size, scale) = face_size(&key, self.scale.unwrap_or(2.0));
        let size = size * scale;
        let mut image = Image::new_target_texture(size.x as u32, size.y as u32, TextureFormat::Rgba8UnormSrgb, None);
        // Paper colour until a card has been drawn, rather than a black flash.
        // Boards start transparent.
        let paper = match key {
            FaceKey::Card(_) | FaceKey::Order(_) => PAPER.to_srgba().to_u8_array(),
            FaceKey::Board(_) => [0; 4],
        };
        image.data.iter_mut().for_each(|d| d.chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&paper)));
        image.sampler = smooth_sampler();
        let h = images.add(image);
        if key.is_transient() {
            self.transient.push_back(key.clone());
            if self.transient.len() > MAX_TRANSIENT {
                // Whatever still shows the old face keeps its own handle to it.
                if let Some(old) = self.transient.pop_front().and_then(|k| self.map.remove(&k)) {
                    self.mats.remove(&(old.id(), false));
                    self.mats.remove(&(old.id(), true));
                }
            }
        }
        self.map.insert(key.clone(), h.clone());
        self.pending.push((key, h.clone()));
        h
    }

    pub fn material(&mut self, mats: &mut Assets<StandardMaterial>, tex: &Handle<Image>, dim: bool) -> Handle<StandardMaterial> {
        self.mats
            .entry((tex.id(), dim))
            .or_insert_with(|| {
                mats.add(StandardMaterial {
                    base_color: if dim { Color::srgb(0.45, 0.45, 0.45) } else { Color::WHITE },
                    base_color_texture: Some(tex.clone()),
                    unlit: true,
                    ..default()
                })
            })
            .clone()
    }
}

/// Layout size of a face and the texture pixels per layout pixel.
fn face_size(key: &FaceKey, scale: f32) -> (Vec2, f32) {
    match key {
        FaceKey::Card(_) | FaceKey::Order(_) => (Vec2::new(CARD_W, CARD_H), scale),
        // Boards are large already.
        FaceKey::Board(_) => (Vec2::new(BOARD_W, BOARD_H), scale.min(2.5)),
    }
}

/// Slabs drawn for a pile of `count` cards.
fn pile_layers(count: usize) -> usize {
    count.div_ceil(2).min(24)
}

/// Height of a pile's top above the table.
pub fn pile_height(count: usize) -> f32 {
    pile_layers(count) as f32 * 0.016
}

/// Everything needed to spawn 3D cards from a system.
pub struct Spawn3d<'a> {
    pub tex: &'a mut CardTextures,
    pub images: &'a mut Assets<Image>,
    pub mats: &'a mut Assets<StandardMaterial>,
    pub meshes: &'a mut Assets<Mesh>,
    pub ca: &'a CardAssets,
}

impl Spawn3d<'_> {
    /// Spawn a face-up card as a child. `extra` usually carries a `UiAction`.
    pub fn card(&mut self, parent: &mut ChildSpawnerCommands, key: CardKey, card: Card3d, dim: bool, extra: impl Bundle) -> Entity {
        let kind = key.kind;
        let tex = self.tex.texture(self.images, key);
        let mat = self.tex.material(self.mats, &tex, dim);
        self.mounted(parent, mat, self.ca.back_mats[&kind].clone(), card, extra)
    }

    /// A battle order card; `None` lies face down, keeping the order secret.
    pub fn order(&mut self, parent: &mut ChildSpawnerCommands, face: Option<OrderFace>, card: Card3d, dim: bool, extra: impl Bundle) -> Entity {
        let back = self.ca.back_mats[&CardKind::Action].clone();
        let mat = match face {
            Some(face) => {
                let tex = self.tex.face_texture(self.images, FaceKey::Order(face));
                self.tex.material(self.mats, &tex, dim)
            }
            None => back.clone(),
        };
        self.mounted(parent, mat, back, card, extra)
    }

    fn mounted(&mut self, parent: &mut ChildSpawnerCommands, mat: Handle<StandardMaterial>, back: Handle<StandardMaterial>, card: Card3d, extra: impl Bundle) -> Entity {
        let glow = card.glow;
        let start = match card.spawn_from {
            Some(p) => Transform { translation: p, ..card.rest },
            None => card.rest,
        };
        parent
            .spawn((start, Visibility::default(), card, Hovered::default(), extra))
            .with_children(|c| {
                c.spawn((Mesh3d(self.ca.face.clone()), MeshMaterial3d(mat), Transform::from_xyz(0.0, 0.004, 0.0), NotShadowCaster));
                c.spawn((
                    Mesh3d(self.ca.face.clone()),
                    MeshMaterial3d(back),
                    Transform::from_xyz(0.0, -0.004, 0.0).with_rotation(Quat::from_rotation_z(std::f32::consts::PI)),
                    NotShadowCaster,
                ));
                c.spawn((
                    GlowPlane,
                    Mesh3d(self.ca.glow.clone()),
                    MeshMaterial3d(if glow == GlowState::Selected { self.ca.select_mat.clone() } else { self.ca.glow_mat.clone() }),
                    Transform::from_xyz(0.0, -0.002, 0.0),
                    NotShadowCaster,
                    if glow == GlowState::None { Visibility::Hidden } else { Visibility::Visible },
                    Pickable::IGNORE,
                ));
            })
            .id()
    }

    /// A hero board lying flat, `size` world units, as a child.
    pub fn board(&mut self, parent: &mut ChildSpawnerCommands, face: BoardFace, size: Vec2, mesh: Handle<Mesh>) {
        let tex = self.tex.face_texture(self.images, FaceKey::Board(face));
        let mat = self.tex.material(self.mats, &tex, false);
        if let Some(mut m) = self.mats.get_mut(&mat) {
            m.alpha_mode = AlphaMode::Mask(0.5);
        }
        parent.spawn((Mesh3d(mesh), MeshMaterial3d(mat), Transform::from_xyz(0.0, 0.03, 0.0).with_scale(Vec3::new(size.x, 1.0, size.y)), NotShadowCaster));
    }

    /// A face-down pile of `count` cards (thickness grows with the count).
    pub fn pile(&mut self, parent: &mut ChildSpawnerCommands, kind: CardKind, count: usize, at: Vec3, extra: impl Bundle) -> Entity {
        let layers = pile_layers(count);
        let mat = self.ca.pile_mats[&kind].clone();
        parent
            .spawn((Transform::from_translation(at), Visibility::default(), extra))
            .with_children(|p| {
                for i in 0..layers {
                    let jitter = ((i * 37 % 11) as f32 - 5.0) * 0.004;
                    p.spawn((
                        Mesh3d(self.ca.stack.clone()),
                        MeshMaterial3d(mat.clone()),
                        Transform::from_xyz(jitter, 0.006 + i as f32 * 0.016, -jitter).with_rotation(Quat::from_rotation_y(jitter * 2.0)),
                    ));
                }
                if layers > 0 {
                    p.spawn((
                        Mesh3d(self.ca.face.clone()),
                        MeshMaterial3d(self.ca.back_mats[&kind].clone()),
                        Transform::from_xyz(0.0, 0.016 * layers as f32 + 0.002, 0.0).with_scale(Vec3::splat(0.96)),
                    ));
                } else {
                    // Empty slot outline.
                    p.spawn((Mesh3d(self.ca.stack.clone()), MeshMaterial3d(self.ca.slot_mat.clone()), Transform::from_scale(Vec3::new(1.0, 0.1, 1.0))));
                }
            })
            .id()
    }
}

// ------------------------------------------------------------ rendering

#[allow(clippy::too_many_arguments)]
fn start_render_jobs(
    mut commands: Commands,
    mut tex: ResMut<CardTextures>,
    client: Res<Client>,
    fonts: Option<Res<Fonts>>,
    icons: Option<Res<Icons>>,
    server: Res<AssetServer>,
    root_dir: Res<AssetsRoot>,
    mut art: ResMut<ArtCache>,
    jobs: Query<(), With<RenderJob>>,
    ui_scale: Res<UiScale>,
    gfx: Res<crate::gfx::Gfx>,
) {
    let (Some(fonts), Some(icons), Some(assets)) = (fonts, icons, client.assets.as_deref()) else { return };
    let budget = 8usize.saturating_sub(jobs.iter().count());
    let take = budget.min(tex.pending.len());
    let batch: Vec<_> = tex.pending.drain(..take).collect();
    let card_scale = tex.scale.unwrap_or(2.0);
    for (i, (key, image)) in batch.into_iter().enumerate() {
        let cam = commands
            .spawn((
                Camera2d,
                Camera { order: -100 - i as isize, clear_color: ClearColorConfig::Custom(Color::NONE), ..default() },
                RenderTarget::Image(image.clone().into()),
                if gfx.antialiasing { Msaa::Sample4 } else { Msaa::Off },
            ))
            .id();
        let mut ctx = Ctx { fonts: &fonts, icons: &icons, assets, art: &mut art, server: &server, root: &root_dir };
        let (size, scale) = face_size(&key, card_scale);
        // The UI scale also applies to these offscreen cameras; cancel it out.
        let scale = scale / ui_scale.0;
        let root = commands
            .spawn((Node { width: px(size.x * scale), height: px(size.y * scale), ..default() }, UiTargetCamera(cam), BackgroundColor(Color::NONE)))
            .with_children(|r| match &key {
                FaceKey::Card(key) => {
                    spawn_card(r, &mut ctx, key.kind, &key.id, scale, key.price, key.uses);
                }
                FaceKey::Board(face) => spawn_board(r, &mut ctx, face, scale),
                FaceKey::Order(face) => spawn_order(r, &mut ctx, face, scale),
            })
            .id();
        let mut waits: Vec<UntypedHandle> = vec![fonts.regular.clone().untyped(), fonts.bold.clone().untyped()];
        waits.extend(icons.map.values().map(|h| h.clone().untyped()));
        waits.extend(art.map.values().map(|h| h.clone().untyped()));
        commands.entity(cam).insert(RenderJob { root, frames: 0, waits, target: image, capturing: false });
    }
}

fn finish_render_jobs(mut commands: Commands, server: Res<AssetServer>, mut jobs: Query<(Entity, &mut RenderJob)>) {
    for (cam, mut job) in &mut jobs {
        job.frames += 1;
        let loaded = job.waits.iter().all(|h| {
            !matches!(server.get_load_state(h.id()), Some(bevy::asset::LoadState::Loading) | Some(bevy::asset::LoadState::NotLoaded))
        });
        // Keep rendering a few frames after everything is loaded, then read the
        // picture back so it can be given mipmaps.
        if !job.capturing && ((loaded && job.frames > 4) || job.frames > 600) {
            job.capturing = true;
            let (root, target) = (job.root, job.target.clone());
            commands.spawn(Screenshot::image(target.clone())).observe(move |shot: On<ScreenshotCaptured>, mut commands: Commands, mut tex: ResMut<CardTextures>| {
                commands.entity(root).despawn();
                commands.entity(cam).despawn();
                tex.captured.push((target.clone(), shot.image.clone()));
            });
        }
    }
}

/// Swap finished render targets for ordinary mipmapped textures. Runs a frame
/// after the capture, once the camera that drew into the target is gone.
fn apply_captures(mut tex: ResMut<CardTextures>, mut images: ResMut<Assets<Image>>, mut mats: ResMut<Assets<StandardMaterial>>) {
    if tex.captured.is_empty() {
        return;
    }
    for (handle, shot) in std::mem::take(&mut tex.captured) {
        let size = shot.texture_descriptor.size;
        let Some(data) = shot.data else { continue };
        let mut image = Image::new(size, TextureDimension::D2, data, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
        image.sampler = smooth_sampler();
        add_mipmaps(&mut image);
        if let Err(e) = images.insert(handle.id(), image) {
            warn!("card texture: {e}");
        }
        for dim in [false, true] {
            if let Some(material) = tex.mats.get(&(handle.id(), dim)).and_then(|m| mats.get_mut(m)) {
                material.into_inner();
            }
        }
    }
}

/// Draw card faces at about the size they appear on this screen: a hovered hand
/// card covers roughly a third of the window height.
fn choose_texture_scale(mut tex: ResMut<CardTextures>, window: Query<&Window, With<PrimaryWindow>>) {
    if tex.scale.is_some() {
        return;
    }
    let Ok(window) = window.single() else { return };
    let height = window.physical_height() as f32;
    // Browsers (often phones) get less texture memory.
    let max = if cfg!(target_arch = "wasm32") { 3.0 } else { 4.0 };
    if height > 0.0 {
        tex.scale = Some((height * 0.36 / CARD_H).ceil().clamp(2.0, max));
    }
}

// ------------------------------------------------------------ animation

fn animate_cards(time: Res<Time>, rig: Res<crate::camera::CamRig>, client: Res<Client>, mut q: Query<(&mut Card3d, &mut Transform, &Hovered)>) {
    let dt = time.delta_secs();
    let speed = client.assets.as_ref().map(|a| a.ui.animation.hover_speed).unwrap_or(12.0);
    let k = (dt * speed).min(1.0);
    for (mut c, mut tf, hovered) in &mut q {
        if c.delay > 0.0 {
            c.delay -= dt * rig.anim_speed;
            continue;
        }
        let (pos, scale, rot) = if hovered.get() {
            (c.rest.translation + c.hover_offset, c.rest.scale * c.hover_scale, upright(c.rest.rotation))
        } else {
            (c.rest.translation, c.rest.scale, c.rest.rotation)
        };
        let kk = if c.spawn_from.is_some() { (dt * 5.0 * rig.anim_speed).min(1.0) } else { k };
        tf.translation = tf.translation.lerp(pos, kk);
        tf.scale = tf.scale.lerp(scale, k);
        tf.rotation = tf.rotation.slerp(rot, k);
        if c.spawn_from.is_some() && tf.translation.distance(pos) < 0.02 {
            c.spawn_from = None;
        }
    }
}

/// Remove in-plane roll (hand fan tilt) while hovered.
fn upright(r: Quat) -> Quat {
    let (x, y, _z) = r.to_euler(EulerRot::XYZ);
    Quat::from_euler(EulerRot::XYZ, x, y, 0.0)
}

fn animate_glow(time: Res<Time>, ca: Option<Res<CardAssets>>, mut mats: ResMut<Assets<StandardMaterial>>) {
    let Some(ca) = ca else { return };
    let pulse = (time.elapsed_secs() * 4.0).sin() * 0.5 + 0.5;
    if let Some(mut m) = mats.get_mut(&ca.glow_mat) {
        m.base_color = FLASH.with_alpha(0.3 + 0.65 * pulse);
    }
}
