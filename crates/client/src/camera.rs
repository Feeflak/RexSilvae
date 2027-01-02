//! Camera rig: views are places on the table and switching views only moves the
//! camera (unzoom → pan → zoom). Every view except the Overview can be dragged
//! (left mouse / one finger) and zoomed (wheel / pinch); zooming far enough out
//! returns to the Overview hub.

use std::collections::HashMap;

use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::input::touch::Touches;
use bevy::prelude::*;
use rexsilvae_shared::hex::hex_to_world;
use rexsilvae_shared::types::{HexCoord, Phase};

use rexsilvae_shared::ui_config::CameraUi;

use crate::{Client, DragGuard, Screen, UiAction, UiVersion, View};

pub const HEX: f32 = 1.0;

pub fn world(c: HexCoord) -> Vec3 {
    let (x, z) = hex_to_world(c, HEX);
    Vec3::new(x, 0.0, z)
}

/// Centre of each station on the table.
pub fn station_pos(v: View) -> Vec3 {
    match v {
        View::Market => Vec3::new(0.0, 0.0, -14.0),
        View::Heroes => Vec3::new(-22.0, 0.0, 0.0),
        View::Deck => Vec3::new(18.0, 0.0, -2.0),
        View::Codex => Vec3::new(15.0, 0.0, 6.0),
        View::Combat => Vec3::new(0.0, 0.0, 22.0),
        _ => Vec3::ZERO,
    }
}

/// What a view looks at before any dragging. Stations look slightly below their
/// centre so the hand doesn't cover the near row.
fn base_look(v: View) -> Vec3 {
    match v {
        View::Map => Vec3::new(0.0, 0.0, 0.6),
        other => station_pos(other) + Vec3::new(0.0, 0.0, 1.3),
    }
}

/// Views on the table that dragging moves between.
const DRAG_VIEWS: [View; 4] = [View::Map, View::Market, View::Heroes, View::Deck];
/// How far the drag can go: the whole table. A long list of heroes reaches
/// further down.
const TABLE_MIN: Vec3 = Vec3::new(-40.0, 0.0, -28.0);
const TABLE_MAX: Vec3 = Vec3::new(32.0, 0.0, 16.0);
/// How much nearer another station must be to take over (avoids flickering).
const HANDOFF: f32 = 1.5;

fn default_dist(cfg: &CameraUi, v: View) -> f32 {
    match v {
        View::Map => cfg.map_distance,
        View::Market => cfg.market_distance,
        View::Combat => 16.0,
        View::Deck => cfg.deck_distance,
        View::Heroes => cfg.heroes_distance,
        _ => 10.0,
    }
}

#[derive(Resource)]
pub struct CamRig {
    pub view: View,
    pub offsets: HashMap<View, Vec3>,
    pub dists: HashMap<View, f32>,
    pub combat_tile: HexCoord,
    /// Depth of the rows of hero boards in the battle.
    pub battle_depth: f32,
    /// World z where the list of heroes ends.
    pub heroes_bottom: f32,
    /// Look at the battle's tile on the map, to pick where to retreat.
    pub battle_map: bool,
    from: (Vec3, Vec3),
    t: f32,
    dur: f32,
    current: (Vec3, Vec3),
    /// Destination of the running transition; eases toward `pose(view)` so that
    /// zooming or dragging mid-flight never snaps the camera.
    goal: (Vec3, Vec3),
    /// View to restore after combat / round-end animations.
    pub resume: View,
    pub anim_speed: f32,
    /// Window width / height.
    pub aspect: f32,
    /// Settings from assets/ui/config.toml.
    pub cfg: CameraUi,
}

impl Default for CamRig {
    fn default() -> Self {
        Self {
            view: View::Overview,
            offsets: HashMap::new(),
            dists: HashMap::new(),
            combat_tile: HexCoord::CENTER,
            battle_depth: 7.0,
            heroes_bottom: 0.0,
            battle_map: false,
            from: (Vec3::new(0.0, 40.0, 30.0), Vec3::ZERO),
            t: 1.0,
            dur: 1.0,
            current: (Vec3::new(0.0, 40.0, 30.0), Vec3::ZERO),
            goal: (Vec3::new(0.0, 40.0, 30.0), Vec3::ZERO),
            resume: View::Map,
            anim_speed: 1.0,
            aspect: 16.0 / 9.0,
            cfg: CameraUi::default(),
        }
    }
}

