//! Card, unit-chip, die and army-plate widgets (bevy_ui).

use bevy::prelude::*;
use rexsilvae_shared::assets::AssetPack;
use rexsilvae_shared::map_gen::{army_supply_cost, army_supply_income};
use rexsilvae_shared::state::GameView;
use rexsilvae_shared::types::{Army, CardKind, Resources, Side, UnitClass};

use crate::combat_ui::StratKind;
use crate::theme::*;
use crate::UiAction;

pub struct Ctx<'a> {
    pub fonts: &'a Fonts,
    pub icons: &'a Icons,
    pub assets: &'a AssetPack,
    pub art: &'a mut ArtCache,
    pub server: &'a AssetServer,
    pub root: &'a AssetsRoot,
}

/// Visual options for one card.
#[derive(Clone, Copy)]
pub struct CardLook {
    pub scale: f32,
    pub flash: bool,
    pub selected: bool,
    pub dim: bool,
    pub show_price: bool,
}

impl Default for CardLook {
    fn default() -> Self {
        Self { scale: 1.0, flash: false, selected: false, dim: false, show_price: false }
    }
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
    description: &'a str,
    flavor: &'a str,
    art: Option<Handle<Image>>,
    cost: Resources,
    cost_label: &'a str,
    price: Option<Resources>,
    kind: CardKind,
    unit: Option<&'a rexsilvae_shared::assets::UnitConfig>,
    building: Option<&'a rexsilvae_shared::assets::BuildingConfig>,
}

