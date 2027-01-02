//! Wheels of fortune: every roll of a strike is one wheel, with a winning field
//! for every chance to succeed and a blank one for every chance to fail. The
//! server rolls the outcome; the attacker spins the wheels to reveal it, several
//! at once if they click quickly.

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use rexsilvae_shared::combat::{CombatView, DuelStep, PendingStrike, Roll};
use rexsilvae_shared::protocol::ClientMessage;
use rexsilvae_shared::targeting;

use crate::camera::CamRig;
use crate::hud::BlocksCamera;
use crate::net::Net;
use crate::theme::*;
use crate::{Client, Screen, UiAction, View};

/// Seconds a spin takes before the final wobble.
const SPIN: f32 = 3.2;
const SETTLE: f32 = 0.5;
/// How far past its resting place the wheel swings, in degrees.
const OVERSHOOT: f32 = 4.0;

struct Spin {
    elapsed: f32,
    duration: f32,
    from: f32,
    to: f32,
}

impl Spin {
    fn new(strike: u64, wheel: usize, field: usize, fields: usize) -> Self {
        let from = rest_angle(strike, wheel);
        // The field's centre ends up under the pointer, a little off-centre so
        // it does not look staged.
        let width = 360.0 / fields as f32;
        let off = (hash(strike, wheel, 1) - 0.5) * width * 0.72;
        let turns = 4.0 + (hash(strike, wheel, 2) * 3.0).floor();
        let to = turns * 360.0 + (-(field as f32) * width + off).rem_euclid(360.0);
        Self { elapsed: 0.0, duration: SPIN * (0.85 + 0.3 * hash(strike, wheel, 3)), from, to }
    }

    fn done(&self) -> bool {
        self.elapsed >= self.duration + SETTLE
    }

    /// Clockwise rotation in degrees.
    fn angle(&self) -> f32 {
        if self.elapsed >= self.duration {
            let u = ((self.elapsed - self.duration) / SETTLE).min(1.0);
            return self.to + OVERSHOOT * (1.0 - u).powi(2) * (3.0 * PI * u).cos();
        }
        let s = self.elapsed / self.duration;
        // A quick push, then friction slowly winning.
        const PUSH: f32 = 0.1;
        const DRAG: f32 = 2.4;
        let coast = (1.0 - PUSH) / (DRAG + 1.0);
        let travelled = if s < PUSH { s * s / (2.0 * PUSH) } else { PUSH / 2.0 + coast * (1.0 - ((1.0 - s) / (1.0 - PUSH)).powf(DRAG + 1.0)) };
        let windup = if s < PUSH { -20.0 * (PI * s / PUSH).sin() } else { 0.0 };
        self.from + (self.to + OVERSHOOT - self.from) * travelled / (PUSH / 2.0 + coast) + windup
    }
}

