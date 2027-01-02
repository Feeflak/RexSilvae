//! Faces of cards, combat orders and hero boards (bevy_ui), drawn into textures
//! by `card3d`.

use bevy::prelude::*;
use rexsilvae_shared::assets::{ActionSpec, AssetPack};
use rexsilvae_shared::combat::stats;
use rexsilvae_shared::state::GameView;
use rexsilvae_shared::types::{CardKind, Effect, Effects, Hero, Resources, Side, Slot};

use crate::theme::*;

pub struct Ctx<'a> {
    pub fonts: &'a Fonts,
    pub icons: &'a Icons,
    pub assets: &'a AssetPack,
    pub art: &'a mut ArtCache,
    pub server: &'a AssetServer,
    pub root: &'a AssetsRoot,
}

pub const CARD_W: f32 = 158.0;
pub const CARD_H: f32 = 232.0;

fn tier_stars(tier: i32) -> String {
    "★".repeat(tier.clamp(0, 5) as usize)
}

struct Face<'a> {
    title: &'a str,
    tier: i32,
    accent: &'a str,
    /// Small line under the illustration ("Primary · Rogue").
    line: String,
    texts: Vec<String>,
    flavor: &'a str,
    art: (String, &'a str),
    /// Cost to play an action card.
    play: Option<Resources>,
    price: Resources,
    /// Cost of mending an item with an action card.
    repair: Option<Resources>,
    /// Strip along the bottom edge.
    strip: Vec<(String, Color)>,
}

/// Rules text of an action, led by its name.
pub fn action_text(a: &ActionSpec) -> String {
    format!("{}: {}", a.name, a.describe())
}

fn face<'a>(assets: &'a AssetPack, kind: CardKind, id: &str, uses: Option<i32>) -> Option<Face<'a>> {
    Some(match kind {
        CardKind::Action => {
            let c = assets.card(id)?;
            Face {
                title: &c.required.title,
                tier: c.required.tier,
                accent: &c.required.accent,
                line: String::new(),
                texts: vec![c.required.description.clone()],
                flavor: &c.required.flavor,
                art: (format!("action_cards/cards/{id}"), &c.required.ilustration),
                play: Some(c.parsed.cost.clone()),
                price: c.buy.abs(),
                repair: None,
                strip: vec![],
            }
        }
        CardKind::Item => {
            let c = assets.item(id)?;
            let classes: Vec<&str> = c.required.classes.iter().map(|k| assets.hero_title(k)).collect();
            let who = if classes.is_empty() { String::new() } else { format!(" · {} only", classes.join(", ")) };
            let mut texts = vec![c.describe_bonus()];
            texts.extend(c.actions.iter().map(action_text));
            texts.retain(|t| !t.is_empty());
            if texts.is_empty() {
                texts.push("Takes hits that would kill its wearer.".into());
            }
            let max = c.required.uses;
            let left = uses.unwrap_or(max);
            let strip = if left == 0 {
                ("BROKEN".into(), Color::srgb(1.0, 0.45, 0.4))
            } else {
                (format!("Uses {left}/{max}"), if left < max { Color::srgb(1.0, 0.8, 0.45) } else { INK })
            };
            Face {
                title: &c.required.title,
                tier: c.required.tier,
                accent: &c.required.accent,
                line: format!("{}{who}", c.required.slot.name()),
                texts,
                flavor: &c.required.flavor,
                art: (format!("item_cards/cards/{id}"), &c.required.ilustration),
                play: None,
                price: c.buy.abs(),
                repair: c.repair_cost(&Resources::default()),
                strip: vec![strip],
            }
        }
        CardKind::Hero => {
            let c = assets.hero(id)?;
            let mut texts: Vec<String> = c.actions.iter().map(action_text).collect();
            texts.push(c.describe_modifiers());
            texts.retain(|t| !t.is_empty());
            Face {
                title: &c.required.title,
                tier: c.required.tier,
                accent: &c.required.accent,
                line: String::new(),
                texts,
                flavor: &c.required.flavor,
                art: (format!("hero_cards/cards/{id}"), &c.required.ilustration),
                play: None,
                price: c.buy.abs(),
                repair: None,
                strip: vec![
                    (format!("♥{}", c.stats.hp), Color::srgb(1.0, 0.55, 0.5)),
                    (format!("Init {}", c.stats.initiative), Color::srgb(0.75, 0.85, 1.0)),
                    (format!("+{}/rd", c.stats.regen), Color::srgb(0.6, 0.95, 0.65)),
                ],
            }
        }
    })
}

