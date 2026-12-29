//! Visual theme: fonts, icons, palette and small UI-building helpers.

use std::collections::HashMap;
use std::path::PathBuf;

use bevy::image::{ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::text::{FontSize, FontSource};
use bevy::ui::widget::InlineImage;
use rexsilvae_shared::assets::{MarkupSpan, parse_markup};
use rexsilvae_shared::types::{Material, Resources};

use crate::UiAction;

pub const INK: Color = Color::srgb(0.95, 0.92, 0.84);
pub const MUTED: Color = Color::srgb(0.70, 0.74, 0.66);
pub const GOLD: Color = Color::srgb(0.91, 0.78, 0.48);
pub const PANEL: Color = Color::srgba(0.09, 0.13, 0.10, 0.94);
pub const PANEL_LIGHT: Color = Color::srgba(0.15, 0.21, 0.16, 0.96);
pub const LINE: Color = Color::srgb(0.27, 0.38, 0.29);
pub const BUTTON: Color = Color::srgb(0.25, 0.45, 0.30);
pub const BUTTON_DANGER: Color = Color::srgb(0.55, 0.22, 0.20);
pub const PAPER: Color = Color::srgb(0.96, 0.92, 0.82);
pub const PAPER_INK: Color = Color::srgb(0.16, 0.13, 0.10);
pub const FLASH: Color = Color::srgb(1.0, 0.86, 0.35);

pub fn hex_color(s: &str) -> Color {
    Srgba::hex(s.trim_start_matches('#')).map(Color::from).unwrap_or(Color::srgb(0.5, 0.5, 0.5))
}

pub fn darken(c: Color, k: f32) -> Color {
    let s = c.to_srgba();
    Color::srgba(s.red * k, s.green * k, s.blue * k, s.alpha)
}

pub fn with_alpha(c: Color, a: f32) -> Color {
    c.with_alpha(a)
}

#[derive(Resource, Clone)]
pub struct Fonts {
    pub regular: Handle<Font>,
    pub bold: Handle<Font>,
    pub serif: Handle<Font>,
}

#[derive(Resource, Clone, Default)]
pub struct Icons {
    pub map: HashMap<String, Handle<Image>>,
}

impl Icons {
    pub fn get(&self, name: &str) -> Handle<Image> {
        self.map.get(name).cloned().unwrap_or_default()
    }
}

/// Root of the on-disk assets folder (for existence checks of optional art).
#[derive(Resource, Clone)]
pub struct AssetsRoot(pub PathBuf);

impl AssetsRoot {
    /// Resolve a config-relative illustration path to an asset path if the file exists.
    pub fn art(&self, folder: &str, rel: &str) -> Option<String> {
        let rel = if rel.is_empty() { "ilustration.png" } else { rel.trim_start_matches("./") };
        let path = format!("{folder}/{rel}");
        self.exists(&path).then_some(path)
    }

    /// Browser builds cannot stat files; the server serves /assets and missing
    /// art simply renders blank.
    pub fn exists(&self, path: &str) -> bool {
        if cfg!(target_arch = "wasm32") { true } else { self.0.join(path).exists() }
    }
}

/// Cache of loaded illustration handles.
#[derive(Resource, Default)]
pub struct ArtCache {
    pub map: HashMap<String, Handle<Image>>,
}

impl ArtCache {
    pub fn get(&mut self, server: &AssetServer, root: &AssetsRoot, folder: &str, rel: &str) -> Option<Handle<Image>> {
        let path = root.art(folder, rel)?;
        Some(self.map.entry(path.clone()).or_insert_with(|| server.load(path)).clone())
    }
}

/// Textures still waiting for their mip chain.
#[derive(Resource, Default)]
pub struct PendingMipmaps(pub Vec<Handle<Image>>);

/// Make every material bind its textures again, after one was replaced.
pub fn touch_materials(mats: &mut Assets<StandardMaterial>) {
    let ids: Vec<_> = mats.ids().collect();
    for id in ids {
        if let Some(material) = mats.get_mut(id) {
            // `into_inner` marks the asset as modified.
            material.into_inner();
        }
    }
}

/// Images load without mipmaps, which shimmers badly when drawn small, so build
/// the chain once each texture arrives.
pub fn mipmap_textures(mut pending: ResMut<PendingMipmaps>, mut images: ResMut<Assets<Image>>, mut mats: ResMut<Assets<StandardMaterial>>) {
    if pending.0.is_empty() {
        return;
    }
    let before = pending.0.len();
    pending.0.retain(|texture| {
        let Some(mut image) = images.get_mut(texture) else { return true };
        add_mipmaps(&mut image);
        false
    });
    if pending.0.len() != before {
        touch_materials(&mut mats);
    }
}

/// Append box-filtered mip levels to an RGBA8 image. Colours are weighted by
/// alpha so that transparent pixels do not darken edges.
pub fn add_mipmaps(image: &mut Image) {
    let (mut w, mut h) = (image.width() as usize, image.height() as usize);
    if image.texture_descriptor.mip_level_count > 1 {
        return;
    }
    let Some(data) = image.data.as_mut().filter(|d| d.len() == w * h * 4) else { return };
    let (mut start, mut levels) = (0, 1);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        for y in 0..nh {
            for x in 0..nw {
                let (x0, x1) = ((2 * x).min(w - 1), (2 * x + 1).min(w - 1));
                let (y0, y1) = ((2 * y).min(h - 1), (2 * y + 1).min(h - 1));
                let (mut sum, mut alpha) = ([0u32; 3], 0u32);
                for at in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| start + (y * w + x) * 4) {
                    let a = data[at + 3] as u32;
                    for c in 0..3 {
                        sum[c] += data[at + c] as u32 * a;
                    }
                    alpha += a;
                }
                for c in sum {
                    data.push(((c + alpha / 2) / alpha.max(1)) as u8);
                }
                data.push(((alpha + 2) / 4) as u8);
            }
        }
        start += w * h * 4;
        (w, h) = (nw, nh);
        levels += 1;
    }
    image.texture_descriptor.mip_level_count = levels;
}