/// 0..1, the same for every player looking at the same wheel.
fn hash(strike: u64, wheel: usize, salt: u64) -> f32 {
    let mut x = strike.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (wheel as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ salt.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    x = x.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    ((x >> 40) as f32) / (1u64 << 24) as f32
}

fn rest_angle(strike: u64, wheel: usize) -> f32 {
    hash(strike, wheel, 0) * 360.0
}

#[derive(Resource, Default)]
pub struct Wheels {
    spins: HashMap<(u64, usize), Spin>,
    textures: HashMap<WheelPicture, Handle<Image>>,
    pointer: Option<Handle<Image>>,
    /// Strike whose wheels are on screen.
    shown: Option<u64>,
    /// Bumped when a spin starts or ends, so the battle UI refreshes.
    pub version: u64,
}

impl Wheels {
    fn started(&self, strike: u64, wheel: usize) -> bool {
        self.spins.contains_key(&(strike, wheel))
    }

    fn landed(&self, strike: u64, wheel: usize) -> bool {
        self.spins.get(&(strike, wheel)).is_some_and(Spin::done)
    }

    /// Every wheel of the strike has been spun and has come to rest.
    pub fn ready(&self, p: &PendingStrike) -> bool {
        (0..p.rolls.len()).all(|i| self.landed(p.id, i))
    }

    pub fn landed_count(&self, p: &PendingStrike) -> usize {
        (0..p.rolls.len()).filter(|i| self.landed(p.id, *i)).count()
    }

    fn start(&mut self, strike: u64, wheel: usize, roll: &Roll) {
        let fields = layout_fields(roll.hits, roll.blanks);
        // The roll counts winning fields first; find where that field is drawn.
        let won = roll.success();
        let nth = if won { roll.field } else { roll.field - roll.hits } as usize;
        let field = fields.iter().enumerate().filter(|(_, f)| **f == won).nth(nth).map(|(i, _)| i).unwrap_or(0);
        self.spins.entry((strike, wheel)).or_insert_with(|| Spin::new(strike, wheel, field, fields.len()));
        self.version += 1;
    }
}

/// Winning and blank fields spread evenly around the wheel.
fn layout_fields(hits: i32, blanks: i32) -> Vec<bool> {
    let n = (hits + blanks).max(1);
    (0..n).map(|i| (i + 1) * hits / n > i * hits / n).collect()
}

/// A picture of a wheel, filled in by `paint_wheels`.
#[derive(Component, Clone, PartialEq, Eq, Hash)]
pub struct WheelPicture {
    pub hits: i32,
    pub blanks: i32,
    pub color: String,
}

impl WheelPicture {
    fn of(r: &Roll) -> Self {
        Self { hits: r.hits, blanks: r.blanks, color: r.effect.map(|e| e.color()).unwrap_or("#b3402f").into() }
    }
}

#[derive(Component)]
struct WheelRoot;

#[derive(Component)]
struct Disc(usize);

#[derive(Component)]
struct Pointer(usize);

#[derive(Component)]
struct Caption(usize);

#[derive(Component)]
struct SpinButton;

#[derive(Component)]
struct SpinLabel;

pub struct WheelPlugin;

impl Plugin for WheelPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Wheels>()
            .add_systems(Update, (spin_clicks, follow_spins, build_panel, turn_wheels, paint_wheels).chain().run_if(in_state(Screen::Game)))
            .add_systems(OnExit(Screen::Game), |mut c: Commands, q: Query<Entity, With<WheelRoot>>, mut wheels: ResMut<Wheels>| {
                wheels.spins.clear();
                wheels.textures.clear();
                wheels.shown = None;
                for e in &q {
                    c.entity(e).despawn();
                }
            });
    }
}

/// The strike to show: the one being made, else the last one, as `(id, rolls)`.
fn current(combat: &CombatView) -> Option<(u64, &[Roll])> {
    match &combat.strike {
        Some(p) => Some((p.id, &p.rolls)),
        // The last result makes way for the next orders.
        None if combat.step == DuelStep::Orders => None,
        None => combat.history.last().map(|r| (r.id, r.rolls.as_slice())),
    }
}

/// Each click spins the next wheel that is still waiting.
fn spin_clicks(mut actions: MessageReader<UiAction>, client: Res<Client>, net: Res<Net>, mut wheels: ResMut<Wheels>) {
    let clicks = actions.read().filter(|a| **a == UiAction::SpinWheel).count();
    let Some(p) = client.view.as_ref().and_then(|v| v.combat.as_ref()).filter(|c| c.i_spin).and_then(|c| c.strike.as_ref()) else { return };
    for _ in 0..clicks {
        let Some(i) = (0..p.rolls.len()).find(|i| !p.is_spun(*i) && !wheels.started(p.id, *i)) else { break };
        net.send(ClientMessage::SpinWheel(i));
        // Turn at once; the outcome is already in the strike.
        wheels.start(p.id, i, &p.rolls[i]);
    }
}

/// Spin the wheels someone else has spun.
fn follow_spins(client: Res<Client>, mut wheels: ResMut<Wheels>, mut seen: Local<u64>) {
    if *seen == client.version {
        return;
    }
    *seen = client.version;
    let Some(c) = client.view.as_ref().and_then(|v| v.combat.as_ref()) else {
        wheels.spins.clear();
        wheels.shown = None;
        return;
    };
    let Some((id, rolls)) = current(c) else { return };
    for (i, roll) in rolls.iter().enumerate() {
        let spun = c.strike.as_ref().is_none_or(|p| p.is_spun(i));
        if !spun || wheels.started(id, i) {
            continue;
        }
        wheels.start(id, i, roll);
        // A strike that was over before we ever saw it is not replayed.
        if c.strike.is_none() && wheels.shown != Some(id) {
            if let Some(s) = wheels.spins.get_mut(&(id, i)) {
                s.elapsed = s.duration + SETTLE;
            }
        }
    }
}