/// Draw a card of any kind at `s` times its layout size.
pub fn spawn_card(parent: &mut ChildSpawnerCommands, ctx: &mut Ctx, kind: CardKind, id: &str, s: f32, show_price: bool, uses: Option<i32>) {
    let Some(face) = face(ctx.assets, kind, id, uses) else { return };
    let art = ctx.art.get(ctx.server, ctx.root, &face.art.0, face.art.1);
    let accent = hex_color(face.accent);
    let border = match face.tier {
        0 | 1 => 2.0,
        2 => 3.0,
        3 => 3.5,
        _ => 4.5,
    } * s;
    let paper = match kind {
        _ if face.tier >= 4 => Color::srgb(0.98, 0.93, 0.76),
        CardKind::Action => PAPER,
        CardKind::Item => Color::srgb(0.90, 0.92, 0.90),
        CardKind::Hero => Color::srgb(0.94, 0.90, 0.86),
    };
    let words: usize = face.texts.iter().map(|t| t.len()).sum();
    // Wordy cards get a smaller picture and smaller type.
    let (art_h, text) = match words {
        0..=70 => (0.34, 10.5),
        71..=110 => (0.27, 10.0),
        111..=160 => (0.19, 9.2),
        161..=205 => (0.14, 8.6),
        _ => (0.10, 8.0),
    };
    let (fonts, icons) = (ctx.fonts, ctx.icons);
    let strip_h = if face.strip.is_empty() { 0.0 } else { 24.0 };
    parent
        .spawn((
            Node {
                width: px(CARD_W * s),
                height: px(CARD_H * s),
                flex_direction: FlexDirection::Column,
                padding: UiRect { left: px(5.0 * s), right: px(5.0 * s), top: px(5.0 * s), bottom: px((5.0 + strip_h) * s) },
                row_gap: px(3.0 * s),
                border: UiRect::all(px(border)),
                border_radius: BorderRadius::all(px(10.0 * s)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(paper),
            BorderColor::all(accent),
        ))
        .with_children(|c| {
            c.spawn(Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Center, ..default() }).with_children(|h| {
                // The title gets whatever the stars leave and wraps inside it.
                // A very long word cannot wrap, so it gets smaller type.
                let long_word = face.title.split_whitespace().any(|w| w.len() >= 13);
                let size = if long_word { 11.0 } else { 12.5 };
                h.spawn((bold(fonts, face.title, size * s, PAPER_INK), Node { flex_grow: 1.0, flex_basis: px(0), min_width: px(0), ..default() }));
                h.spawn((txt(fonts, tier_stars(face.tier), 10.0 * s, darken(accent, 0.8)), Node { flex_shrink: 0.0, ..default() }));
            });
            let art_node = Node { width: percent(100), height: px(CARD_H * art_h * s), flex_shrink: 0.0, border_radius: BorderRadius::all(px(6.0 * s)), border: UiRect::all(px(1.0)), ..default() };
            match art {
                Some(img) => c.spawn((ImageNode::new(img), art_node, BorderColor::all(darken(accent, 0.6)))),
                None => c.spawn((art_node, BackgroundColor(darken(accent, 0.7)))),
            };
            let cost = |c: &mut ChildSpawnerCommands, label: &str, res: &Resources| {
                c.spawn(Node { column_gap: px(4.0 * s), align_items: AlignItems::Center, flex_shrink: 0.0, ..default() }).with_children(|r| {
                    r.spawn(txt(fonts, label, 9.5 * s, darken(PAPER_INK, 1.6)));
                    cost_row(r, fonts, icons, res, 11.0 * s, PAPER_INK);
                });
            };
            if let Some(play) = &face.play {
                cost(c, "Play", play);
            }
            if show_price {
                cost(c, "Price", &face.price);
            }
            if let Some(repair) = &face.repair {
                cost(c, "Repair", repair);
            }
            if !face.line.is_empty() {
                c.spawn(txt(fonts, face.line.clone(), 8.8 * s, darken(accent, 0.75)));
            }
            for t in &face.texts {
                rich_text(c, fonts, icons, t, text * s, PAPER_INK);
            }
            c.spawn(Node { flex_grow: 1.0, ..default() });
            if words < 75 && !show_price && !face.flavor.is_empty() {
                c.spawn(txt(fonts, face.flavor, 8.5 * s, Color::srgb(0.42, 0.36, 0.3)));
            }
            if !face.strip.is_empty() {
                c.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: px(4.0 * s),
                        right: px(4.0 * s),
                        bottom: px(4.0 * s),
                        height: px(strip_h * s),
                        column_gap: px(8.0 * s),
                        padding: UiRect::horizontal(px(5.0 * s)),
                        border_radius: BorderRadius::all(px(6.0 * s)),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::SpaceBetween,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.1, 0.08, 0.06, 0.9)),
                ))
                .with_children(|r| {
                    for (t, color) in &face.strip {
                        r.spawn(bold(fonts, t.clone(), 13.0 * s, *color));
                    }
                });
            }
        });
}

