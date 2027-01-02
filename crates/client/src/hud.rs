//! Heads-up display: top info bar, hand fan, stored cards, action bar, toasts,
//! exploration-event modal, opponent chooser, tile inspector, log and winner.

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use rexsilvae_shared::assets::AssetPack;
use rexsilvae_shared::state::{GameView, TurnAction};
use rexsilvae_shared::types::{Material, NotificationKind, Phase};

use crate::camera::CamRig;
use crate::camera::MainCamera;
use crate::card3d::{Card3d, CardAssets, CardKey, CardTextures, GlowState, Spawn3d};
use crate::cards::Ctx;
use crate::gfx::Gfx;
use crate::play::{Play, Step, compute_step, my_item, step_hint};
use crate::prefs;
use crate::theme::*;
use crate::{Client, Screen, Toast, UiAction, UiVersion, View};

/// UI regions that swallow scroll/drag so the camera does not move under them.
#[derive(Component, Default)]
#[require(Hovered)]
pub struct BlocksCamera;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HudState>()
            .add_systems(Update, (spawn_toasts, animate_toasts))
            .add_systems(
                Update,
                (round_change, notifications_to_toasts, hud_actions, build_hud, build_hand, deal_timer)
                    .chain()
                    .run_if(in_state(Screen::Game)),
            )
            .add_systems(OnExit(Screen::Game), cleanup_hud);
    }
}

#[derive(Resource)]
pub struct HudState {
    pub show_log: bool,
    pub show_settings: bool,
    /// Seconds left of the round-start deal animation.
    deal: f32,
    deal_return: Option<View>,
    pub anim_speed_override: Option<f32>,
    /// Player's offset of the hand from the bottom edge, in `HAND_STEP`s.
    hand_height: i32,
}

impl Default for HudState {
    fn default() -> Self {
        let hand_height = prefs::load(HAND_PREF).and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(0);
        Self {
            show_log: false,
            show_settings: false,
            deal: 0.0,
            deal_return: None,
            anim_speed_override: None,
            hand_height: hand_height.clamp(*HAND_RANGE.start(), *HAND_RANGE.end()),
        }
    }
}

const HAND_PREF: &str = "hand_height";
/// World units per step of the card height setting.
const HAND_STEP: f32 = 0.05;
const HAND_RANGE: std::ops::RangeInclusive<i32> = -4..=12;

#[derive(Component)]
struct HudRoot;

#[derive(Component)]
struct HandRoot;

#[derive(Component)]
struct ToastUi {
    age: f32,
    ttl: f32,
}

#[derive(Component)]
struct ToastColumn;

fn cleanup_hud(mut commands: Commands, q: Query<Entity, Or<(With<HudRoot>, With<HandRoot>)>>) {
    for e in &q {
        commands.entity(e).despawn();
    }
}

// --------------------------------------------------------------- round flow

fn round_change(client: Res<Client>, mut hud: ResMut<HudState>, mut rig: ResMut<CamRig>, mut seen: Local<(u64, u32)>) {
    if seen.0 == client.version {
        return;
    }
    seen.0 = client.version;
    let Some(view) = &client.view else { return };
    if seen.1 != 0 && view.round > seen.1 && view.phase == Phase::Turn {
        // Round-end animation: go to the Deck, deal the new hand one by one.
        hud.deal = client.assets.as_ref().map(|a| a.ui.animation.round_end_deck_seconds).unwrap_or(2.6);
        hud.deal_return = Some(if rig.resume == View::Overview { View::Map } else { rig.resume });
        rig.go(View::Deck);
    }
    seen.1 = view.round;
}

fn deal_timer(time: Res<Time>, mut hud: ResMut<HudState>, mut rig: ResMut<CamRig>) {
    if hud.deal > 0.0 {
        hud.deal -= time.delta_secs() * rig.anim_speed;
        if hud.deal <= 0.0 {
            if let Some(v) = hud.deal_return.take() {
                if rig.view == View::Deck {
                    rig.go(v);
                }
            }
        }
    }
}

// ------------------------------------------------------------------- toasts

fn notifications_to_toasts(mut client: ResMut<Client>, mut toasts: MessageWriter<Toast>) {
    let Some(view) = &client.view else { return };
    let show_others = client.assets.as_ref().is_none_or(|a| a.ui.notifications.show_other_players);
    let last = client.last_notification;
    let mut max = last;
    let mut out = Vec::new();
    for n in &view.notifications {
        if n.id > last {
            max = max.max(n.id);
            if !show_others && n.to.is_none() && n.kind == NotificationKind::Info {
                continue;
            }
            out.push(Toast { kind: n.kind, text: n.message.clone() });
        }
    }
    client.last_notification = max;
    // Don't flood: keep the most relevant few.
    let skip = out.len().saturating_sub(6);
    for t in out.into_iter().skip(skip) {
        toasts.write(t);
    }
}

