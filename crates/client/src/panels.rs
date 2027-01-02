//! The Combat Codex: how battles work, every effect, and the hero classes.

use bevy::prelude::*;
use rexsilvae_shared::types::Effect;

use crate::camera::CamRig;
use crate::cards::action_text;
use crate::hud::BlocksCamera;
use crate::theme::*;
use crate::wheel::WheelPicture;
use crate::{Client, Screen, View};

pub struct PanelsPlugin;

impl Plugin for PanelsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, build_panel.run_if(in_state(Screen::Game)))
            .add_systems(OnExit(Screen::Game), |mut c: Commands, q: Query<Entity, With<PanelRoot>>| {
                for e in &q {
                    c.entity(e).despawn();
                }
            });
    }
}

#[derive(Component)]
struct PanelRoot;

fn build_panel(
    mut commands: Commands,
    client: Res<Client>,
    rig: Res<CamRig>,
    fonts: Res<Fonts>,
    icons: Res<Icons>,
    roots: Query<Entity, With<PanelRoot>>,
    mut built: Local<bool>,
) {
    let showing = rig.view == View::Codex && !rig.moving() && client.assets.is_some();
    if *built == showing && (!showing || !roots.is_empty()) {
        return;
    }
    *built = showing;
    for e in &roots {
        commands.entity(e).despawn();
    }
    let Some(assets) = client.assets.as_ref().filter(|_| showing) else { return };
    let section = |p: &mut ChildSpawnerCommands, title: &str| {
        p.spawn((serif(&fonts, title, 22.0, GOLD), Node { margin: UiRect::top(px(8)), ..default() }));
    };
    let grid = || Node { flex_wrap: FlexWrap::Wrap, column_gap: px(10), row_gap: px(10), ..default() };
    let tile = |width: f32| Node {
        width: px(width),
        flex_direction: FlexDirection::Column,
        row_gap: px(4),
        padding: UiRect::all(px(10)),
        border: UiRect::all(px(1.5)),
        border_radius: BorderRadius::all(px(10)),
        ..default()
    };
    commands
        .spawn((
            PanelRoot,
            BlocksCamera,
            Node { position_type: PositionType::Absolute, top: px(62), bottom: px(20), left: percent(3), right: percent(3), overflow: Overflow::scroll_y(), ..panel_node() },
            BackgroundColor(Color::srgba(0.07, 0.10, 0.08, 0.96)),
            BorderColor::all(LINE),
            GlobalZIndex(5),
        ))
        .with_children(|p| {
            section(p, "How a battle works");
            p.spawn(Node { column_gap: px(18), align_items: AlignItems::Center, ..default() }).with_children(|r| {
                r.spawn((ImageNode::default(), WheelPicture { hits: 6, blanks: 4, color: "#b3402f".into() }, Node { width: px(120), height: px(120), flex_shrink: 0.0, ..default() }));
                r.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(4), flex_shrink: 1.0, ..default() }).with_children(|c| {
                    let retreat = assets.rules.combat.retreat_after;
                    for line in [
                        "Every combat round, all heroes get a secret order; then they act from the highest initiative to the lowest. On a tie the defenders go first.".to_string(),
                        "\"6:4 to hit\" is a wheel with 6 winning and 4 blank fields. Effects add or remove blank fields.".into(),
                        "Guards, shields and parries work from the start of the round, even before the hero's turn.".into(),
                        "Using an item costs 1 use. A hit that would kill a hero must be taken by one of its items, which also costs 1 use. Broken items do nothing until repaired.".into(),
                        "Bleeding and infection are not hits: no item can absorb them.".into(),
                        format!("There is no round limit. Heroes may retreat after {retreat} rounds, but then gather nothing. The fallen leave their items on the tile."),
                    ] {
                        c.spawn(txt(&fonts, line, 14.0, INK));
                    }
                });
            });
            section(p, "Effects (at most 5 points each, gone after the battle)");
            p.spawn(grid()).with_children(|g| {
                for e in Effect::ALL {
                    let color = hex_color(e.color());
                    g.spawn((tile(330.0), BackgroundColor(PANEL_LIGHT), BorderColor::all(color))).with_children(|c| {
                        c.spawn(bold(&fonts, e.name(), 17.0, color));
                        c.spawn(txt(&fonts, e.rules(), 13.0, INK));
                    });
                }
            });
            for (title, creatures) in [("Hero classes", false), ("Creatures and hirelings", true)] {
                section(p, title);
                p.spawn(grid()).with_children(|g| {
                    for h in assets.heroes.values().filter(|h| h.required.starter != creatures) {
                        g.spawn((tile(330.0), BackgroundColor(PANEL_LIGHT), BorderColor::all(hex_color(&h.required.accent)))).with_children(|c| {
                            c.spawn(bold(&fonts, h.required.title.clone(), 17.0, GOLD));
                            c.spawn(txt(&fonts, format!("♥{} · initiative {} · regen +{}", h.stats.hp, h.stats.initiative, h.stats.regen), 13.0, MUTED));
                            for a in &h.actions {
                                rich_text(c, &fonts, &icons, &action_text(a), 13.0, INK);
                            }
                            let modifiers = h.describe_modifiers();
                            if !modifiers.is_empty() {
                                rich_text(c, &fonts, &icons, &modifiers, 13.0, INK);
                            }
                        });
                    }
                });
            }
        });
}