/// Spawn a card of any kind. Returns the card's root entity.
pub fn spawn_card(parent: &mut ChildSpawnerCommands, ctx: &mut Ctx, kind: CardKind, id: &str, look: CardLook, extra: impl Bundle) -> Entity {
    let assets = ctx.assets;
    let face = match kind {
        CardKind::Action => {
            let Some(c) = assets.card(id) else { return parent.spawn(extra).id() };
            Face {
                title: &c.required.title,
                tier: c.required.tier,
                accent: &c.required.accent,
                description: &c.required.description,
                flavor: &c.required.flavor,
                art: ctx.art.get(ctx.server, ctx.root, &format!("action_cards/cards/{id}"), &c.required.ilustration),
                cost: c.parsed.cost.clone(),
                cost_label: "Play",
                price: Some(c.buy.abs()),
                kind,
                unit: None,
                building: None,
            }
        }
        CardKind::Unit => {
            let Some(u) = assets.unit(id) else { return parent.spawn(extra).id() };
            Face {
                title: &u.required.title,
                tier: u.required.tier,
                accent: &u.required.accent,
                description: "",
                flavor: &u.required.flavor,
                art: ctx.art.get(ctx.server, ctx.root, &format!("unit_cards/cards/{id}"), &u.required.ilustration),
                cost: u.recruit.abs(),
                cost_label: "Recruit",
                price: None,
                kind,
                unit: Some(u),
                building: None,
            }
        }
        CardKind::Building => {
            let Some(b) = assets.building(id) else { return parent.spawn(extra).id() };
            Face {
                title: &b.required.title,
                tier: b.required.tier,
                accent: &b.required.accent,
                description: &b.required.description,
                flavor: &b.required.flavor,
                art: ctx.art.get(ctx.server, ctx.root, &format!("building_cards/cards/{id}"), &b.required.ilustration),
                cost: b.cost(),
                cost_label: "Build",
                price: None,
                kind,
                unit: None,
                building: Some(b),
            }
        }
    };
    let s = look.scale;
    let accent = hex_color(face.accent);
    let border = match face.tier {
        0 | 1 => 2.0,
        2 => 3.0,
        3 => 3.5,
        _ => 4.5,
    } * s;
    let bg = if face.tier >= 4 { Color::srgb(0.98, 0.93, 0.76) } else if face.kind == CardKind::Unit { Color::srgb(0.94, 0.90, 0.86) } else { PAPER };
    let mut e = parent.spawn((
        Node {
            width: px(CARD_W * s),
            height: px(CARD_H * s),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(px(5.0 * s)),
            row_gap: px(3.0 * s),
            border: UiRect::all(px(border)),
            border_radius: BorderRadius::all(px(10.0 * s)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(if look.dim { darken(bg, 0.55) } else { bg }),
        BorderColor::all(if look.selected { FLASH } else { accent }),
        BoxShadow::new(Color::srgba(0.0, 0.0, 0.0, 0.45), px(0), px(4.0 * s), px(1), px(8.0 * s)),
        extra,
    ));
    if look.flash || look.selected {
        e.insert((flash_outline(), Flashing));
    } else if face.tier >= 3 {
        e.insert(Outline { width: px(2.0 * s), offset: px(1.0 * s), color: GOLD });
    }
    let fonts = ctx.fonts;
    let icons = ctx.icons;
    e.with_children(|c| {
        // Title + tier.
        c.spawn(Node { flex_direction: FlexDirection::Row, justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Center, ..default() })
            .with_children(|h| {
                // The title gets whatever the stars leave and wraps inside it.
                // A very long word cannot wrap, so it gets smaller type.
                let long_word = face.title.split_whitespace().any(|w| w.len() >= 13);
                let size = if long_word { 11.0 } else { 12.5 };
                h.spawn((bold(fonts, face.title, size * s, PAPER_INK), Node { flex_grow: 1.0, flex_basis: px(0), min_width: px(0), ..default() }));
                h.spawn((txt(fonts, tier_stars(face.tier), 10.0 * s, darken(accent, 0.8)), Node { flex_shrink: 0.0, ..default() }));
            });
        // Illustration window. It gives up height first, so wordy cards fit.
        let art_node = Node { width: percent(100), height: px(CARD_H * 0.34 * s), min_height: px(CARD_H * 0.16 * s), flex_shrink: 1.0, border_radius: BorderRadius::all(px(6.0 * s)), border: UiRect::all(px(1.0)), ..default() };
        match face.art {
            Some(img) => {
                c.spawn((ImageNode::new(img), art_node, BorderColor::all(darken(accent, 0.6))));
            }
            None => {
                c.spawn((art_node, BackgroundColor(darken(accent, 0.7))));
            }
        }
        // Cost under the illustration.
        c.spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(4.0 * s), align_items: AlignItems::Center, ..default() })
            .with_children(|r| {
                r.spawn(txt(fonts, face.cost_label, 9.5 * s, darken(PAPER_INK, 1.6)));
                cost_row(r, fonts, icons, &face.cost, 11.0 * s, PAPER_INK);
            });
        if let Some(u) = face.unit {
            unit_stats(c, fonts, icons, ctx.assets, u, s);
        } else if let Some(b) = face.building {
            rich_text(c, fonts, icons, face.description, 10.5 * s, PAPER_INK);
            if !b.upkeep.is_empty() {
                c.spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(4.0 * s), ..default() }).with_children(|r| {
                    r.spawn(txt(fonts, "Upkeep", 9.5 * s, darken(PAPER_INK, 1.6)));
                    cost_row(r, fonts, icons, &b.upkeep, 10.0 * s, PAPER_INK);
                });
            }
        } else {
            rich_text(c, fonts, icons, face.description, 10.5 * s, PAPER_INK);
        }
        if s >= 0.95 && !face.flavor.is_empty() {
            c.spawn(Node { flex_grow: 1.0, ..default() });
            c.spawn(txt(fonts, face.flavor, 8.5 * s, Color::srgb(0.42, 0.36, 0.3)));
            if face.unit.is_some() {
                // Room for the stats strip underneath.
                c.spawn(Node { height: px(28.0 * s), flex_shrink: 0.0, ..default() });
            }
        }
        if look.show_price {
            if let Some(price) = &face.price {
                c.spawn(Node { flex_grow: 1.0, ..default() });
                c.spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(4.0 * s), ..default() }).with_children(|r| {
                    r.spawn(txt(fonts, "Market", 9.0 * s, darken(PAPER_INK, 1.6)));
                    cost_row(r, fonts, icons, price, 9.5 * s, PAPER_INK);
                });
            }
        }
    });
    e.id()
}