fn spawn_toasts(mut commands: Commands, mut toasts: MessageReader<Toast>, fonts: Option<Res<Fonts>>, client: Res<Client>, col: Query<Entity, With<ToastColumn>>, existing: Query<(Entity, &ToastUi)>) {
    let Some(fonts) = fonts else { return };
    let nc = client.assets.as_ref().map(|a| a.ui.notifications.clone()).unwrap_or_default();
    let column = match col.single() {
        Ok(c) => c,
        Err(_) => commands
            .spawn((
                ToastColumn,
                Node { position_type: PositionType::Absolute, top: px(118), left: percent(50), width: px(0), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(6), ..default() },
                GlobalZIndex(100),
                Pickable::IGNORE,
            ))
            .id(),
    };
    let mut count = existing.iter().count();
    for t in toasts.read() {
        if count >= nc.max_visible.max(1) {
            if let Some((oldest, _)) = existing.iter().max_by(|a, b| a.1.age.total_cmp(&b.1.age)) {
                commands.entity(oldest).despawn();
            }
        }
        count += 1;
        let (bg, ttl) = match t.kind {
            NotificationKind::Info => (Color::srgba(0.1, 0.16, 0.12, 0.95), nc.info_seconds),
            NotificationKind::Success => (Color::srgba(0.12, 0.32, 0.16, 0.96), nc.info_seconds + 1.0),
            NotificationKind::Warning => (Color::srgba(0.42, 0.3, 0.06, 0.96), nc.warning_seconds),
            NotificationKind::Invalid => (Color::srgba(0.45, 0.16, 0.12, 0.96), nc.warning_seconds),
            NotificationKind::Error => (Color::srgba(0.55, 0.1, 0.1, 0.97), nc.error_seconds),
        };
        let toast = commands
            .spawn((
                ToastUi { age: 0.0, ttl },
                Node {
                    min_width: px(320),
                    max_width: px(640),
                    padding: UiRect::axes(px(22), px(10)),
                    border_radius: BorderRadius::all(px(999)),
                    border: UiRect::all(px(1.5)),
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(bg),
                BorderColor::all(with_alpha(INK, 0.3)),
                BoxShadow::new(Color::srgba(0.0, 0.0, 0.0, 0.5), px(0), px(4), px(0), px(10)),
                UiTransform::from_translation(Val2::px(0.0, -60.0)),
                Pickable::IGNORE,
            ))
            .with_children(|c| {
                c.spawn((txt(&fonts, t.text.clone(), 15.0, INK), Pickable::IGNORE));
            })
            .id();
        commands.entity(column).add_child(toast);
    }
}

fn animate_toasts(mut commands: Commands, time: Res<Time>, mut q: Query<(Entity, &mut ToastUi, &mut UiTransform, &mut BackgroundColor)>) {
    for (e, mut t, mut tf, mut bg) in &mut q {
        t.age += time.delta_secs();
        let slide = (t.age / 0.25).min(1.0);
        tf.translation = Val2::px(0.0, -60.0 * (1.0 - slide).powi(2));
        let fade = ((t.ttl - t.age) / 0.4).clamp(0.0, 1.0);
        bg.0 = bg.0.with_alpha(0.95 * fade);
        if t.age > t.ttl {
            commands.entity(e).despawn();
        }
    }
}

// --------------------------------------------------------------- actions

fn hud_actions(mut actions: MessageReader<UiAction>, mut hud: ResMut<HudState>, mut ui: ResMut<UiVersion>, mut rig: ResMut<CamRig>) {
    for a in actions.read() {
        match a {
            UiAction::ToggleLog => {
                hud.show_log = !hud.show_log;
                hud.show_settings = false;
                ui.0 += 1;
            }
            UiAction::ToggleSettings => {
                hud.show_settings = !hud.show_settings;
                hud.show_log = false;
                ui.0 += 1;
            }
            UiAction::AnimSpeed(d) => {
                let cur = hud.anim_speed_override.unwrap_or(rig.anim_speed);
                let next = (cur + *d as f32 * 0.5).clamp(0.5, 4.0);
                hud.anim_speed_override = Some(next);
                rig.anim_speed = next;
                ui.0 += 1;
            }
            UiAction::HandHeight(d) => {
                hud.hand_height = (hud.hand_height + d).clamp(*HAND_RANGE.start(), *HAND_RANGE.end());
                prefs::save(HAND_PREF, &hud.hand_height.to_string());
                ui.0 += 1;
            }
            _ => {}
        }
    }
    if let Some(s) = hud.anim_speed_override {
        rig.anim_speed = s;
    }
}

// --------------------------------------------------------------- the HUD

fn status_line(view: &GameView) -> String {
    let me = &view.players[view.for_player];
    match view.phase {
        Phase::Finished => "The game is over".into(),
        Phase::Combat => "Battle in progress".into(),
        Phase::Turn => {
            if me.passed {
                "You passed — waiting for the others to finish the round".into()
            } else if me.has_pending_event {
                "Choose what you do in the ruin".into()
            } else if me.submitted {
                let waiting: Vec<&str> = view.players.iter().filter(|p| !p.passed && !p.submitted).map(|p| p.name.as_str()).collect();
                format!("Waiting for {}", if waiting.is_empty() { "the turn to resolve".to_string() } else { waiting.join(", ") })
            } else {
                "Your turn — play one card or pass".into()
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_hud(
    mut commands: Commands,
    client: Res<Client>,
    ui: Res<UiVersion>,
    play: Res<Play>,
    hud: Res<HudState>,
    gfx: Res<Gfx>,
    rig: Res<CamRig>,
    fonts: Res<Fonts>,
    icons: Res<Icons>,
    server: Res<AssetServer>,
    root_dir: Res<AssetsRoot>,
    mut art: ResMut<ArtCache>,
    roots: Query<Entity, With<HudRoot>>,
    mut built: Local<(u64, u64, View, bool)>,
) {
    let moving_done = !rig.moving();
    let key = (client.version, ui.0, rig.view, moving_done);
    if *built == key {
        return;
    }
    *built = key;
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    for e in &roots {
        commands.entity(e).despawn();
    }
    let me = view.for_player;
    let in_combat = rig.view == View::Combat;
    let mut ctx = Ctx { fonts: &fonts, icons: &icons, assets, art: &mut art, server: &server, root: &root_dir };

    commands
        .spawn((HudRoot, Node { width: percent(100), height: percent(100), position_type: PositionType::Absolute, ..default() }, Pickable::IGNORE, GlobalZIndex(10)))
        .with_children(|root| {
            top_bar(root, &mut ctx, view, rig.view, in_combat);
            if !in_combat {
                action_bar(root, &mut ctx, view, &play);
            }
            if hud.show_log {
                log_panel(root, &mut ctx, view);
            }
            if hud.show_settings {
                settings_panel(root, &mut ctx, rig.anim_speed, hud.hand_height, &gfx);
            }
            if let Some(c) = play.inspect_tile.filter(|_| rig.view == View::Map && play.sel.is_none()) {
                tile_inspector(root, &mut ctx, view, c);
            }
            if let Some(ev) = &view.me.pending_event {
                event_modal(root, &mut ctx, view, &ev.event_id);
            }
            if let Some(sel) = &play.sel {
                if compute_step(sel, assets) == Step::Opponent {
                    opponent_modal(root, &mut ctx, view, me);
                }
            }
            if let Some(w) = view.winner {
                winner_overlay(root, &mut ctx, view, w);
            }
        });
}

fn top_bar(root: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView, current: View, in_combat: bool) {
    let fonts = ctx.fonts;
    let icons = ctx.icons;
    let me = &view.players[view.for_player];
    root.spawn((
        BlocksCamera,
        Node {
            position_type: PositionType::Absolute,
            top: px(0),
            left: px(0),
            right: px(0),
            padding: UiRect::axes(px(12), px(6)),
            column_gap: px(14),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        },
        BackgroundColor(Color::srgba(0.05, 0.07, 0.05, 0.88)),
    ))
    .with_children(|bar| {
        // Navigation (the "back to Overview" button sits first).
        bar.spawn(Node { column_gap: px(6), align_items: AlignItems::Center, ..default() }).with_children(|nav| {
            for v in [View::Overview, View::Map, View::Heroes, View::Market, View::Deck, View::Codex] {
                if in_combat && v != View::Codex {
                    continue;
                }
                let bg = if v == current { Color::srgb(0.55, 0.45, 0.15) } else { Color::srgb(0.17, 0.24, 0.19) };
                // Items nobody carries are easy to forget.
                let stash = view.me.stash.len();
                let label = if v == View::Heroes && stash > 0 { format!("{} (stash {stash})", v.label()) } else { v.label().to_string() };
                button(nav, fonts, &label, UiAction::Nav(v), bg, 13.0);
            }
            if in_combat && current == View::Codex {
                button(nav, fonts, "Back to battle", UiAction::Nav(View::Combat), BUTTON, 13.0);
            }
        });
        // Materials: <icon> stored + income (hidden in combat, spec 11.1).
        if !in_combat {
            let income = &view.me.income;
            bar.spawn(Node { column_gap: px(12), align_items: AlignItems::Center, ..default() }).with_children(|m| {
                for mat in Material::ALL {
                    let stored = me.resources.get(mat);
                    let inc = income.income.get(mat);
                    m.spawn(Node { column_gap: px(3), align_items: AlignItems::Center, ..default() }).with_children(|c| {
                        c.spawn((ImageNode::new(icons.get(mat.key())), Node { width: px(26), height: px(26), ..default() }));
                        c.spawn(bold(fonts, stored.to_string(), 18.0, INK));
                        let (sign, col) = if inc >= 0 { ("+", Color::srgb(0.55, 0.9, 0.55)) } else { ("", Color::srgb(0.95, 0.45, 0.4)) };
                        c.spawn(txt(fonts, format!("{sign}{inc}"), 13.0, col));
                    });
                }
                m.spawn(Node { column_gap: px(3), align_items: AlignItems::Center, ..default() }).with_children(|c| {
                    c.spawn((ImageNode::new(icons.get("draw")), Node { width: px(26), height: px(26), ..default() }));
                    c.spawn(bold(fonts, income.draw.to_string(), 18.0, INK));
                    c.spawn(txt(fonts, "draw", 12.0, MUTED));
                });
            });
        }
        // Round + players.
        bar.spawn(Node { column_gap: px(8), align_items: AlignItems::Center, ..default() }).with_children(|r| {
            r.spawn(bold(fonts, format!("Round {}", view.round), 15.0, GOLD));
            for p in &view.players {
                let color = hex_color(&p.color);
                let state = if p.passed { "passed" } else if p.submitted { "✔" } else if p.has_pending_event { "…event" } else { "…" };
                r.spawn((
                    Node { padding: UiRect::axes(px(8), px(3)), border: UiRect::all(px(2)), border_radius: BorderRadius::all(px(8)), column_gap: px(5), align_items: AlignItems::Center, ..default() },
                    BackgroundColor(if p.id == view.for_player { PANEL_LIGHT } else { PANEL }),
                    BorderColor::all(color),
                ))
                .with_children(|c| {
                    c.spawn(bold(fonts, p.name.clone(), 13.0, if p.connected { INK } else { MUTED }));
                    c.spawn(txt(fonts, format!("♛{}", p.win_points), 13.0, GOLD));
                    c.spawn(txt(fonts, state, 12.0, MUTED));
                });
            }
            button(r, fonts, "Log", UiAction::ToggleLog, Color::srgb(0.17, 0.24, 0.19), 12.0);
            button(r, fonts, "Settings", UiAction::ToggleSettings, Color::srgb(0.17, 0.24, 0.19), 12.0);
        });
    });
}

fn action_bar(root: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView, play: &Play) {
    let fonts = ctx.fonts;
    let assets = ctx.assets;
    let me = &view.players[view.for_player];
    root.spawn((
        BlocksCamera,
        Node {
            position_type: PositionType::Absolute,
            top: px(54),
            left: percent(50),
            width: px(760),
            margin: UiRect::left(px(-380)),
            padding: UiRect::axes(px(16), px(8)),
            column_gap: px(10),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border_radius: BorderRadius::all(px(14)),
            border: UiRect::all(px(1.5)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.05, 0.08, 0.06, 0.9)),
        BorderColor::all(LINE),
    ))
    .with_children(|bar| match &play.sel {
        Some(sel) => {
            let step = compute_step(sel, assets);
            bar.spawn((txt(fonts, step_hint(step, sel, view, assets), 16.0, INK), Node { flex_grow: 1.0, ..default() }));
            button(bar, fonts, "Cancel", UiAction::Cancel, BUTTON_DANGER, 15.0);
            match step {
                Step::Ready => {
                    button(bar, fonts, "Play card", UiAction::Confirm, Color::srgb(0.65, 0.5, 0.15), 17.0);
                }
                Step::Cards(_) => {
                    button(bar, fonts, "Confirm", UiAction::Confirm, BUTTON, 15.0);
                }
                _ => {}
            }
        }
        None if play.equip.is_some() => {
            let (item, holder) = play.equip.and_then(|uid| my_item(view, uid)).map(|(i, h)| (assets.item_title(&i.config_id), h)).unwrap_or(("item", None));
            bar.spawn((txt(fonts, format!("{item}: click a flashing hero to hand it over"), 16.0, INK), Node { flex_grow: 1.0, ..default() }));
            if holder.is_some() {
                button(bar, fonts, "To the stash", UiAction::ToStash, BUTTON, 15.0);
            }
            button(bar, fonts, "Cancel", UiAction::Cancel, BUTTON_DANGER, 15.0);
        }
        None => {
            bar.spawn((txt(fonts, status_line(view), 16.0, INK), Node { flex_grow: 1.0, ..default() }));
            if view.phase == Phase::Turn {
                if matches!(view.me.submitted, Some(TurnAction::Play(_)) | Some(TurnAction::Pass)) {
                    button(bar, fonts, "Retract", UiAction::Retract, Color::srgb(0.3, 0.38, 0.55), 15.0);
                } else if !me.passed && !me.has_pending_event {
                    button(bar, fonts, "Pass round", UiAction::Pass, BUTTON_DANGER, 16.0);
                }
            }
        }
    });
}

fn settings_panel(root: &mut ChildSpawnerCommands, ctx: &mut Ctx, anim_speed: f32, hand_height: i32, gfx: &Gfx) {
    let fonts = ctx.fonts;
    root.spawn((
        BlocksCamera,
        Node { position_type: PositionType::Absolute, top: px(60), right: px(10), width: px(300), ..panel_node() },
        BackgroundColor(PANEL),
        BorderColor::all(LINE),
        GlobalZIndex(40),
    ))
    .with_children(|p| {
        p.spawn(bold(fonts, "Settings", 16.0, GOLD));
        p.spawn(Node { column_gap: px(8), align_items: AlignItems::Center, ..default() }).with_children(|r| {
            r.spawn((txt(fonts, "Animation speed", 13.0, INK), Node { flex_grow: 1.0, ..default() }));
            button(r, fonts, "−", UiAction::AnimSpeed(-1), Color::srgb(0.17, 0.24, 0.19), 12.0);
            r.spawn(bold(fonts, format!("{anim_speed:.1}×"), 13.0, INK));
            button(r, fonts, "+", UiAction::AnimSpeed(1), Color::srgb(0.17, 0.24, 0.19), 12.0);
        });
        p.spawn(Node { column_gap: px(8), align_items: AlignItems::Center, ..default() }).with_children(|r| {
            r.spawn((txt(fonts, "Card height", 13.0, INK), Node { flex_grow: 1.0, ..default() }));
            button(r, fonts, "−", UiAction::HandHeight(-1), Color::srgb(0.17, 0.24, 0.19), 12.0);
            r.spawn(bold(fonts, format!("{hand_height:+}"), 13.0, INK));
            button(r, fonts, "+", UiAction::HandHeight(1), Color::srgb(0.17, 0.24, 0.19), 12.0);
        });
        p.spawn(bold(fonts, "Graphics", 14.0, GOLD));
        for (option, label, value) in gfx.rows() {
            p.spawn(Node { column_gap: px(8), align_items: AlignItems::Center, ..default() }).with_children(|r| {
                r.spawn((txt(fonts, label, 13.0, INK), Node { flex_grow: 1.0, ..default() }));
                button(r, fonts, &value, UiAction::Graphics(option), Color::srgb(0.17, 0.24, 0.19), 12.0);
            });
        }
    });
}

fn log_panel(root: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView) {
    let fonts = ctx.fonts;
    root.spawn((
        BlocksCamera,
        Node { position_type: PositionType::Absolute, top: px(60), right: px(10), width: px(420), max_height: percent(70), overflow: Overflow::scroll_y(), ..panel_node() },
        BackgroundColor(PANEL),
        BorderColor::all(LINE),
    ))
    .with_children(|p| {
        p.spawn(bold(fonts, "Chronicle", 16.0, GOLD));
        for line in view.log.iter().rev().take(40) {
            p.spawn(txt(fonts, line.clone(), 12.0, INK));
        }
    });
}

fn tile_inspector(root: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView, c: rexsilvae_shared::types::HexCoord) {
    let fonts = ctx.fonts;
    let icons = ctx.icons;
    let assets = ctx.assets;
    let Some(tile) = view.tiles.get(&c.key()) else { return };
    root.spawn((
        BlocksCamera,
        Node { position_type: PositionType::Absolute, top: px(70), left: px(12), width: px(320), ..panel_node() },
        BackgroundColor(PANEL),
        BorderColor::all(LINE),
    ))
    .with_children(|p| {
        let cfg = assets.tiles.get(&tile.config_id);
        p.spawn(bold(fonts, cfg.map(|t| t.required.title.clone()).unwrap_or_default(), 18.0, GOLD));
        let home = tile.palace_of.map(|o| format!(" · home of {}", view.players[o].name)).unwrap_or_default();
        p.spawn(txt(fonts, format!("Tile {c}{home}"), 12.0, MUTED));
        if let Some(d) = cfg.map(|t| t.required.description.as_str()).filter(|d| !d.is_empty()) {
            p.spawn(txt(fonts, d, 13.0, INK));
        }
        let materials = |p: &mut ChildSpawnerCommands, label: &str, res: &rexsilvae_shared::types::Resources, size: f32| {
            p.spawn(Node { column_gap: px(6), align_items: AlignItems::Center, ..default() }).with_children(|r| {
                r.spawn(txt(fonts, label, size, INK));
                if res.is_empty() {
                    r.spawn(txt(fonts, "nothing", size, MUTED));
                } else {
                    cost_row(r, fonts, icons, res, size, INK);
                }
            });
        };
        materials(p, "Waiting to be gathered:", &tile.stock, 15.0);
        materials(p, "Grows every round:", &assets.production(&tile.nodes), 13.0);
        if !tile.loot.is_empty() {
            let names: Vec<&str> = tile.loot.iter().map(|i| assets.item_title(&i.config_id)).collect();
            p.spawn(txt(fonts, format!("Items here: {}", names.join(", ")), 13.0, GOLD));
        }
        if let Some((ruin, r)) = tile.ruin.as_ref().and_then(|r| assets.ruins.get(&r.config_id).map(|c| (r, c))) {
            let state = if ruin.explored { "explored" } else { "unexplored" };
            p.spawn(bold(fonts, format!("{} · level {} ruin, {state}", r.required.title, r.required.level), 14.0, GOLD));
            p.spawn(txt(fonts, r.required.description.clone(), 12.0, MUTED));
            if !ruin.explored {
                let guards: Vec<String> = r.guards.iter().map(|(g, n)| {
                    let title = assets.packs.get(g).map(|p| p.title.as_str()).unwrap_or_else(|| assets.hero_title(g));
                    if *n > 1 { format!("{n}× {title}") } else { title.to_string() }
                }).collect();
                p.spawn(txt(fonts, format!("Guards: {}", guards.join(", ")), 13.0, Color::srgb(0.95, 0.55, 0.45)));
                materials(p, "Loot:", &r.loot, 13.0);
                p.spawn(txt(fonts, format!("and {} item(s)", r.required.item_tiers.len()), 13.0, INK));
                materials(p, "Afterwards grows:", &assets.production(&rexsilvae_shared::map_gen::expand(&r.nodes)), 13.0);
            }
        }
        for h in &tile.heroes {
            let max = rexsilvae_shared::combat::stats(h, assets).hp;
            p.spawn(txt(fonts, format!("⚑ {} · ♥{}/{max}", crate::cards::hero_title(view, assets, h), h.hp), 13.0, INK));
        }
    });
}

fn modal_backdrop<'a>(root: &'a mut ChildSpawnerCommands) -> EntityCommands<'a> {
    root.spawn((
        BlocksCamera,
        Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)),
        GlobalZIndex(50),
    ))
}

fn event_modal(root: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView, event_id: &str) {
    let fonts = ctx.fonts;
    let icons = ctx.icons;
    let Some(ev) = ctx.assets.events.get(event_id) else { return };
    modal_backdrop(root).with_children(|b| {
        b.spawn((Node { width: px(640), ..panel_node() }, BackgroundColor(PANEL), BorderColor::all(GOLD))).with_children(|p| {
            p.spawn(txt(fonts, "In the ruin", 13.0, MUTED));
            p.spawn(serif(fonts, ev.required.title.clone(), 30.0, GOLD));
            p.spawn(txt(fonts, ev.required.description.clone(), 16.0, INK));
            for (i, o) in ev.options.iter().enumerate() {
                let ok = view.players[view.for_player].resources.can_pay(&o.cost);
                let mut opt = p.spawn((
                    Node { flex_direction: FlexDirection::Column, padding: UiRect::all(px(10)), row_gap: px(4), border: UiRect::all(px(2)), border_radius: BorderRadius::all(px(12)), ..default() },
                    BackgroundColor(if ok { PANEL_LIGHT } else { Color::srgba(0.2, 0.2, 0.2, 0.8) }),
                    BorderColor::all(if ok { LINE } else { Color::srgb(0.4, 0.2, 0.2) }),
                ));
                if ok {
                    opt.insert((UiAction::EventOption(i), Hoverable, flash_outline(), Flashing));
                }
                opt.with_children(|o2| {
                    o2.spawn(bold(fonts, o.label.clone(), 18.0, if ok { INK } else { MUTED }));
                    if !o.description.is_empty() {
                        o2.spawn(txt(fonts, o.description.clone(), 13.0, MUTED));
                    }
                    o2.spawn(Node { column_gap: px(14), flex_wrap: FlexWrap::Wrap, align_items: AlignItems::Center, ..default() }).with_children(|r| {
                        if !o.cost.is_empty() {
                            r.spawn(txt(fonts, "Cost", 12.0, Color::srgb(0.95, 0.6, 0.5)));
                            cost_row(r, fonts, icons, &o.cost, 14.0, INK);
                        }
                        if !o.reward.is_empty() {
                            r.spawn(txt(fonts, "Gain", 12.0, Color::srgb(0.55, 0.9, 0.55)));
                            cost_row(r, fonts, icons, &o.reward, 14.0, INK);
                        }
                        if o.draw > 0 {
                            r.spawn(txt(fonts, format!("Draw {}", o.draw), 13.0, INK));
                        }
                        for c in &o.cards {
                            let t = ctx.assets.card(c).map(|x| x.required.title.as_str()).unwrap_or(c);
                            r.spawn(txt(fonts, format!("+ card: {t}"), 13.0, GOLD));
                        }
                        for i in &o.items {
                            r.spawn(txt(fonts, format!("+ item: {}", ctx.assets.item_title(i)), 13.0, GOLD));
                        }
                        for (h, n) in &o.recruit {
                            r.spawn(txt(fonts, format!("+{n} {} joins you", ctx.assets.hero_title(h)), 13.0, Color::srgb(0.55, 0.9, 0.55)));
                        }
                        for (h, n) in &o.spawn_guards {
                            r.spawn(txt(fonts, format!("⚠ {n} more {} guards the ruin", ctx.assets.hero_title(h)), 13.0, Color::srgb(0.95, 0.55, 0.45)));
                        }
                        if o.clear_guards {
                            r.spawn(txt(fonts, "The guards leave", 13.0, INK));
                        }
                    });
                });
            }
        });
    });
}

fn opponent_modal(root: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView, me: usize) {
    let fonts = ctx.fonts;
    modal_backdrop(root).with_children(|b| {
        b.spawn((Node { width: px(460), ..panel_node() }, BackgroundColor(PANEL), BorderColor::all(GOLD))).with_children(|p| {
            p.spawn(serif(fonts, "Choose an opponent", 24.0, GOLD));
            for pl in view.players.iter().filter(|x| x.id != me) {
                let id = button(p, fonts, &format!("{} — {}", pl.name, pl.resources.describe()), UiAction::Opponent(pl.id), PANEL_LIGHT, 15.0);
                let _ = id;
            }
            button(p, fonts, "Cancel", UiAction::Cancel, BUTTON_DANGER, 14.0);
        });
    });
}

fn winner_overlay(root: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView, w: usize) {
    let fonts = ctx.fonts;
    modal_backdrop(root).with_children(|b| {
        b.spawn((Node { width: px(620), align_items: AlignItems::Center, ..panel_node() }, BackgroundColor(PANEL), BorderColor::all(GOLD))).with_children(|p| {
            p.spawn(serif(fonts, "♛ Rex Silvae ♛", 46.0, GOLD));
            p.spawn(bold(fonts, format!("{} is crowned King of the Forest!", view.players[w].name), 22.0, INK));
            for pl in &view.players {
                p.spawn(txt(fonts, format!("{} — {} points", pl.name, pl.win_points), 16.0, MUTED));
            }
        });
    });
}

// --------------------------------------------------------------------- hand

fn hand_sig(view: &GameView, play: &Play, assets: &AssetPack, rig_view: View) -> String {
    let sel = play.sel.as_ref();
    let step = sel.map(|s| compute_step(s, assets));
    format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        view.me.hand.iter().map(|c| c.uid).collect::<Vec<_>>(),
        view.me.reserved.iter().map(|c| c.uid).collect::<Vec<_>>(),
        sel.map(|s| s.card_uid),
        sel.map(|s| s.action.cards.clone()),
        step,
        rig_view == View::Combat,
        view.players[view.for_player].resources,
        view.phase,
    )
}

