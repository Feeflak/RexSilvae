//! Physical 3D cards. Each card face is rendered once into a texture (from the
//! same layout code as the UI cards) by a short-lived offscreen camera, then put
//! on a thin card mesh that lies on the table, sits in the market rows, or is
//! held in the hand.

use std::collections::HashMap;

use bevy::camera::RenderTarget;
use bevy::light::NotShadowCaster;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use rexsilvae_shared::types::CardKind;

use crate::cards::{CARD_H, CARD_W, CardLook, Ctx, spawn_card};
use crate::theme::*;
use crate::Client;

/// Card size in world units (same aspect as the UI card).
pub const W: f32 = 1.0;
pub const H: f32 = W * CARD_H / CARD_W;
const TEX_SCALE: f32 = 2.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CardKey {
    pub kind: CardKind,
    pub id: String,
    /// Show the market price on the face (market action cards).
    pub price: bool,
}

#[derive(Resource, Default)]
pub struct CardTextures {
    map: HashMap<CardKey, Handle<Image>>,
    pending: Vec<(CardKey, Handle<Image>)>,
    mats: HashMap<(AssetId<Image>, bool), Handle<StandardMaterial>>,
}

#[derive(Resource)]
pub struct CardAssets {
    pub face: Handle<Mesh>,
    pub glow: Handle<Mesh>,
    pub slab: Handle<Mesh>,
    pub back_mat: Handle<StandardMaterial>,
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
}

pub struct Card3dPlugin;

impl Plugin for Card3dPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CardTextures>()
            .add_systems(Startup, setup_card_assets)
            .add_systems(Update, (start_render_jobs, finish_render_jobs, animate_cards, animate_glow));
    }
}

fn setup_card_assets(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut mats: ResMut<Assets<StandardMaterial>>, server: Res<AssetServer>, root: Res<AssetsRoot>) {
    let back_tex = root.art("action_cards", "reverse_art.png").map(|p| server.load(p));
    let unlit = |c: Color| StandardMaterial { base_color: c, unlit: true, alpha_mode: AlphaMode::Blend, ..default() };
    let mut pile_mats = HashMap::new();
    for (k, c) in [(CardKind::Action, "#3b5a40"), (CardKind::Unit, "#6a3b3b"), (CardKind::Building, "#3b4a7a")] {
        pile_mats.insert(k, mats.add(StandardMaterial { base_color: hex_color(c), perceptual_roughness: 0.8, ..default() }));
    }
    commands.insert_resource(CardAssets {
        face: meshes.add(Plane3d::new(Vec3::Y, Vec2::new(W / 2.0, H / 2.0))),
        glow: meshes.add(Plane3d::new(Vec3::Y, Vec2::new(W / 2.0 + 0.09, H / 2.0 + 0.09))),
        slab: meshes.add(Cuboid::new(W * 0.96, 0.012, H * 0.96)),
        back_mat: mats.add(StandardMaterial {
            base_color: if back_tex.is_some() { Color::WHITE } else { hex_color("#3b5a40") },
            base_color_texture: back_tex,
            unlit: true,
            ..default()
        }),
        glow_mat: mats.add(unlit(FLASH)),
        select_mat: mats.add(unlit(Color::WHITE)),
        slot_mat: mats.add(unlit(Color::srgba(0.0, 0.0, 0.0, 0.35))),
        pile_mats,
    });
}

impl CardTextures {
    /// Texture for a card face; rendered on demand.
    pub fn texture(&mut self, images: &mut Assets<Image>, key: CardKey) -> Handle<Image> {
        if let Some(h) = self.map.get(&key) {
            return h.clone();
        }
        let image = Image::new_target_texture((CARD_W * TEX_SCALE) as u32, (CARD_H * TEX_SCALE) as u32, TextureFormat::Rgba8UnormSrgb, None);
        let h = images.add(image);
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
                    alpha_mode: AlphaMode::Mask(0.5),
                    ..default()
                })
            })
            .clone()
    }
}

/// Everything needed to spawn 3D cards from a system.
pub struct Spawn3d<'a> {
    pub tex: &'a mut CardTextures,
    pub images: &'a mut Assets<Image>,
    pub mats: &'a mut Assets<StandardMaterial>,
    pub ca: &'a CardAssets,
}