fn unit_stats(c: &mut ChildSpawnerCommands, fonts: &Fonts, icons: &Icons, assets: &AssetPack, u: &rexsilvae_shared::assets::UnitConfig, s: f32) {
    c.spawn(txt(fonts, format!("{} unit", u.required.class().label()), 9.5 * s, darken(PAPER_INK, 1.5)));
    // Stats strip on the card's bottom edge: the only part that stays visible
    // when units are stacked on an army board.
    c.spawn((
        Node { position_type: PositionType::Absolute, left: px(4.0 * s), right: px(4.0 * s), bottom: px(4.0 * s), flex_direction: FlexDirection::Row, column_gap: px(5.0 * s), padding: UiRect::all(px(3.0 * s)), border_radius: BorderRadius::all(px(6.0 * s)), align_items: AlignItems::Center, ..default() },
        BackgroundColor(Color::srgba(0.1, 0.08, 0.06, 0.88)),
    ))
    .with_children(|r| {
        r.spawn(bold(fonts, format!("♥{}", u.stats.hp), 14.0 * s, Color::srgb(1.0, 0.55, 0.5)));
        r.spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(1.0 * s), align_items: AlignItems::Center, ..default() }).with_children(|v| {
            if let Some(icon) = icons.map.get("supply") {
                v.spawn((ImageNode::new(icon.clone()), Node { width: px(14.0 * s), height: px(14.0 * s), ..default() }));
            }
            v.spawn(bold(fonts, format!("{:+}", u.stats.supply), 14.0 * s, Color::srgb(0.8, 0.65, 1.0)));
        });
        for (die, n) in u.stats.melee_dice.iter().chain(u.stats.ranged_dice.iter()) {
            die_chip(r, fonts, assets, die, *n, 18.0 * s);
        }
    });
}

/// A small colored die square with a count.
pub fn die_chip(parent: &mut ChildSpawnerCommands, fonts: &Fonts, assets: &AssetPack, die: &str, n: i32, size: f32) {
    let color = assets.dice.get(die).map(|d| hex_color(&d.required.color)).unwrap_or(MUTED);
    let melee = assets.dice.get(die).is_none_or(|d| d.required.category != "ranged");
    parent
        .spawn((
            Node {
                min_width: px(size * 1.5),
                height: px(size),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(px(1.5)),
                border_radius: BorderRadius::all(px(if melee { 3.0 } else { size / 2.0 })),
                padding: UiRect::horizontal(px(2)),
                ..default()
            },
            BackgroundColor(color),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.6)),
        ))
        .with_children(|d| {
            d.spawn(bold(fonts, format!("{n}×"), size * 0.62, Color::WHITE));
        });
}

/// One die face showing 0/1/2 stars.
pub fn die_face(parent: &mut ChildSpawnerCommands, fonts: &Fonts, color: Color, stars: i32, size: f32) {
    parent
        .spawn((
            Node { width: px(size), height: px(size), justify_content: JustifyContent::Center, align_items: AlignItems::Center, border: UiRect::all(px(2.0)), border_radius: BorderRadius::all(px(size * 0.18)), ..default() },
            BackgroundColor(color),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.7)),
            BoxShadow::new(Color::srgba(0.0, 0.0, 0.0, 0.5), px(0), px(2), px(0), px(4)),
        ))
        .with_children(|d| {
            let label = match stars {
                0 => "·".to_string(),
                n => "★".repeat(n as usize),
            };
            d.spawn(bold(fonts, label, size * if stars >= 2 { 0.36 } else { 0.5 }, Color::WHITE));
        });
}

/// The face of a battle order card.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OrderFace {
    pub kind: StratKind,
    /// Supply the order costs (`None` if it costs none).
    pub cost: Option<i32>,
    /// Supply gained by regrouping.
    pub gain: i32,
    /// Colour and number of the targeted army.
    pub target: Option<([u8; 3], u32)>,
    /// Warning printed at the bottom.
    pub note: &'static str,
}