/// Load a picture with smooth (trilinear, anisotropic) sampling and mipmaps.
pub fn load_smooth(commands: &mut Commands, server: &AssetServer, path: String) -> Handle<Image> {
    let handle: Handle<Image> = server.load_builder().with_settings(|s: &mut ImageLoaderSettings| s.sampler = smooth_sampler()).load(path);
    queue_mipmaps(commands, vec![handle.clone()]);
    handle
}

pub fn queue_mipmaps(commands: &mut Commands, textures: Vec<Handle<Image>>) {
    commands.queue(move |world: &mut World| world.get_resource_or_init::<PendingMipmaps>().0.extend(textures));
}

pub fn smooth_sampler() -> ImageSampler {
    let mut sampler = ImageSamplerDescriptor::linear();
    sampler.set_anisotropic_filter(8);
    ImageSampler::Descriptor(sampler)
}

pub fn setup_theme(mut commands: Commands, server: Res<AssetServer>, root: Res<AssetsRoot>) {
    let font = |name: &str| -> Handle<Font> {
        let p = format!("ui/fonts/{name}");
        if root.exists(&p) { server.load(p) } else { Handle::default() }
    };
    // One face for everything: see `tools/make_font.py`.
    let game = font("RexSilvaeDisplay.ttf");
    commands.insert_resource(Fonts { regular: game.clone(), bold: game.clone(), serif: game });
    let mut icons = Icons::default();
    for name in ["ap", "food", "wood", "metal", "steel", "salt", "draw", "supply", "hp", "star", "win", "move", "recruit", "build", "explore", "integrate", "destroyed", "discard", "store", "heal"] {
        let p = format!("ui/icons/{name}.png");
        if root.exists(&p) {
            icons.map.insert(name.to_string(), load_smooth(&mut commands, &server, p));
        }
    }
    commands.insert_resource(icons);
}

pub fn font(handle: &Handle<Font>, size: f32) -> TextFont {
    TextFont { font: FontSource::Handle(handle.clone()), font_size: FontSize::Px(size), ..default() }
}

pub fn txt(fonts: &Fonts, s: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(s.into()), font(&fonts.regular, size), TextColor(color))
}

pub fn bold(fonts: &Fonts, s: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(s.into()), font(&fonts.bold, size), TextColor(color))
}