impl Spawn3d<'_> {
    /// Spawn a face-up card as a child. `extra` usually carries a `UiAction`.
    pub fn card(&mut self, parent: &mut ChildSpawnerCommands, key: CardKey, card: Card3d, dim: bool, extra: impl Bundle) -> Entity {
        let tex = self.tex.texture(self.images, key);
        let mat = self.tex.material(self.mats, &tex, dim);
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
                    MeshMaterial3d(self.ca.back_mat.clone()),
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

    /// A face-down pile of `count` cards (thickness grows with the count).
    pub fn pile(&mut self, parent: &mut ChildSpawnerCommands, kind: CardKind, count: usize, at: Vec3, extra: impl Bundle) -> Entity {
        let layers = count.div_ceil(2).clamp(if count > 0 { 1 } else { 0 }, 24);
        let mat = self.ca.pile_mats[&kind].clone();
        parent
            .spawn((Transform::from_translation(at), Visibility::default(), extra))
            .with_children(|p| {
                for i in 0..layers {
                    let jitter = ((i * 37 % 11) as f32 - 5.0) * 0.004;
                    p.spawn((
                        Mesh3d(self.ca.slab.clone()),
                        MeshMaterial3d(mat.clone()),
                        Transform::from_xyz(jitter, 0.006 + i as f32 * 0.016, -jitter).with_rotation(Quat::from_rotation_y(jitter * 2.0)),
                    ));
                }
                if layers > 0 {
                    p.spawn((
                        Mesh3d(self.ca.face.clone()),
                        MeshMaterial3d(self.ca.back_mat.clone()),
                        Transform::from_xyz(0.0, 0.016 * layers as f32 + 0.002, 0.0).with_scale(Vec3::splat(0.96)),
                    ));
                } else {
                    // Empty slot outline.
                    p.spawn((Mesh3d(self.ca.slab.clone()), MeshMaterial3d(self.ca.slot_mat.clone()), Transform::from_scale(Vec3::new(1.0, 0.1, 1.0))));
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
) {
    let (Some(fonts), Some(icons), Some(assets)) = (fonts, icons, client.assets.as_deref()) else { return };
    let budget = 24usize.saturating_sub(jobs.iter().count());
    let take = budget.min(tex.pending.len());
    let batch: Vec<_> = tex.pending.drain(..take).collect();
    for (i, (key, image)) in batch.into_iter().enumerate() {
        let cam = commands
            .spawn((
                Camera2d,
                Camera { order: -100 - i as isize, clear_color: ClearColorConfig::Custom(Color::NONE), ..default() },
                RenderTarget::Image(image.into()),
            ))
            .id();
        let mut ctx = Ctx { fonts: &fonts, icons: &icons, assets, art: &mut art, server: &server, root: &root_dir };
        let root = commands
            .spawn((Node { width: px(CARD_W * TEX_SCALE), height: px(CARD_H * TEX_SCALE), ..default() }, UiTargetCamera(cam), BackgroundColor(Color::NONE)))
            .with_children(|r| {
                spawn_card(r, &mut ctx, key.kind, &key.id, CardLook { scale: TEX_SCALE, show_price: key.price, ..default() }, ());
            })
            .id();
        let mut waits: Vec<UntypedHandle> = vec![fonts.regular.clone().untyped(), fonts.bold.clone().untyped()];
        waits.extend(icons.map.values().map(|h| h.clone().untyped()));
        waits.extend(art.map.values().map(|h| h.clone().untyped()));
        commands.entity(cam).insert(RenderJob { root, frames: 0, waits });
    }
}

fn finish_render_jobs(mut commands: Commands, server: Res<AssetServer>, mut jobs: Query<(Entity, &mut RenderJob)>) {
    for (cam, mut job) in &mut jobs {
        job.frames += 1;
        let loaded = job.waits.iter().all(|h| {
            !matches!(server.get_load_state(h.id()), Some(bevy::asset::LoadState::Loading) | Some(bevy::asset::LoadState::NotLoaded))
        });
        // Keep rendering a few frames after everything is loaded, then freeze the texture.
        if (loaded && job.frames > 4) || job.frames > 600 {
            commands.entity(job.root).despawn();
            commands.entity(cam).despawn();
        }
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