pub fn spawn_order(parent: &mut ChildSpawnerCommands, ctx: &mut Ctx, face: &OrderFace, s: f32) {
    let (title, color, rules) = match face.kind {
        StratKind::Attack => ("Attack", "#8e2b22", "Strike one enemy army."),
        StratKind::Ambush => ("Ambush", "#5b2a73", "Strike first. Cancels retaliation."),
        StratKind::Defense => ("Defend", "#27508a", "Retaliate once when attacked."),
        StratKind::Regroup => ("Regroup", "#3f6b31", "Gain supply. Your ranged units are exposed."),
        StratKind::Retreat => ("Retreat", "#555555", "Leave the tile."),
    };
    let fonts = ctx.fonts;
    let icon = ctx.icons.map.get("supply").cloned();
    parent
        .spawn((
            Node {
                width: px(CARD_W * s),
                height: px(CARD_H * s),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::all(px(10.0 * s)),
                row_gap: px(6.0 * s),
                border: UiRect::all(px(5.0 * s)),
                border_radius: BorderRadius::all(px(10.0 * s)),
                ..default()
            },
            BackgroundColor(hex_color(color)),
            BorderColor::all(PAPER),
        ))
        .with_children(|c| {
            c.spawn(serif(fonts, title, 30.0 * s, PAPER));
            let supply = face.cost.map(|v| format!("-{v}")).or((face.gain > 0).then(|| format!("+{}", face.gain)));
            if let Some(amount) = supply {
                c.spawn(Node { align_items: AlignItems::Center, column_gap: px(4.0 * s), ..default() }).with_children(|r| {
                    if let Some(icon) = icon {
                        r.spawn((ImageNode::new(icon), Node { width: px(30.0 * s), height: px(30.0 * s), ..default() }));
                    }
                    r.spawn(bold(fonts, amount, 32.0 * s, PAPER));
                });
            }
            if let Some(([r, g, b], index)) = face.target {
                c.spawn(txt(fonts, "Target", 13.0 * s, PAPER));
                c.spawn((
                    Node { width: px(46.0 * s), height: px(46.0 * s), flex_shrink: 0.0, justify_content: JustifyContent::Center, align_items: AlignItems::Center, border: UiRect::all(px(3.0 * s)), border_radius: BorderRadius::all(px(6.0 * s)), ..default() },
                    BackgroundColor(Color::srgb_u8(r, g, b)),
                    BorderColor::all(PAPER),
                ))
                .with_children(|t| {
                    t.spawn(bold(fonts, index.to_string(), 30.0 * s, Color::WHITE));
                });
            }
            c.spawn(Node { flex_grow: 1.0, ..default() });
            let text = if face.note.is_empty() { rules } else { face.note };
            c.spawn((txt(fonts, text, 14.0 * s, if face.note.is_empty() { PAPER } else { FLASH }), TextLayout::justify(Justify::Center)));
        });
}

/// Army board size in layout pixels: a tenth of the SVG's.
pub const BOARD_W: f32 = 664.0;
pub const BOARD_H: f32 = 308.0;

/// What is written on an army board.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BoardFace {
    /// Owner's colour, sRGB.
    pub color: [u8; 3],
    pub index: u32,
    /// Supply in store.
    pub stock: i32,
    /// Supply the army's units provide and consume.
    pub income: i32,
    pub usage: i32,
}

impl BoardFace {
    pub fn new(view: &GameView, assets: &AssetPack, army: &Army) -> Self {
        let [r, g, b, _] = side_color(view, army.owner, army).to_srgba().to_u8_array();
        Self {
            color: [r, g, b],
            index: army.index as u32,
            stock: army.supply_stock,
            income: army_supply_income(army, assets),
            usage: army_supply_cost(army, assets),
        }
    }
}