/// The face of a battle order card.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OrderFace {
    pub title: String,
    /// Where the action comes from ("Axe · 5 uses").
    pub source: String,
    pub text: String,
    pub color: [u8; 3],
    /// Colour and number of every chosen target.
    pub targets: Vec<([u8; 3], u32)>,
    /// Warning printed at the bottom.
    pub note: String,
}

pub fn spawn_order(parent: &mut ChildSpawnerCommands, ctx: &mut Ctx, face: &OrderFace, s: f32) {
    let (fonts, icons) = (ctx.fonts, ctx.icons);
    let [r, g, b] = face.color;
    parent
        .spawn((
            Node {
                width: px(CARD_W * s),
                height: px(CARD_H * s),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::all(px(8.0 * s)),
                row_gap: px(5.0 * s),
                border: UiRect::all(px(5.0 * s)),
                border_radius: BorderRadius::all(px(10.0 * s)),
                ..default()
            },
            BackgroundColor(PAPER),
            BorderColor::all(Color::srgb_u8(r, g, b)),
        ))
        .with_children(|c| {
            let size = if face.title.len() > 14 { 16.0 } else { 20.0 };
            c.spawn((bold(fonts, face.title.clone(), size * s, darken(Color::srgb_u8(r, g, b), 0.8)), TextLayout::justify(Justify::Center)));
            if !face.source.is_empty() {
                c.spawn((txt(fonts, face.source.clone(), 11.0 * s, darken(PAPER_INK, 1.6)), TextLayout::justify(Justify::Center)));
            }
            c.spawn((Node { width: percent(80), height: px(2.0 * s), flex_shrink: 0.0, ..default() }, BackgroundColor(Color::srgb_u8(r, g, b))));
            rich_text(c, fonts, icons, &face.text, if face.text.len() > 110 { 11.5 } else { 13.5 } * s, PAPER_INK);
            c.spawn(Node { flex_grow: 1.0, ..default() });
            if !face.targets.is_empty() {
                c.spawn(Node { column_gap: px(5.0 * s), ..default() }).with_children(|row| {
                    for ([r, g, b], index) in &face.targets {
                        row.spawn((
                            Node { width: px(30.0 * s), height: px(30.0 * s), flex_shrink: 0.0, justify_content: JustifyContent::Center, align_items: AlignItems::Center, border: UiRect::all(px(2.0 * s)), border_radius: BorderRadius::all(px(6.0 * s)), ..default() },
                            BackgroundColor(Color::srgb_u8(*r, *g, *b)),
                            BorderColor::all(PAPER_INK),
                        ))
                        .with_children(|t| {
                            t.spawn(bold(fonts, index.to_string(), 17.0 * s, Color::WHITE));
                        });
                    }
                });
            }
            if !face.note.is_empty() {
                c.spawn((bold(fonts, face.note.clone(), 12.0 * s, Color::srgb(0.7, 0.15, 0.1)), TextLayout::justify(Justify::Center)));
            }
        });
}

