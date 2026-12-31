//! Player graphics options for weaker hardware. Saved with the other
//! preferences and applied live from the in-game Settings panel.

use std::collections::HashMap;
use std::time::Duration;

use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder, DirectionalLightShadowMap};
use bevy::prelude::*;
use bevy::winit::{UpdateMode, WinitSettings};

use crate::camera::MainCamera;
use crate::{UiAction, UiVersion, prefs};

const PREF: &str = "graphics";
/// Render resolution choices, percent of the screen's (browser only).
const RESOLUTIONS: [u32; 3] = [100, 75, 50];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shadows {
    Off,
    Low,
    High,
}

#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct Gfx {
    pub shadows: Shadows,
    pub antialiasing: bool,
    /// Surface relief and the warm fill light.
    pub effects: bool,
    pub resolution: u32,
    pub limit_fps: bool,
    /// The map as flat pieces: no tile sides or 3D models.
    pub flat_board: bool,
}

const HIGH: Gfx = Gfx { shadows: Shadows::High, antialiasing: true, effects: true, resolution: 100, limit_fps: false, flat_board: false };
const MEDIUM: Gfx = Gfx { shadows: Shadows::Low, ..HIGH };
const LOW: Gfx = Gfx { shadows: Shadows::Off, antialiasing: false, effects: false, resolution: if cfg!(target_arch = "wasm32") { 75 } else { 100 }, limit_fps: true, flat_board: true };

/// One row of the graphics settings; choosing it steps to the next value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GfxOption {
    Preset,
    Shadows,
    Antialiasing,
    Effects,
    Resolution,
    FrameRate,
    Board,
}

impl Gfx {
    /// (option, label, current value) for every row this platform supports.
    pub fn rows(&self) -> Vec<(GfxOption, &'static str, String)> {
        let on = |b: bool| if b { "On" } else { "Off" }.to_string();
        let preset = match *self {
            HIGH => "High",
            MEDIUM => "Medium",
            LOW => "Low",
            _ => "Custom",
        };
        let mut rows = vec![
            (GfxOption::Preset, "Quality", preset.to_string()),
            (GfxOption::Board, "Map pieces", if self.flat_board { "Flat" } else { "3D" }.to_string()),
            (GfxOption::Shadows, "Shadows", format!("{:?}", self.shadows)),
            (GfxOption::Antialiasing, "Anti-aliasing", on(self.antialiasing)),
            (GfxOption::Effects, "Lighting detail", on(self.effects)),
            (GfxOption::FrameRate, "Frame rate", if self.limit_fps { "30" } else { "Max" }.to_string()),
        ];
        if cfg!(target_arch = "wasm32") {
            rows.insert(1, (GfxOption::Resolution, "Resolution", format!("{}%", self.resolution)));
        }
        rows
    }

    fn cycle(&mut self, option: GfxOption) {
        match option {
            GfxOption::Preset => {
                *self = match *self {
                    HIGH => MEDIUM,
                    MEDIUM => LOW,
                    _ => HIGH,
                }
            }
            GfxOption::Shadows => {
                self.shadows = match self.shadows {
                    Shadows::High => Shadows::Low,
                    Shadows::Low => Shadows::Off,
                    Shadows::Off => Shadows::High,
                }
            }
            GfxOption::Antialiasing => self.antialiasing = !self.antialiasing,
            GfxOption::Effects => self.effects = !self.effects,
            GfxOption::Resolution => {
                let i = RESOLUTIONS.iter().position(|r| *r == self.resolution).unwrap_or(0);
                self.resolution = RESOLUTIONS[(i + 1) % RESOLUTIONS.len()];
            }
            GfxOption::FrameRate => self.limit_fps = !self.limit_fps,
            GfxOption::Board => self.flat_board = !self.flat_board,
        }
    }

    fn encode(&self) -> String {
        format!("{} {} {} {} {} {}", self.shadows as u8, self.antialiasing as u8, self.effects as u8, self.resolution, self.limit_fps as u8, self.flat_board as u8)
    }

    fn decode(s: &str) -> Option<Self> {
        let v: Vec<u32> = s.split_whitespace().map(|x| x.parse().ok()).collect::<Option<_>>()?;
        let [shadows, aa, effects, resolution, fps, flat] = v[..] else { return None };
        Some(Self {
            shadows: match shadows {
                0 => Shadows::Off,
                1 => Shadows::Low,
                _ => Shadows::High,
            },
            antialiasing: aa != 0,
            effects: effects != 0,
            resolution: if RESOLUTIONS.contains(&resolution) { resolution } else { 100 },
            limit_fps: fps != 0,
            flat_board: flat != 0,
        })
    }
}