/// The face of an army board (`assets/ArmyBoard.svg` with this army's values).
pub fn spawn_board(parent: &mut ChildSpawnerCommands, ctx: &mut Ctx, face: &BoardFace, s: f32) {
    let full = || Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() };
    let area = |x: f32, y: f32, w: f32, h: f32| Node {
        position_type: PositionType::Absolute,
        left: px(x * s),
        top: px(y * s),
        width: px(w * s),
        height: px(h * s),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        column_gap: px(3.0 * s),
        ..default()
    };
    let [r, g, b] = face.color;
    // Darkened so the white line art stays readable on any country colour.
    let tint = darken(Color::srgb_u8(r, g, b), 0.6);
    if let Some(shade) = ctx.art.get(ctx.server, ctx.root, "army_board", "shade.png") {
        parent.spawn((ImageNode::new(shade).with_color(tint), full()));
    }
    if let Some(overlay) = ctx.art.get(ctx.server, ctx.root, "army_board", "overlay.png") {
        parent.spawn((ImageNode::new(overlay), full()));
    }
    let shadow = TextShadow { offset: Vec2::splat(2.0 * s), color: Color::srgba(0.0, 0.0, 0.0, 0.85) };
    parent.spawn(area(12.0, 17.0, 158.0, 44.0)).with_children(|row| {
        if let Some(icon) = ctx.icons.map.get("supply") {
            row.spawn((ImageNode::new(icon.clone()), Node { width: px(28.0 * s), height: px(28.0 * s), ..default() }));
        }
        row.spawn((bold(ctx.fonts, face.stock.to_string(), 34.0 * s, Color::WHITE), shadow));
        row.spawn(Node { width: px(3.0 * s), ..default() });
        row.spawn((bold(ctx.fonts, format!("+{}", face.income), 27.0 * s, hex_color("#a4e87d")), shadow));
        row.spawn((bold(ctx.fonts, format!("-{}", face.usage), 27.0 * s, hex_color("#ff3b30")), shadow));
    });
    parent.spawn(area(17.0, 64.0, 148.0, 228.0)).with_children(|a| {
        let size = if face.index < 10 { 210.0 } else { 150.0 };
        a.spawn(bold(ctx.fonts, face.index.to_string(), size * s, Color::WHITE));
    });
}

/// Options for an army plate.
#[derive(Default)]
pub struct PlateOpts {
    /// Unit indices that are valid hit targets (flash) — Some enables clicking units.
    pub hit_targets: Option<Vec<usize>>,
    /// Pending damage preview per unit index.
    pub preview_damage: Vec<(usize, i32)>,
    pub clickable_army: bool,
    pub flash: bool,
    pub selected: bool,
    pub compact: bool,
}

pub fn side_color(view: &GameView, side: Side, army: &Army) -> Color {
    match side {
        Side::Player(p) => view.players.get(p).map(|pl| hex_color(&pl.color)).unwrap_or(MUTED),
        Side::Neutral => if army.title.contains("Coalition") { hex_color("#c0392b") } else { hex_color("#95a5a6") },
    }
}

pub fn army_title(view: &GameView, army: &Army) -> String {
    match army.owner {
        Side::Player(p) => format!("{} · Army {}", view.players.get(p).map(|x| x.name.as_str()).unwrap_or("?"), army.index),
        Side::Neutral => format!("Neutral army {}", army.index),
    }
}