/// Hero board size in layout pixels: 100 to a world unit.
pub const BOARD_W: f32 = 664.0;
pub const BOARD_H: f32 = 308.0;

/// Where things lie on a hero board, in world units from its centre. The hero
/// card is on the left, its numbers beside it, and the item slots on the right.
pub mod hero_board {
    use bevy::math::Vec2;

    pub const SIZE: Vec2 = Vec2::new(6.64, 3.08);
    pub const HERO_AT: Vec2 = Vec2::new(-2.32, 0.0);
    pub const HERO_SCALE: f32 = 1.72;
    pub const ITEM_SCALE: f32 = 0.95;
    /// Slots in reading order: primary, secondary, armor, then three utilities.
    pub const SLOTS: [Vec2; 6] = [
        Vec2::new(0.68, -0.735),
        Vec2::new(1.68, -0.735),
        Vec2::new(2.68, -0.735),
        Vec2::new(0.68, 0.735),
        Vec2::new(1.68, 0.735),
        Vec2::new(2.68, 0.735),
    ];
}

/// What is written on a hero board.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BoardFace {
    /// Owner's colour, sRGB.
    pub color: [u8; 3],
    pub index: u32,
    pub hp: i32,
    pub max_hp: i32,
    pub initiative: i32,
    pub regen: i32,
    /// Creatures carry nothing, so their boards show no item slots.
    pub slots: bool,
    pub effects: Vec<(Effect, i32)>,
}

impl BoardFace {
    pub fn new(view: &GameView, assets: &AssetPack, hero: &Hero, effects: &Effects) -> Self {
        let s = stats(hero, assets);
        Self {
            color: side_rgb(view, hero.owner),
            index: hero.index,
            hp: hero.hp,
            max_hp: s.hp,
            initiative: s.initiative - effects.get(Effect::Daze),
            regen: s.regen,
            slots: hero.owner != Side::Neutral,
            effects: effects.iter().collect(),
        }
    }
}