impl CamRig {
    pub fn dist(&self, v: View) -> f32 {
        self.dists.get(&v).copied().unwrap_or_else(|| default_dist(&self.cfg, v))
    }

    /// (camera position, look-at) for a view.
    pub fn pose(&self, v: View) -> (Vec3, Vec3) {
        match v {
            View::Overview => {
                // Fit the whole table: farther away on narrow screens.
                let fit = (1.4 / self.aspect).clamp(0.75, 1.5);
                let look = Vec3::new(0.0, 0.0, -3.5);
                (look + Vec3::new(0.0, 40.0, 26.0) * fit, look)
            }
            View::Combat if self.battle_map => {
                let look = world(self.combat_tile);
                (look + Vec3::new(0.0, 9.0, 6.0), look)
            }
            View::Combat => {
                // Far enough that both columns of boards fit between the prompt
                // and the hand, sitting a little above the middle of the screen.
                let wide = 14.0 * (16.0 / 9.0 / self.aspect).max(1.0);
                let d = self.dists.get(&v).copied().unwrap_or((self.battle_depth * 1.85).max(wide));
                let look = station_pos(v) + Vec3::Z * (d * 0.1) + self.offsets.get(&v).copied().unwrap_or(Vec3::ZERO);
                (look + Vec3::new(0.0, d * 0.86, d * 0.5), look)
            }
            other => {
                let look = base_look(other) + self.offsets.get(&other).copied().unwrap_or(Vec3::ZERO);
                let d = self.dist(other);
                (look + Vec3::new(0.0, d * 0.86, d * 0.5), look)
            }
        }
    }

    /// Drag the camera across the table. The view becomes whichever station is
    /// nearest, without moving the camera; returns true when it changes.
    pub fn pan(&mut self, delta: Vec3) -> bool {
        let old = self.view;
        if !DRAG_VIEWS.contains(&old) {
            let off = self.offsets.entry(old).or_default();
            // The column of battle boards can be longer than the usual reach.
            let reach = Vec3::new(14.0, 14.0, (self.battle_depth / 2.0).max(14.0));
            *off = (*off + delta).clamp(-reach, reach);
            return false;
        }
        let offset = self.offsets.get(&old).copied().unwrap_or(Vec3::ZERO);
        let mut max = TABLE_MAX;
        if old == View::Heroes {
            max.z = self.heroes_bottom.max(TABLE_MAX.z);
        }
        let look = (base_look(old) + offset + delta).clamp(TABLE_MIN, max);
        // The heroes are a long strip rather than a spot, and only they reach
        // below the table's usual edge.
        let near = |v: View| {
            let mut anchor = base_look(v);
            if v == View::Heroes {
                anchor.z = look.z.clamp(anchor.z, self.heroes_bottom.max(anchor.z));
            } else if look.z > TABLE_MAX.z {
                return f32::INFINITY;
            }
            anchor.distance(look)
        };
        let nearest = DRAG_VIEWS.into_iter().min_by(|a, b| near(*a).total_cmp(&near(*b))).unwrap_or(old);
        let next = if near(nearest) + HANDOFF < near(old) { nearest } else { old };
        if next != old {
            // Keep the zoom, and leave the old view centred for next time.
            self.dists.insert(next, self.dist(old));
            self.offsets.remove(&old);
            self.view = next;
        }
        self.offsets.insert(next, look - base_look(next));
        next != old
    }

    pub fn go(&mut self, v: View) {
        if v == self.view && self.t >= 1.0 {
            return;
        }
        self.view = v;
        self.restart();
        let dist = self.from.1.distance(self.pose(v).1);
        self.dur = (0.6 + dist / 30.0).min(1.6) * self.cfg.transition_time.max(0.05);
    }

    /// Fly from wherever the camera is now to the current view's pose.
    pub fn restart(&mut self) {
        self.from = self.current;
        self.goal = self.pose(self.view);
        self.t = 0.0;
    }

    pub fn moving(&self) -> bool {
        self.t < 1.0
    }
}

#[derive(Component)]
pub struct MainCamera;

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CamRig>()
            .init_resource::<DragGuard>()
            .add_systems(Startup, setup_camera)
            .add_systems(Update, (track_aspect, nav_actions, follow_phase, camera_input, animate_camera.run_if(in_state(Screen::Game))).chain())
            .add_systems(Update, idle_orbit.run_if(not(in_state(Screen::Game))));
    }
}