/// Army plate: header + two rows (ranged, melee) of unit chips (spec 5.3).
pub fn army_plate(parent: &mut ChildSpawnerCommands, fonts: &Fonts, assets: &AssetPack, view: &GameView, army: &Army, opts: PlateOpts) -> Entity {
    let color = side_color(view, army.owner, army);
    let cost = army_supply_cost(army, assets);
    let mut e = parent.spawn((
        Node {
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(px(8)),
            row_gap: px(5),
            border: UiRect::all(px(if opts.selected { 3.0 } else { 2.0 })),
            border_radius: BorderRadius::all(px(12)),
            min_width: px(if opts.compact { 200.0 } else { 260.0 }),
            ..default()
        },
        BackgroundColor(PANEL_LIGHT),
        BorderColor::all(if opts.selected { FLASH } else { color }),
    ));
    if opts.clickable_army {
        e.insert((UiAction::Army(army.id), Hoverable));
    }
    if opts.flash {
        e.insert((flash_outline(), Flashing));
    }
    e.with_children(|p| {
        p.spawn(Node { flex_direction: FlexDirection::Row, justify_content: JustifyContent::SpaceBetween, column_gap: px(10), align_items: AlignItems::Center, ..default() })
            .with_children(|h| {
                h.spawn((Node { width: px(12), height: px(18), border_radius: BorderRadius::all(px(2)), ..default() }, BackgroundColor(color)));
                h.spawn(bold(fonts, army_title(view, army), 14.0, INK));
                h.spawn(Node { flex_grow: 1.0, ..default() });
                h.spawn(txt(fonts, format!("supply {} (cost {cost})", army.supply_stock), 12.0, Color::srgb(0.8, 0.68, 1.0)));
            });
        let (mut ranged, mut melee) = (vec![], vec![]);
        for (i, u) in army.units.iter().enumerate() {
            if assets.unit_class(&u.config_id) == UnitClass::Melee { melee.push((i, u)) } else { ranged.push((i, u)) }
        }
        for (label, row) in [("Ranged", ranged), ("Melee", melee)] {
            if row.is_empty() {
                continue;
            }
            p.spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(4), row_gap: px(4), flex_wrap: FlexWrap::Wrap, align_items: AlignItems::Center, ..default() })
                .with_children(|r| {
                    r.spawn((txt(fonts, label, 10.0, MUTED), Node { width: px(42), ..default() }));
                    for (i, u) in row {
                        let valid = opts.hit_targets.as_ref().is_some_and(|v| v.contains(&i));
                        let preview = opts.preview_damage.iter().filter(|(k, _)| *k == i).map(|(_, d)| d).sum::<i32>();
                        unit_chip(r, fonts, assets, u, i, valid, opts.hit_targets.is_some(), preview, opts.compact);
                    }
                });
        }
    });
    e.id()
}

#[allow(clippy::too_many_arguments)]
fn unit_chip(r: &mut ChildSpawnerCommands, fonts: &Fonts, assets: &AssetPack, u: &rexsilvae_shared::types::UnitInstance, idx: usize, valid: bool, clickable: bool, preview: i32, compact: bool) {
    let cfg = assets.unit(&u.config_id);
    let max = cfg.map(|c| c.stats.hp).unwrap_or(u.hp).max(1);
    let accent = cfg.map(|c| hex_color(&c.required.accent)).unwrap_or(MUTED);
    let name: String = cfg.map(|c| c.required.title.split_whitespace().last().unwrap_or("").to_string()).unwrap_or_default();
    let w = if compact { 58.0 } else { 70.0 };
    let mut chip = r.spawn((
        Node { width: px(w), flex_direction: FlexDirection::Column, padding: UiRect::all(px(3)), row_gap: px(2), border: UiRect::all(px(1.5)), border_radius: BorderRadius::all(px(6)), ..default() },
        BackgroundColor(darken(accent, 0.45)),
        BorderColor::all(accent),
    ));
    if clickable && valid {
        chip.insert((UiAction::HitUnit(idx), flash_outline(), Flashing, Hoverable));
    }
    chip.with_children(|c| {
        c.spawn(bold(fonts, name, 9.5, INK));
        // HP bar
        let hp_after = (u.hp - preview).max(0);
        c.spawn((Node { width: percent(100), height: px(6), border_radius: BorderRadius::all(px(3)), ..default() }, BackgroundColor(Color::srgb(0.2, 0.1, 0.1))))
            .with_children(|b| {
                b.spawn((Node { width: percent(100.0 * hp_after as f32 / max as f32), height: percent(100), border_radius: BorderRadius::all(px(3)), ..default() }, BackgroundColor(Color::srgb(0.85, 0.25, 0.25))));
            });
        let hp_txt = if preview > 0 { format!("♥{}→{}", u.hp, hp_after) } else { format!("♥{}/{}", u.hp, max) };
        c.spawn(txt(fonts, hp_txt, 9.5, if preview > 0 { FLASH } else { INK }));
        if !compact {
            if let Some(cfg) = cfg {
                c.spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(2), flex_wrap: FlexWrap::Wrap, ..default() }).with_children(|d| {
                    for (die, n) in cfg.stats.melee_dice.iter().chain(cfg.stats.ranged_dice.iter()) {
                        die_chip(d, fonts, assets, die, *n, 11.0);
                    }
                });
            }
        }
    });
}