pub fn serif(fonts: &Fonts, s: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(s.into()), font(&fonts.serif, size), TextColor(color))
}

/// Card rules text with `<food>`-style keywords rendered as an inline icon
/// followed by a bold colored word.
pub fn rich_text(parent: &mut ChildSpawnerCommands, fonts: &Fonts, icons: &Icons, text: &str, size: f32, color: Color) {
    parent.spawn((Text::default(), font(&fonts.regular, size), TextColor(color))).with_children(|t| {
        for span in parse_markup(text) {
            match span {
                MarkupSpan::Text(s) => {
                    t.spawn((TextSpan::new(s), font(&fonts.regular, size), TextColor(color)));
                }
                MarkupSpan::Keyword { label, color: c } => {
                    if let Some(icon) = icons.map.get(&label.to_lowercase()) {
                        t.spawn(InlineImage { image: icon.clone(), width: Some(size * 1.25), height: Some(size * 1.25), ..default() });
                    }
                    t.spawn((TextSpan::new(label), font(&fonts.bold, size), TextColor(darken(hex_color(c), 0.8))));
                }
            }
        }
    });
}


pub fn material_icon(m: Material) -> &'static str {
    m.key()
}

/// A row of `[icon] n` entries for a cost/reward bag.
pub fn cost_row(parent: &mut ChildSpawnerCommands, fonts: &Fonts, icons: &Icons, res: &Resources, size: f32, color: Color) {
    parent
        .spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(6.0), align_items: AlignItems::Center, flex_wrap: FlexWrap::Wrap, ..default() })
        .with_children(|row| {
            let mut any = false;
            for (m, v) in res.nonzero() {
                any = true;
                row.spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: px(2.0), ..default() })
                    .with_children(|c| {
                        c.spawn((ImageNode::new(icons.get(material_icon(m))), Node { width: px(size + 4.0), height: px(size + 4.0), ..default() }));
                        c.spawn(bold(fonts, v.to_string(), size, color));
                    });
            }
            if !any {
                row.spawn(txt(fonts, "free", size * 0.9, color));
            }
        });
}

/// Standard clickable button.
pub fn button(parent: &mut ChildSpawnerCommands, fonts: &Fonts, label: &str, action: UiAction, bg: Color, size: f32) -> Entity {
    parent
        .spawn((
            Node {
                padding: UiRect::axes(px(size * 0.9), px(size * 0.45)),
                min_height: px(size * 2.4),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(with_alpha(INK, 0.35)),
            action,
            Hoverable,
        ))
        .with_children(|b| {
            b.spawn(bold(fonts, label, size, INK));
        })
        .id()
}

pub fn disabled_button(parent: &mut ChildSpawnerCommands, fonts: &Fonts, label: &str, size: f32) {
    parent
        .spawn((
            Node {
                padding: UiRect::axes(px(size * 0.9), px(size * 0.45)),
                min_height: px(size * 2.4),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.3, 0.3, 0.3, 0.6)),
        ))
        .with_children(|b| {
            b.spawn(bold(fonts, label, size, MUTED));
        });
}

pub fn panel_node() -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        padding: UiRect::all(px(14.0)),
        row_gap: px(8.0),
        border: UiRect::all(px(1.5)),
        border_radius: BorderRadius::all(px(14.0)),
        ..default()
    }
}

/// Marker: brighten on hover (hover state tracked by picking's `Hovered`).
#[derive(Component, Default)]
#[require(bevy::picking::hover::Hovered)]
pub struct Hoverable;

/// Marker: valid click target that flashes with an animated border.
#[derive(Component)]
pub struct Flashing;

pub fn flash_system(time: Res<Time>, mut q: Query<(&mut Outline,), With<Flashing>>) {
    let t = (time.elapsed_secs() * 4.0).sin() * 0.5 + 0.5;
    for (mut o,) in &mut q {
        o.color = FLASH.with_alpha(0.35 + 0.65 * t);
        o.width = px(2.0 + 2.0 * t);
    }
}

pub fn flash_outline() -> Outline {
    Outline { width: px(3.0), offset: px(2.0), color: FLASH }
}