impl Default for Gfx {
    fn default() -> Self {
        prefs::load(PREF).and_then(|s| Self::decode(&s)).unwrap_or(HIGH)
    }
}

pub struct GfxPlugin;

impl Plugin for GfxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Gfx>().add_systems(Update, (gfx_actions, apply, apply_materials).chain());
    }
}

fn gfx_actions(mut actions: MessageReader<UiAction>, mut gfx: ResMut<Gfx>, mut ui: ResMut<UiVersion>) {
    for a in actions.read() {
        if let UiAction::Graphics(option) = a {
            gfx.cycle(*option);
            prefs::save(PREF, &gfx.encode());
            ui.0 += 1;
        }
    }
}

fn apply(
    mut commands: Commands,
    gfx: Res<Gfx>,
    camera: Query<Entity, With<MainCamera>>,
    mut sun: Query<(&mut DirectionalLight, &mut CascadeShadowConfig)>,
    mut fill: Query<&mut Visibility, With<PointLight>>,
    mut shadow_map: ResMut<DirectionalLightShadowMap>,
    mut winit: ResMut<WinitSettings>,
    mut ui_scale: ResMut<UiScale>,
) {
    if !gfx.is_changed() {
        return;
    }
    for camera in &camera {
        commands.entity(camera).insert(if gfx.antialiasing { Msaa::Sample4 } else { Msaa::Off });
    }
    let low = gfx.shadows == Shadows::Low;
    shadow_map.size = if low { 1024 } else { 2048 };
    for (mut light, mut cascades) in &mut sun {
        light.shadow_maps_enabled = gfx.shadows != Shadows::Off;
        *cascades = if low {
            CascadeShadowConfigBuilder { num_cascades: 1, maximum_distance: 80.0, ..default() }.build()
        } else {
            default()
        };
    }
    for mut v in &mut fill {
        *v = if gfx.effects { Visibility::Inherited } else { Visibility::Hidden };
    }
    *winit = if gfx.limit_fps {
        // Input does not wake the loop early, so the limit holds while the mouse moves.
        let mode = UpdateMode::Reactive {
            wait: Duration::from_secs_f64(1.0 / 30.0),
            react_to_device_events: false,
            react_to_user_events: false,
            react_to_window_events: false,
        };
        WinitSettings { focused_mode: mode, unfocused_mode: mode }
    } else {
        WinitSettings::game()
    };
    ui_scale.0 = set_resolution(gfx.resolution);
}

/// Strip (or restore) normal maps, including on materials created later.
fn apply_materials(gfx: Res<Gfx>, mut mats: ResMut<Assets<StandardMaterial>>, mut removed: Local<HashMap<AssetId<StandardMaterial>, Handle<Image>>>, mut seen: Local<usize>) {
    if !gfx.is_changed() && *seen == mats.len() {
        return;
    }
    *seen = mats.len();
    let ids: Vec<_> = mats
        .iter()
        .filter(|(id, m)| if gfx.effects { removed.contains_key(id) } else { m.normal_map_texture.is_some() })
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        let Some(mut m) = mats.get_mut(id) else { continue };
        if gfx.effects {
            m.normal_map_texture = removed.remove(&id);
        } else if let Some(map) = m.normal_map_texture.take() {
            removed.insert(id, map);
        }
    }
}

/// Render fewer pixels: lay the canvas out smaller and stretch it back over the
/// page with CSS. Returns the UI scale that keeps widgets the same size.
#[cfg(target_arch = "wasm32")]
fn set_resolution(percent: u32) -> f32 {
    use wasm_bindgen::JsCast;
    let scale = percent as f32 / 100.0;
    let canvas = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("rex-silvae"));
    let Some(canvas) = canvas.and_then(|c| c.dyn_into::<web_sys::HtmlElement>().ok()) else { return 1.0 };
    let style = canvas.style();
    let size = format!("{percent}%");
    let _ = style.set_property_with_priority("width", &size, "important");
    let _ = style.set_property_with_priority("height", &size, "important");
    let _ = style.set_property("transform-origin", "0 0");
    let _ = style.set_property("transform", &format!("scale({})", 1.0 / scale));
    scale
}

/// Native windows render at their own size.
#[cfg(not(target_arch = "wasm32"))]
fn set_resolution(_percent: u32) -> f32 {
    1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_saving_and_presets_cycle() {
        let mut gfx = HIGH;
        for expected in [MEDIUM, LOW, HIGH] {
            gfx.cycle(GfxOption::Preset);
            assert_eq!(gfx, expected);
            assert_eq!(Gfx::decode(&gfx.encode()), Some(expected));
        }
    }
}