fn track_aspect(mut rig: ResMut<CamRig>, window: Query<&Window, With<bevy::window::PrimaryWindow>>) {
    if let Ok(w) = window.single() {
        if w.height() > 0.0 {
            rig.aspect = w.width() / w.height();
        }
    }
}

fn setup_camera(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Camera { order: 0, ..default() },
        IsDefaultUiCamera,
        Transform::from_xyz(0.0, 40.0, 30.0).looking_at(Vec3::ZERO, Vec3::Y),
        MainCamera,
        DistanceFog { color: Color::srgb(0.06, 0.08, 0.06), falloff: FogFalloff::Linear { start: 55.0, end: 110.0 }, ..default() },
    ));
    commands.spawn((
        DirectionalLight { illuminance: 9_000.0, shadow_maps_enabled: true, color: Color::srgb(1.0, 0.95, 0.85), ..default() },
        Transform::from_xyz(8.0, 20.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        PointLight { intensity: 2_000_000.0, range: 60.0, color: Color::srgb(1.0, 0.8, 0.55), ..default() },
        Transform::from_xyz(-10.0, 12.0, -8.0),
    ));
    commands.insert_resource(GlobalAmbientLight { color: Color::srgb(0.8, 0.85, 1.0), brightness: 350.0, ..default() });
}

fn nav_actions(mut actions: MessageReader<UiAction>, mut rig: ResMut<CamRig>, client: Res<Client>, mut ui: ResMut<UiVersion>) {
    let in_combat = client.view.as_ref().is_some_and(|v| v.phase == Phase::Combat);
    for a in actions.read() {
        if let UiAction::Nav(v) = a {
            let target = if in_combat && *v != View::Codex { View::Combat } else { *v };
            rig.go(target);
            ui.0 += 1;
        }
    }
}