/// Distance from the camera to the hand.
const HAND_DEPTH: f32 = 3.2;
/// How far a hovered card comes toward the camera.
const HOVER_PULL: f32 = 0.45;
const STORED_STEP: f32 = 0.42;

/// Horizontal placement of the hand and stored cards inside the visible width.
struct HandLayout {
    half_width: f32,
    centre: f32,
    spacing: f32,
    fan_degrees: f32,
    drop: f32,
    stored_x: f32,
}

impl HandLayout {
    fn new(hc: &rexsilvae_shared::ui_config::HandUi, cards: usize, stored: usize, half_width: f32) -> Self {
        const MARGIN: f32 = 0.1;
        /// Widest the fan gets, however wide the window is.
        const MAX_SPAN: f32 = 4.2;
        let card_w = crate::card3d::W * hc.card_scale;
        let stored_w = crate::card3d::W * hc.stored_card_scale;
        let left = -half_width + MARGIN;
        let mut right = half_width - MARGIN;
        let stored_x = right - stored_w / 2.0 - stored.saturating_sub(1) as f32 * STORED_STEP;
        if stored > 0 {
            right = stored_x - stored_w / 2.0 - 0.12;
        }
        let gaps = cards.saturating_sub(1) as f32;
        let room = (right - left).min(MAX_SPAN) - card_w - 0.1;
        let spacing = if gaps > 0.0 { hc.spacing.min(room / gaps).max(0.0) } else { hc.spacing };
        // Keep the hand centred unless that would push it off the free area.
        let half_span = (gaps * spacing + card_w + 0.1) / 2.0;
        let centre = 0.0f32.min(right - half_span).max(left + half_span);
        // Flatten the fan as it grows so the outer cards stay on screen.
        let half = (gaps / 2.0).max(1.0);
        let fan_degrees = hc.fan_degrees.min(9.0 / half);
        let drop = 0.025f32.min(0.08 / half.powf(1.6));
        Self { half_width, centre, spacing, fan_degrees, drop, stored_x }
    }