pub fn spawn_board(parent: &mut ChildSpawnerCommands, ctx: &mut Ctx, face: &BoardFace, s: f32) {
    let fonts = ctx.fonts;
    let [r, g, b] = face.color;
    // Darkened so the white print stays readable on any colour.
    let tint = darken(Color::srgb_u8(r, g, b), 0.6);
    if let Some(shade) = ctx.art.get(ctx.server, ctx.root, "army_board", "shade.png") {
        parent.spawn((ImageNode::new(shade).with_color(tint), Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() }));
    }
    let faint = Color::srgba(1.0, 1.0, 1.0, 0.45);
    for (i, at) in hero_board::SLOTS.iter().enumerate().filter(|_| face.slots) {
        let slot = [Slot::Primary, Slot::Secondary, Slot::Armor, Slot::Utility][i.min(3)];
        let (w, h) = (CARD_W / 158.0 * 100.0 * hero_board::ITEM_SCALE, CARD_H / 158.0 * 100.0 * hero_board::ITEM_SCALE);
        parent
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: px((BOARD_W / 2.0 + at.x * 100.0 - w / 2.0) * s),
                    top: px((BOARD_H / 2.0 + at.y * 100.0 - h / 2.0) * s),
                    width: px(w * s),
                    height: px(h * s),
                    border: UiRect::all(px(1.5 * s)),
                    border_radius: BorderRadius::all(px(7.0 * s)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BorderColor::all(faint),
            ))
            .with_children(|p| {
                p.spawn(txt(fonts, slot.name(), 14.0 * s, faint));
            });
    }
    let shadow = TextShadow { offset: Vec2::splat(1.5 * s), color: Color::srgba(0.0, 0.0, 0.0, 0.85) };
    parent
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: px(190.0 * s),
            top: px(12.0 * s),
            width: px(if face.slots { 158.0 } else { 420.0 } * s),
            bottom: px(8.0 * s),
            flex_direction: FlexDirection::Column,
            row_gap: px(3.0 * s),
            ..default()
        })
        .with_children(|c| {
            c.spawn(Node { column_gap: px(8.0 * s), align_items: AlignItems::Center, ..default() }).with_children(|r| {
                r.spawn((bold(fonts, face.index.to_string(), 36.0 * s, Color::WHITE), shadow));
                let hurt = face.hp * 3 <= face.max_hp;
                r.spawn((bold(fonts, format!("♥{}/{}", face.hp, face.max_hp), 24.0 * s, if hurt { Color::srgb(1.0, 0.45, 0.4) } else { Color::WHITE }), shadow));
            });
            c.spawn((Node { width: percent(100), height: px(9.0 * s), flex_shrink: 0.0, border_radius: BorderRadius::all(px(4.0 * s)), ..default() }, BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)))).with_children(|bar| {
                let full = 100.0 * face.hp.max(0) as f32 / face.max_hp.max(1) as f32;
                bar.spawn((Node { width: percent(full), height: percent(100), border_radius: BorderRadius::all(px(4.0 * s)), ..default() }, BackgroundColor(Color::srgb(0.88, 0.28, 0.25))));
            });
            c.spawn((bold(fonts, format!("Initiative {}", face.initiative), 17.0 * s, Color::srgb(0.8, 0.9, 1.0)), shadow));
            c.spawn((bold(fonts, format!("Regen +{}", face.regen), 17.0 * s, Color::srgb(0.7, 0.98, 0.72)), shadow));
            c.spawn(Node { flex_wrap: FlexWrap::Wrap, column_gap: px(4.0 * s), row_gap: px(4.0 * s), margin: UiRect::top(px(3.0 * s)), ..default() }).with_children(|w| {
                // Few effects are shown big enough to read across the table.
                let size = if face.effects.len() <= 4 { 17.0 } else { 12.0 };
                for (e, n) in &face.effects {
                    w.spawn((
                        Node { padding: UiRect::axes(px(6.0 * s), px(2.0 * s)), border_radius: BorderRadius::all(px(6.0 * s)), ..default() },
                        BackgroundColor(darken(hex_color(e.color()), 0.72)),
                    ))
                    .with_children(|t| {
                        t.spawn(bold(fonts, format!("{} {n}", e.name()), size * s, Color::WHITE));
                    });
                }
            });
        });
}

pub fn side_rgb(view: &GameView, side: Side) -> [u8; 3] {
    let color = match side {
        Side::Player(p) => view.players.get(p).map(|pl| hex_color(&pl.color)).unwrap_or(MUTED),
        Side::Neutral => hex_color("#7f8c8d"),
    };
    let [r, g, b, _] = color.to_srgba().to_u8_array();
    [r, g, b]
}

/// "Ada's Rogue" / "Grey Wolf 3".
pub fn hero_title(view: &GameView, assets: &AssetPack, hero: &Hero) -> String {
    let title = assets.hero_title(&hero.config_id);
    match hero.owner {
        Side::Player(p) if p == view.for_player => format!("your {title}"),
        Side::Player(p) => format!("{}'s {title}", view.players.get(p).map(|x| x.name.as_str()).unwrap_or("?")),
        Side::Neutral => format!("{title} {}", hero.index),
    }
}