/// Enter the Combat view automatically during battles and leave it afterwards.
fn follow_phase(client: Res<Client>, mut rig: ResMut<CamRig>, mut ui: ResMut<UiVersion>, mut seen: Local<u64>) {
    if *seen == client.version {
        return;
    }
    *seen = client.version;
    let Some(v) = &client.view else { return };
    let base = client.assets.as_ref().map(|a| a.ui.animation.speed).unwrap_or(1.0);
    rig.anim_speed = if v.settings.animation_speed <= 0.0 { 50.0 } else { v.settings.animation_speed * base };
    if let Some(a) = &client.assets {
        rig.cfg = a.ui.camera.clone();
    }
    match v.phase {
        Phase::Combat => {
            if let Some(c) = &v.combat {
                if rig.view != View::Combat && rig.view != View::Codex {
                    rig.resume = if rig.view == View::Overview { View::Map } else { rig.view };
                    rig.combat_tile = c.tile;
                    rig.go(View::Combat);
                    ui.0 += 1;
                } else if rig.combat_tile != c.tile {
                    rig.combat_tile = c.tile;
                    rig.restart();
                }
            }
        }
        _ => {
            if rig.view == View::Combat {
                let back = rig.resume;
                rig.go(back);
                ui.0 += 1;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn camera_input(
    mut rig: ResMut<CamRig>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    touches: Res<Touches>,
    mut drag: ResMut<DragGuard>,
    mut press_travel: Local<f32>,
    mut pinch: Local<Option<f32>>,
    screen: Res<State<Screen>>,
    hovered_ui: Query<&bevy::picking::hover::Hovered, With<crate::hud::BlocksCamera>>,
    mut ui: ResMut<UiVersion>,
    ui_scale: Res<UiScale>,
) {
    if *screen.get() != Screen::Game {
        return;
    }
    let over_ui = hovered_ui.iter().any(|h| h.get());
    if buttons.just_pressed(MouseButton::Left) {
        *press_travel = 0.0;
        drag.dragged = false;
    }
    let mut zoom = 0.0;
    if !over_ui {
        zoom = match scroll.unit {
            MouseScrollUnit::Line => scroll.delta.y,
            MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
        } * rig.cfg.zoom_speed;
    }
    let ts: Vec<_> = touches.iter().collect();
    if ts.len() == 2 {
        let d = ts[0].position().distance(ts[1].position());
        if let Some(prev) = *pinch {
            zoom += (d - prev) / ui_scale.0 / 60.0;
        }
        *pinch = Some(d);
    } else {
        *pinch = None;
    }
    let view = rig.view;
    match view {
        View::Overview => {
            if zoom > 0.5 {
                rig.go(View::Map);
                ui.0 += 1;
            }
        }
        View::Codex => {}
        _ => {
            if zoom != 0.0 {
                let (lo, hi) = (rig.cfg.min_distance, rig.cfg.max_distance.max(rig.cfg.min_distance + 1.0));
                let d = (rig.dist(view) - zoom * 1.2).clamp(lo, hi);
                if d >= hi - 0.5 && zoom < 0.0 {
                    rig.dists.remove(&view);
                    rig.go(View::Overview);
                    ui.0 += 1;
                    return;
                }
                rig.dists.insert(view, d);
            }
            let mut delta = Vec2::ZERO;
            if buttons.pressed(MouseButton::Left) && !over_ui {
                delta = motion.delta;
            } else if ts.len() == 1 {
                delta = ts[0].delta() / ui_scale.0;
            }
            if delta != Vec2::ZERO {
                *press_travel += delta.length();
                if *press_travel > 8.0 {
                    drag.dragged = true;
                    let k = rig.dist(view) * 0.0016 * rig.cfg.pan_speed;
                    if rig.pan(Vec3::new(-delta.x * k, 0.0, -delta.y * k)) {
                        ui.0 += 1;
                    }
                }
            }
        }
    }
}

fn ease(t: f32) -> f32 {
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

fn animate_camera(time: Res<Time>, mut rig: ResMut<CamRig>, mut cam: Query<&mut Transform, With<MainCamera>>) {
    let Ok(mut tf) = cam.single_mut() else { return };
    let target = rig.pose(rig.view);
    let k = (time.delta_secs() * 12.0).min(1.0);
    if rig.t < 1.0 {
        rig.goal = (rig.goal.0.lerp(target.0, k), rig.goal.1.lerp(target.1, k));
        let goal = rig.goal;
        rig.t = (rig.t + time.delta_secs() * rig.anim_speed / rig.dur).min(1.0);
        let e = ease(rig.t);
        let (fp, fl) = rig.from;
        let travel = fl.distance(goal.1);
        // Arc upward mid-flight: the "unzoom, pan, zoom in" move.
        let lift = (std::f32::consts::PI * rig.t).sin() * (travel * 0.45).min(14.0);
        rig.current = (fp.lerp(goal.0, e) + Vec3::Y * lift, fl.lerp(goal.1, e));
    } else {
        rig.current = (rig.current.0.lerp(target.0, k), rig.current.1.lerp(target.1, k));
    }
    let (pos, look) = rig.current;
    *tf = Transform::from_translation(pos).looking_at(look, Vec3::Y);
}

fn idle_orbit(time: Res<Time>, mut rig: ResMut<CamRig>, mut cam: Query<&mut Transform, With<MainCamera>>) {
    let a = time.elapsed_secs() * 0.05;
    rig.view = View::Overview;
    rig.t = 1.0;
    rig.current = (Vec3::new(a.sin() * 34.0, 24.0, a.cos() * 34.0), Vec3::ZERO);
    if let Ok(mut tf) = cam.single_mut() {
        *tf = Transform::from_translation(rig.current.0).looking_at(rig.current.1, Vec3::Y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_hero_list_can_be_scrolled_to_its_end() {
        let mut rig = CamRig { view: View::Heroes, heroes_bottom: 40.0, ..default() };
        for _ in 0..100 {
            rig.pan(Vec3::Z);
        }
        assert_eq!(rig.view, View::Heroes);
        assert!((rig.pose(View::Heroes).1.z - 40.0).abs() < 1e-3);
    }

    #[test]
    fn dragging_reaches_every_station_without_a_jump() {
        for target in [View::Market, View::Heroes, View::Deck] {
            let mut rig = CamRig { view: View::Map, ..default() };
            let step = (base_look(target) - base_look(View::Map)) / 100.0;
            for _ in 0..100 {
                let before = rig.pose(rig.view).1;
                rig.pan(step);
                assert!(rig.pose(rig.view).1.distance(before + step) < 1e-3);
            }
            assert_eq!(rig.view, target);
            assert!(!rig.offsets.contains_key(&View::Map));
        }
    }
}