    /// Sideways move that keeps a hovered (nearer, larger) card fully visible.
    fn hover_shift(&self, x: f32, scale: f32) -> f32 {
        let near = (HAND_DEPTH - HOVER_PULL) / HAND_DEPTH;
        let limit = (self.half_width * near - crate::card3d::W * scale / 2.0 - 0.05).max(0.0);
        (x * near).clamp(-limit, limit) - x
    }
}

/// The hand: physical cards held in front of the camera in a fan at the bottom
/// of the screen. Hovering raises a card above its neighbours.
#[allow(clippy::too_many_arguments)]
fn build_hand(
    mut commands: Commands,
    client: Res<Client>,
    play: Res<Play>,
    rig: Res<CamRig>,
    hud: Res<HudState>,
    mut tex: ResMut<CardTextures>,
    mut images: ResMut<Assets<Image>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    ca: Option<Res<CardAssets>>,
    cam: Query<(Entity, &Projection), With<MainCamera>>,
    window: Query<&Window, With<PrimaryWindow>>,
    roots: Query<Entity, With<HandRoot>>,
    mut built: Local<String>,
    mut last_round: Local<u32>,
) {
    let (Some(view), Some(assets), Some(ca), Ok(cam), Ok(window)) = (&client.view, &client.assets, ca, cam.single(), window.single()) else { return };
    let (cam, projection) = cam;
    let aspect = if window.height() > 0.0 { window.width() / window.height() } else { 16.0 / 9.0 };
    let fov = match projection {
        Projection::Perspective(p) => p.fov,
        _ => std::f32::consts::FRAC_PI_4,
    };
    // The hand depends on the window shape, so resizing rebuilds it.
    let sig = format!("{}|{aspect:.3}|{}", hand_sig(view, &play, assets, rig.view), hud.hand_height);
    if *built == sig {
        return;
    }
    *built = sig;
    for e in &roots {
        commands.entity(e).despawn();
    }
    if rig.view == View::Combat || view.phase == Phase::Finished {
        return;
    }
    let dealing = view.round != *last_round && *last_round != 0;
    *last_round = view.round;
    let step = play.sel.as_ref().map(|s| compute_step(s, assets));
    let picking_cards = matches!(step, Some(Step::Cards(_)));
    let n = view.me.hand.len();
    let hc = &assets.ui.hand;
    let height = hc.height + hud.hand_height as f32 * HAND_STEP;
    let deal_interval = assets.ui.animation.deal_interval;
    let layout = HandLayout::new(hc, n, view.me.reserved.len(), HAND_DEPTH * (fov / 2.0).tan() * aspect);
    let mut sp = Spawn3d { tex: &mut tex, images: &mut images, mats: &mut mats, meshes: &mut meshes, ca: &ca };
    let hand_root = commands
        .spawn((HandRoot, Transform::IDENTITY, Visibility::default()))
        .with_children(|root| {
            let face_cam = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
            for (i, card) in view.me.hand.iter().enumerate() {
                let t = i as f32 - (n as f32 - 1.0) / 2.0;
                let rest = Transform::from_xyz(layout.centre + t * layout.spacing, height - t.abs().powf(1.6) * layout.drop, -HAND_DEPTH + i as f32 * 0.012)
                    .with_rotation(Quat::from_rotation_z(-(t * layout.fan_degrees).to_radians()) * face_cam)
                    .with_scale(Vec3::splat(hc.card_scale));
                let cfg = assets.card(&card.config_id);
                let playable = cfg.is_some_and(|c| !c.parsed.effect.unplayable && crate::play::affordable(view, &c.parsed.cost));
                let selected = play.sel.as_ref().is_some_and(|s| s.card_uid == card.uid || s.action.cards.contains(&card.uid));
                let glow = if selected { GlowState::Selected } else if picking_cards { GlowState::Flash } else { GlowState::None };
                let mut c3 = Card3d {
                    rest,
                    hover_offset: Vec3::new(layout.hover_shift(rest.translation.x, hc.card_scale * hc.hover_scale), hc.hover_lift, HOVER_PULL),
                    hover_scale: hc.hover_scale,
                    glow,
                    delay: 0.0,
                    spawn_from: None,
                };
                if selected {
                    c3.rest.translation += Vec3::new(0.0, 0.18, 0.05);
                }
                if dealing {
                    c3.delay = 0.35 + i as f32 * deal_interval;
                    c3.spawn_from = Some(rest.translation + Vec3::new(-4.5, -0.6, 0.0));
                }
                let key = CardKey::action(&card.config_id);
                sp.card(root, key, c3, !picking_cards && !playable, (UiAction::HandCard(card.uid), BlocksCamera));
            }
            // Stored (off-hand) cards, separated on the right.
            for (k, card) in view.me.reserved.iter().enumerate() {
                let rest = Transform::from_xyz(layout.stored_x + k as f32 * STORED_STEP, height + 0.04, -HAND_DEPTH).with_rotation(face_cam).with_scale(Vec3::splat(hc.stored_card_scale));
                let selected = play.sel.as_ref().is_some_and(|s| s.card_uid == card.uid);
                let c3 = Card3d { rest, hover_offset: Vec3::new(layout.hover_shift(rest.translation.x, hc.stored_card_scale * hc.stored_hover_scale), hc.hover_lift, HOVER_PULL), hover_scale: hc.stored_hover_scale, glow: if selected { GlowState::Selected } else { GlowState::None }, delay: 0.0, spawn_from: None };
                let key = CardKey::action(&card.config_id);
                sp.card(root, key, c3, false, (UiAction::HandCard(card.uid), BlocksCamera));
            }
        })
        .id();
    commands.entity(cam).add_child(hand_root);
}