fn wheel_size(count: usize) -> f32 {
    match count {
        0..=3 => 128.0,
        4..=6 => 104.0,
        _ => 82.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_panel(
    mut commands: Commands,
    client: Res<Client>,
    rig: Res<CamRig>,
    fonts: Res<Fonts>,
    mut wheels: ResMut<Wheels>,
    roots: Query<Entity, With<WheelRoot>>,
    mut built: Local<Option<(u64, bool)>>,
) {
    let combat = client.view.as_ref().and_then(|v| v.combat.as_ref()).filter(|_| rig.view == View::Combat && !rig.battle_map);
    let strike = combat.and_then(|c| current(c).filter(|s| !s.1.is_empty()).map(|s| (c, s)));
    let key = strike.map(|(c, (id, _))| (id, c.i_spin));
    // `roots` is empty again after leaving the game.
    if *built == key && (key.is_none() || !roots.is_empty()) {
        return;
    }
    *built = key;
    for e in &roots {
        commands.entity(e).despawn();
    }
    let (Some((c, (id, rolls))), Some(view), Some(assets)) = (strike, &client.view, &client.assets) else { return };
    wheels.shown = Some(id);
    let spinner = c.i_spin;
    let title = c.history.iter().rev().find(|r| r.id == id).map(|r| r.title.clone());
    let waiting = c.strike.as_ref().filter(|_| !spinner).and_then(|p| view.players.get(p.by_player)).map(|p| p.name.clone());
    let size = wheel_size(rolls.len());
    let pointer = wheels.pointer.clone().unwrap_or_default();
    let label = |r: &Roll| {
        let target = targeting::find_hero(&view.tiles, r.target).map(|(_, h)| crate::cards::hero_title(view, assets, h)).unwrap_or_else(|| "the fallen".into());
        match r.effect {
            Some(e) => format!("{} on {target}", e.name()),
            None => format!("Hit {target}"),
        }
    };

    commands
        .spawn((
            WheelRoot,
            Node { position_type: PositionType::Absolute, left: px(0), right: px(0), bottom: px(12), justify_content: JustifyContent::Center, ..default() },
            Pickable::IGNORE,
            GlobalZIndex(9),
        ))
        .with_children(|root| {
            root.spawn((
                BlocksCamera,
                Node { max_width: percent(92), min_width: px(280), align_items: AlignItems::Center, ..panel_node() },
                BackgroundColor(Color::srgba(0.12, 0.05, 0.04, 0.94)),
                BorderColor::all(LINE),
            ))
            .with_children(|panel| {
                if let Some(title) = title {
                    panel.spawn((bold(&fonts, title, 14.0, INK), TextLayout::justify(Justify::Center)));
                }
                panel
                    .spawn(Node { flex_wrap: FlexWrap::Wrap, justify_content: JustifyContent::Center, column_gap: px(16), row_gap: px(6), ..default() })
                    .with_children(|grid| {
                        for (i, roll) in rolls.iter().enumerate() {
                            grid.spawn(Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, max_width: px(size * 1.25), ..default() }).with_children(|cell| {
                                cell.spawn((txt(&fonts, label(roll), 12.0, INK), TextLayout::justify(Justify::Center)));
                                cell.spawn(Node { width: px(size), height: px(size), margin: UiRect::top(px(size * 0.08)), ..default() }).with_children(|w| {
                                    w.spawn((
                                        ImageNode::default(),
                                        WheelPicture::of(roll),
                                        Disc(i),
                                        Node { width: percent(100), height: percent(100), ..default() },
                                        UiTransform::from_rotation(Rot2::degrees(rest_angle(id, i))),
                                    ));
                                    w.spawn((
                                        ImageNode::new(pointer.clone()),
                                        Pointer(i),
                                        Node { position_type: PositionType::Absolute, left: px(size * 0.41), top: px(-size * 0.08), width: px(size * 0.18), height: px(size * 0.24), ..default() },
                                        UiTransform::default(),
                                    ));
                                });
                                cell.spawn((Caption(i), bold(&fonts, format!("{}:{}", roll.hits, roll.blanks), 15.0, MUTED)));
                            });
                        }
                    });
                if spinner {
                    panel
                        .spawn((
                            SpinButton,
                            UiAction::SpinWheel,
                            Hoverable,
                            Node { width: percent(100), min_height: px(54), flex_shrink: 0.0, justify_content: JustifyContent::Center, align_items: AlignItems::Center, border: UiRect::all(px(2)), border_radius: BorderRadius::all(px(12)), ..default() },
                            BackgroundColor(Color::srgb(0.72, 0.52, 0.12)),
                            BorderColor::all(with_alpha(INK, 0.35)),
                        ))
                        .with_children(|b| {
                            b.spawn((SpinLabel, bold(&fonts, "SPIN", 24.0, INK)));
                        });
                } else if let Some(name) = waiting {
                    panel.spawn(txt(&fonts, format!("{name} spins the wheels"), 13.0, MUTED));
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn turn_wheels(
    time: Res<Time>,
    rig: Res<CamRig>,
    client: Res<Client>,
    mut wheels: ResMut<Wheels>,
    mut discs: Query<(&Disc, &mut UiTransform), Without<Pointer>>,
    mut pointers: Query<(&Pointer, &mut UiTransform), Without<Disc>>,
    mut captions: Query<(&Caption, &mut Text, &mut TextColor), Without<SpinLabel>>,
    mut labels: Query<&mut Text, (With<SpinLabel>, Without<Caption>)>,
    mut buttons: Query<&mut Node, With<SpinButton>>,
) {
    let dt = time.delta_secs() * rig.anim_speed;
    let mut stopped = false;
    for spin in wheels.spins.values_mut() {
        if !spin.done() {
            spin.elapsed += dt;
            stopped |= spin.done();
        }
    }
    if stopped {
        wheels.version += 1;
    }
    let Some(c) = client.view.as_ref().and_then(|v| v.combat.as_ref()) else { return };
    let Some(id) = wheels.shown else { return };
    let Some((_, rolls)) = current(c).filter(|s| s.0 == id) else { return };

    for (disc, mut tf) in &mut discs {
        if let Some(spin) = wheels.spins.get(&(id, disc.0)) {
            tf.rotation = Rot2::degrees(spin.angle() % 360.0);
        }
    }
    for (pointer, mut tf) in &mut pointers {
        // The pegs sit between the fields and knock the pointer aside.
        let width = 360.0 / rolls.get(pointer.0).map_or(1, |r| (r.hits + r.blanks).max(1)) as f32;
        let deflection = match wheels.spins.get(&(id, pointer.0)) {
            Some(spin) if spin.elapsed < spin.duration => {
                let past = (spin.angle() + width / 2.0).rem_euclid(width) / width;
                -32.0 * (1.0 - past / 0.35).max(0.0)
            }
            _ => 0.0,
        };
        tf.rotation = Rot2::degrees(deflection);
    }
    for (caption, mut text, mut color) in &mut captions {
        if let Some(roll) = rolls.get(caption.0).filter(|_| wheels.landed(id, caption.0)) {
            let s = match (roll.success(), roll.effect) {
                (true, None) => "HIT",
                (true, Some(_)) => "YES",
                (false, None) => "MISS",
                (false, Some(_)) => "NO",
            };
            if text.0 != s {
                text.0 = s.into();
                color.0 = if roll.success() { GOLD } else { MUTED };
            }
        }
    }
    let left = (0..rolls.len()).filter(|i| !wheels.started(id, *i)).count();
    for mut text in &mut labels {
        let label = format!("SPIN  ({left} left)");
        if text.0 != label {
            text.0 = label;
        }
    }
    for mut node in &mut buttons {
        let display = if left > 0 && c.strike.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
}

/// Draw the wheels that are on screen, once per kind.
fn paint_wheels(mut wheels: ResMut<Wheels>, mut images: ResMut<Assets<Image>>, mut q: Query<(&WheelPicture, &mut ImageNode)>) {
    if wheels.pointer.is_none() {
        wheels.pointer = Some(images.add(paint(48, 64, pointer_pixel)));
    }
    for (picture, mut node) in &mut q {
        let texture = wheels.textures.entry(picture.clone()).or_insert_with(|| {
            let c = hex_color(&picture.color).to_srgba();
            let fields = layout_fields(picture.hits, picture.blanks);
            images.add(paint(256, 256, |x, y| wheel_pixel(x, y, [c.red, c.green, c.blue], &fields)))
        });
        if node.image != *texture {
            node.image = texture.clone();
        }
    }
}

/// An antialiased, mipmapped picture from a colour function over -1..1.
fn paint(width: u32, height: u32, pixel: impl Fn(f32, f32) -> Option<[f32; 3]>) -> Image {
    const SAMPLES: u32 = 3;
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (mut sum, mut hits) = ([0.0; 3], 0);
            for s in 0..SAMPLES * SAMPLES {
                let at = |p: u32, sub: u32, size: u32| (p as f32 + (sub as f32 + 0.5) / SAMPLES as f32) / size as f32 * 2.0 - 1.0;
                if let Some(c) = pixel(at(x, s % SAMPLES, width), at(y, s / SAMPLES, height)) {
                    (0..3).for_each(|i| sum[i] += c[i]);
                    hits += 1;
                }
            }
            data.extend(sum.map(|v: f32| (v / hits.max(1) as f32 * 255.0).round() as u8));
            data.push((hits * 255 / (SAMPLES * SAMPLES)) as u8);
        }
    }
    let mut image = Image::new(Extent3d { width, height, depth_or_array_layers: 1 }, TextureDimension::D2, data, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
    image.sampler = smooth_sampler();
    add_mipmaps(&mut image);
    image
}

const RIM: [f32; 3] = [0.22, 0.13, 0.07];
const BRASS: [f32; 3] = [0.93, 0.78, 0.40];
const STAR: [f32; 3] = [1.0, 0.94, 0.62];
const STAR_EDGE: [f32; 3] = [0.20, 0.10, 0.02];

/// Is `(x, y)` inside a five-pointed star of radius `r` pointing to -y?
fn in_star(x: f32, y: f32, r: f32) -> bool {
    let d = (x * x + y * y).sqrt();
    // Fold into half a point: from a tip (0) to the neighbouring notch (PI / 5).
    let a = x.atan2(-y).rem_euclid(TAU / 5.0);
    let a = a.min(TAU / 5.0 - a);
    let (px, py) = (d * a.cos(), d * a.sin());
    let (nx, ny) = (0.48 * r * (PI / 5.0).cos(), 0.48 * r * (PI / 5.0).sin());
    // Same side of the tip-to-notch edge as the centre.
    (nx - r) * py - ny * (px - r) >= 0.0
}

/// One point of a wheel of radius 1; field 0 is at the top, then clockwise.
fn wheel_pixel(x: f32, y: f32, color: [f32; 3], fields: &[bool]) -> Option<[f32; 3]> {
    let d = (x * x + y * y).sqrt();
    if d > 1.0 {
        return None;
    }
    let angle = x.atan2(-y).rem_euclid(TAU);
    let field = TAU / fields.len() as f32;
    if d > 0.9 {
        // Pegs on the rim, between the fields.
        let edge = (angle.rem_euclid(field) - field / 2.0).abs() * d;
        let peg = (edge * edge + (d - 0.95) * (d - 0.95)).sqrt() < 0.04;
        return Some(if peg { BRASS } else { RIM });
    }
    if d < 0.17 {
        return Some(if d < 0.08 { RIM } else { BRASS });
    }
    let index = ((angle + field / 2.0).rem_euclid(TAU) / field) as usize % fields.len();
    let wins = fields[index];
    // Position within the field: `u` outward along its middle, `v` across.
    let local = angle - index as f32 * field;
    let (u, v) = (d * local.cos(), d * local.sin());
    if wins {
        // A star, smaller when there are many fields.
        let size = (field * 0.32).min(0.19);
        if in_star(v, 0.64 - u, size) {
            return Some(STAR);
        }
        if in_star(v, 0.64 - u, size + 0.04) {
            return Some(STAR_EDGE);
        }
    }
    // Divider lines.
    if (((angle + field / 2.0).rem_euclid(field)).min(field - (angle + field / 2.0).rem_euclid(field))) * d < 0.012 {
        return Some(BRASS);
    }
    // Blank fields are dark.
    Some(match (wins, index % 2) {
        (true, _) => color,
        (false, 0) => [0.17, 0.16, 0.15],
        (false, _) => [0.21, 0.20, 0.19],
    })
}

/// The red pointer above the wheel, tip down.
fn pointer_pixel(x: f32, y: f32) -> Option<[f32; 3]> {
    let half = 0.9 * (1.0 - y) / 2.0;
    if x.abs() > half {
        return None;
    }
    let edge = x.abs() > half - 0.16 || y < -0.82;
    Some(if edge { [0.98, 0.93, 0.80] } else { [0.80, 0.14, 0.10] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spin_lands_on_a_field_of_the_rolled_kind() {
        for (hits, blanks) in [(6, 4), (3, 8), (2, 2), (5, 0), (1, 1)] {
            let fields = layout_fields(hits, blanks);
            assert_eq!(fields.iter().filter(|f| **f).count() as i32, hits);
            for field in 0..hits + blanks {
                let roll = Roll { target: 0, effect: None, hits, blanks, field };
                let mut wheels = Wheels::default();
                wheels.start(field as u64, 0, &roll);
                let s = wheels.spins.get_mut(&(field as u64, 0)).unwrap();
                s.elapsed = s.duration + SETTLE;
                // The field under the pointer, the same way the texture maps it.
                let width = 360.0 / fields.len() as f32;
                let under = ((-s.angle() + width / 2.0).rem_euclid(360.0) / width) as usize % fields.len();
                assert_eq!(fields[under], roll.success());
            }
        }
    }

    #[test]
    fn the_wheel_never_jumps() {
        let mut s = Spin::new(3, 1, 4, 10);
        let mut last = s.angle();
        while !s.done() {
            s.elapsed += 1.0 / 240.0;
            let now = s.angle();
            assert!((now - last).abs() < 20.0, "{last} -> {now} at {}", s.elapsed);
            last = now;
        }
    }
}
