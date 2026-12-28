//! Combat view (spec 11.1): queue of army plates with strategy cards on the
//! right, dice tray on the left, orders / hit assignment at the bottom.

use bevy::prelude::*;
use rexsilvae_shared::combat::{CombatView, DuelStep, HitAssignment, PendingStrike, UnitHit};
use rexsilvae_shared::map_gen::army_supply_cost;
use rexsilvae_shared::protocol::ClientMessage;
use rexsilvae_shared::state::GameView;
use rexsilvae_shared::targeting;
use rexsilvae_shared::types::{Army, Side, Strategy, UnitClass};

use crate::camera::CamRig;
use crate::cards::{PlateOpts, army_plate, army_title, die_face};
use crate::hud::BlocksCamera;
use crate::net::Net;
use crate::theme::*;
use crate::{Client, Screen, Toast, UiAction, View};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StratKind {
    Defense,
    Attack,
    Ambush,
    Regroup,
    Retreat,
}

#[derive(Resource, Default)]
struct Draft {
    /// Army waiting for a target / destination choice.
    picking: Option<(u64, StratKind)>,
    /// Damage clicks in order: (melee?, unit index).
    hits: Vec<(bool, usize)>,
    /// Identity of the strike the hits belong to.
    strike_key: String,
    version: u64,
}

pub struct CombatUiPlugin;

impl Plugin for CombatUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Draft>()
            .add_systems(Update, (combat_actions, build_combat, roll_dice).chain().run_if(in_state(Screen::Game)))
            .add_systems(OnExit(Screen::Game), |mut c: Commands, q: Query<Entity, With<CombatRoot>>| {
                for e in &q {
                    c.entity(e).despawn();
                }
            });
    }
}

#[derive(Component)]
struct CombatRoot;

#[derive(Component)]
struct RollingDie {
    left: f32,
    stars: i32,
    seed: u32,
}

fn strike_key(p: &PendingStrike) -> String {
    format!("{}>{}:{}:{}:{}", p.attacker, p.target, p.melee, p.ranged, p.dice.len())
}

fn find_army<'a>(view: &'a GameView, id: u64) -> Option<&'a Army> {
    targeting::find_army(&view.tiles, id).map(|(_, a)| a)
}

/// Remaining assignable melee / ranged and which units may take the next point.
fn hit_state(view: &GameView, assets: &rexsilvae_shared::assets::AssetPack, p: &PendingStrike, hits: &[(bool, usize)]) -> (i32, i32, i32, i32, Vec<usize>, bool) {
    let Some(target) = find_army(view, p.target) else { return (0, 0, 0, 0, vec![], true) };
    let mut hp: Vec<i32> = target.units.iter().map(|u| u.hp).collect();
    let total: i32 = hp.iter().map(|h| (*h).max(0)).sum();
    let need_m = p.melee.min(total);
    let need_r = p.ranged.min(total - need_m);
    let mut got_m = 0;
    let mut got_r = 0;
    for (melee, i) in hits {
        if let Some(h) = hp.get_mut(*i) {
            *h -= 1;
        }
        if *melee { got_m += 1 } else { got_r += 1 }
    }
    let melee_phase = got_m < need_m;
    let shield = melee_phase && !p.exposed && target.units.iter().enumerate().any(|(i, u)| hp[i] > 0 && assets.unit_class(&u.config_id) == UnitClass::Melee);
    let legal: Vec<usize> = if got_m >= need_m && got_r >= need_r {
        vec![]
    } else {
        target
            .units
            .iter()
            .enumerate()
            .filter(|(i, u)| hp[*i] > 0 && !(shield && assets.unit_class(&u.config_id).is_ranged()))
            .map(|(i, _)| i)
            .collect()
    };
    (need_m, got_m, need_r, got_r, legal, got_m >= need_m && got_r >= need_r)
}

fn to_assignment(hits: &[(bool, usize)]) -> HitAssignment {
    let mut a = HitAssignment::default();
    for (melee, i) in hits {
        let list = if *melee { &mut a.melee } else { &mut a.ranged };
        match list.iter_mut().find(|h| h.unit_index == *i) {
            Some(h) => h.damage += 1,
            None => list.push(UnitHit { unit_index: *i, damage: 1 }),
        }
    }
    a
}

fn send_strategy(net: &Net, army: u64, s: Strategy) {
    net.send(ClientMessage::SubmitStrategy { army_id: army, strategy: s });
}

fn enemies(view: &GameView, c: &CombatView, army: u64) -> Vec<u64> {
    let Some(side) = c.orders.iter().find(|o| o.army == army).map(|o| o.side) else { return vec![] };
    c.orders.iter().filter(|o| o.side != side).map(|o| o.army).filter(|id| find_army(view, *id).is_some()).collect()
}

fn combat_actions(mut actions: MessageReader<UiAction>, client: Res<Client>, net: Res<Net>, mut draft: ResMut<Draft>, mut toasts: MessageWriter<Toast>) {
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let Some(c) = &view.combat else { return };
    for a in actions.read() {
        match a {
            UiAction::StrategyPick { army, kind } => {
                let s = match kind {
                    StratKind::Defense => Some(Strategy::Defense),
                    StratKind::Regroup => Some(Strategy::Regroup),
                    StratKind::Attack | StratKind::Ambush => {
                        let es = enemies(view, c, *army);
                        if es.len() == 1 {
                            Some(if *kind == StratKind::Attack { Strategy::Attack { target: es[0] } } else { Strategy::Ambush { target: es[0] } })
                        } else {
                            draft.picking = Some((*army, *kind));
                            None
                        }
                    }
                    StratKind::Retreat => {
                        draft.picking = Some((*army, *kind));
                        None
                    }
                };
                if let Some(s) = s {
                    send_strategy(&net, *army, s);
                    draft.picking = None;
                }
                draft.version += 1;
            }
            UiAction::StrategyTarget { army, target } => {
                let kind = draft.picking.map(|p| p.1).unwrap_or(StratKind::Attack);
                let s = if kind == StratKind::Ambush { Strategy::Ambush { target: *target } } else { Strategy::Attack { target: *target } };
                send_strategy(&net, *army, s);
                draft.picking = None;
                draft.version += 1;
            }
            UiAction::RetreatTo { army, to } => {
                send_strategy(&net, *army, Strategy::Retreat { to: *to });
                draft.picking = None;
                draft.version += 1;
            }
            UiAction::HitUnit(i) => {
                let Some(p) = &c.pending else { continue };
                let (need_m, got_m, _, _, legal, done) = hit_state(view, assets, p, &draft.hits);
                if done {
                    toasts.write(Toast::info("All damage assigned — press Confirm"));
                } else if !legal.contains(i) {
                    toasts.write(Toast::invalid("melee hits cannot reach ranged units while a melee unit stands"));
                } else {
                    draft.hits.push((got_m < need_m, *i));
                }
                draft.version += 1;
            }
            UiAction::HitUndo => {
                draft.hits.pop();
                draft.version += 1;
            }
            UiAction::HitAuto => {
                if let (Some(p), Some(t)) = (&c.pending, c.pending.as_ref().and_then(|p| find_army(view, p.target))) {
                    let auto = rexsilvae_shared::combat::auto_assign(t, p, assets);
                    draft.hits = auto.melee.iter().flat_map(|h| std::iter::repeat_n((true, h.unit_index), h.damage as usize)).chain(auto.ranged.iter().flat_map(|h| std::iter::repeat_n((false, h.unit_index), h.damage as usize))).collect();
                    draft.version += 1;
                }
            }
            UiAction::HitConfirm => {
                net.send(ClientMessage::AssignHits(to_assignment(&draft.hits)));
                draft.hits.clear();
                draft.version += 1;
            }
            UiAction::Cancel => {
                draft.picking = None;
                draft.version += 1;
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_combat(
    mut commands: Commands,
    client: Res<Client>,
    rig: Res<CamRig>,
    mut draft: ResMut<Draft>,
    fonts: Res<Fonts>,
    roots: Query<Entity, With<CombatRoot>>,
    mut built: Local<(u64, u64, bool)>,
    mut last_history: Local<usize>,
) {
    let showing = rig.view == View::Combat;
    // A new strike resets the hit draft.
    if let Some(p) = client.view.as_ref().and_then(|v| v.combat.as_ref()).and_then(|c| c.pending.as_ref()) {
        let k = strike_key(p);
        if draft.strike_key != k {
            draft.strike_key = k;
            draft.hits.clear();
            draft.version += 1;
        }
    }
    let key = (client.version, draft.version, showing);
    if *built == key {
        return;
    }
    *built = key;
    for e in &roots {
        commands.entity(e).despawn();
    }
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let Some(c) = &view.combat else { return };
    if !showing {
        return;
    }
    let history_len = c.history.len();
    let fresh_roll = history_len != *last_history;
    *last_history = history_len;
    let me = view.for_player;
    let side_name = |s: Side| match s {
        Side::Player(p) => view.players[p].name.clone(),
        Side::Neutral => "Neutral forces".into(),
    };

    commands
        .spawn((CombatRoot, Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() }, Pickable::IGNORE, GlobalZIndex(8)))
        .with_children(|root| {
            // Header.
            root.spawn((
                Node { position_type: PositionType::Absolute, top: px(58), left: percent(50), width: px(820), margin: UiRect::left(px(-410)), justify_content: JustifyContent::Center, flex_direction: FlexDirection::Column, align_items: AlignItems::Center, padding: UiRect::all(px(8)), border_radius: BorderRadius::all(px(12)), ..default() },
                BackgroundColor(Color::srgba(0.25, 0.05, 0.04, 0.85)),
                Pickable::IGNORE,
            ))
            .with_children(|h| {
                let tname = view.tiles.get(&c.tile.key()).and_then(|t| assets.tiles.get(&t.config_id)).map(|t| t.required.title.as_str()).unwrap_or("?");
                h.spawn(serif(&fonts, format!("Battle at {tname} {}", c.tile), 24.0, GOLD));
                h.spawn(bold(&fonts, format!("Combat round {}/{} · {} (defending) vs {}", c.round, c.max_rounds, side_name(c.champion), side_name(c.challenger)), 15.0, INK));
                if !c.remaining.is_empty() {
                    h.spawn(txt(&fonts, format!("Next in the gauntlet: {}", c.remaining.iter().map(|s| side_name(*s)).collect::<Vec<_>>().join(", ")), 13.0, MUTED));
                }
                if let Some(nc) = c.neutral_controller {
                    let who = if nc == me { "You command the neutral forces in this battle!".to_string() } else { format!("{} commands the neutral forces", view.players[nc].name) };
                    h.spawn(bold(&fonts, who, 14.0, if nc == me { FLASH } else { MUTED }));
                }
                if !c.upcoming.is_empty() {
                    h.spawn(txt(&fonts, format!("{} more battle(s) after this one", c.upcoming.len()), 12.0, MUTED));
                }
            });

            // Right: the queue with strategy cards.
            root.spawn((
                BlocksCamera,
                Node { position_type: PositionType::Absolute, top: px(170), right: px(12), bottom: px(12), width: px(470), flex_direction: FlexDirection::Column, row_gap: px(8), overflow: Overflow::scroll_y(), ..default() },
            ))
            .with_children(|q| {
                q.spawn(bold(&fonts, "Battle queue", 16.0, GOLD));
                let order: Vec<u64> = if c.queue.is_empty() { c.orders.iter().map(|o| o.army).collect() } else { c.queue.clone() };
                let picking_targets = draft.picking.filter(|p| matches!(p.1, StratKind::Attack | StratKind::Ambush)).map(|p| p.0);
                for (k, id) in order.iter().enumerate() {
                    let Some(o) = c.orders.iter().find(|o| o.army == *id) else { continue };
                    let Some(army) = find_army(view, *id) else { continue };
                    let active = c.step != DuelStep::Strategies && c.cursor == k + 1;
                    let pending = c.pending.as_ref();
                    q.spawn(Node { column_gap: px(8), align_items: AlignItems::Center, ..default() }).with_children(|row| {
                        // Strategy card: index + strategy.
                        let (label, color) = match (o.strategy, o.chosen) {
                            (Some(s), _) => {
                                let target_idx = s.target().and_then(|t| order.iter().position(|x| *x == t)).map(|i| format!(" → #{}", i + 1)).unwrap_or_default();
                                let forced = if o.forced_regroup { " (forced)" } else { "" };
                                (format!("{}{target_idx}{forced}", s.name()), match s {
                                    Strategy::Attack { .. } => Color::srgb(0.75, 0.25, 0.2),
                                    Strategy::Ambush { .. } => Color::srgb(0.45, 0.2, 0.55),
                                    Strategy::Defense => Color::srgb(0.2, 0.4, 0.7),
                                    Strategy::Regroup => Color::srgb(0.35, 0.55, 0.3),
                                    Strategy::Retreat { .. } => Color::srgb(0.45, 0.45, 0.45),
                                })
                            }
                            (None, true) => ("Orders sealed".to_string(), Color::srgb(0.3, 0.3, 0.3)),
                            (None, false) => ("Choosing…".to_string(), Color::srgb(0.2, 0.2, 0.2)),
                        };
                        row.spawn((
                            Node { width: px(96), min_height: px(86), flex_direction: FlexDirection::Column, justify_content: JustifyContent::Center, align_items: AlignItems::Center, padding: UiRect::all(px(4)), border: UiRect::all(px(2)), border_radius: BorderRadius::all(px(8)), ..default() },
                            BackgroundColor(color),
                            BorderColor::all(if active { FLASH } else { PAPER }),
                        ))
                        .with_children(|s| {
                            s.spawn(serif(&fonts, format!("#{}", k + 1), 20.0, PAPER));
                            s.spawn(bold(&fonts, label, 11.0, PAPER));
                            if o.acted {
                                s.spawn(txt(&fonts, "done", 10.0, MUTED));
                            }
                        });
                        let is_target = pending.is_some_and(|p| p.target == *id);
                        let flash = picking_targets.is_some_and(|src| enemies(view, c, src).contains(id));
                        let mut opts = PlateOpts { compact: true, flash, selected: is_target, ..default() };
                        if flash {
                            opts.clickable_army = false;
                        }
                        let plate = army_plate(row, &fonts, assets, view, army, opts);
                        if let (true, Some(src)) = (flash, picking_targets) {
                            row.commands().entity(plate).insert((UiAction::StrategyTarget { army: src, target: *id }, Hoverable));
                        }
                    });
                }
            });

            // Left: dice tray + recent strikes.
            root.spawn((
                BlocksCamera,
                Node { position_type: PositionType::Absolute, top: px(170), left: px(12), width: px(420), max_height: percent(70), flex_direction: FlexDirection::Column, row_gap: px(6), overflow: Overflow::scroll_y(), ..panel_node() },
                BackgroundColor(PANEL),
                BorderColor::all(LINE),
            ))
            .with_children(|d| {
                d.spawn(bold(&fonts, "Dice tray", 16.0, GOLD));
                let strike = c.history.last();
                match strike {
                    Some(s) => {
                        d.spawn(bold(&fonts, format!("{} — {}", s.strategy, s.attacker_label), 13.0, INK));
                        d.spawn(txt(&fonts, format!("against {}", s.target_label), 12.0, MUTED));
                        for melee in [true, false] {
                            let dice: Vec<_> = s.dice.iter().filter(|x| x.melee == melee).collect();
                            if dice.is_empty() {
                                continue;
                            }
                            d.spawn(txt(&fonts, if melee { format!("Melee: {} damage", s.melee) } else { format!("Ranged: {} damage", s.ranged) }, 13.0, INK));
                            d.spawn(Node { flex_wrap: FlexWrap::Wrap, column_gap: px(5), row_gap: px(5), ..default() }).with_children(|tray| {
                                for (n, die) in dice.iter().enumerate() {
                                    let color = assets.dice.get(&die.dice_id).map(|x| hex_color(&x.required.color)).unwrap_or(MUTED);
                                    let id = tray.spawn(Node::default()).id();
                                    tray.commands().entity(id).with_children(|w| die_face(w, &fonts, color, die.stars, 40.0));
                                    if fresh_roll {
                                        tray.commands().entity(id).insert(RollingDie { left: 0.5 + n as f32 * 0.06, stars: die.stars, seed: n as u32 * 7 + 3 });
                                    }
                                }
                            });
                        }
                    }
                    None => {
                        d.spawn(txt(&fonts, "No dice rolled yet this battle.", 13.0, MUTED));
                    }
                }
                d.spawn(bold(&fonts, "Battle log", 13.0, GOLD));
                for line in c.log.iter().rev().take(10) {
                    d.spawn(txt(&fonts, line.clone(), 11.5, INK));
                }
                button(d, &fonts, "Dice Codex", UiAction::Nav(View::Codex), Color::srgb(0.3, 0.25, 0.45), 13.0);
            });

            // Bottom: orders or hit assignment.
            root.spawn((
                BlocksCamera,
                Node { position_type: PositionType::Absolute, bottom: px(12), left: px(446), right: px(494), flex_direction: FlexDirection::Column, row_gap: px(8), ..panel_node() },
                BackgroundColor(Color::srgba(0.07, 0.10, 0.08, 0.95)),
                BorderColor::all(GOLD),
            ))
            .with_children(|b| {
                if c.i_assign {
                    if let Some(p) = &c.pending {
                        hit_panel(b, &fonts, view, assets, p, &draft.hits);
                    }
                } else if !c.awaiting_me.is_empty() {
                    for army_id in c.awaiting_me.clone() {
                        orders_panel(b, &fonts, view, assets, c, army_id, draft.picking);
                    }
                } else {
                    let msg = match (&c.pending, c.step) {
                        (Some(p), _) => format!("Waiting for {} to assign {} damage…", view.players.get(p.by_player).map(|x| x.name.as_str()).unwrap_or("?"), p.melee + p.ranged),
                        (None, DuelStep::Strategies) => {
                            let waiting: Vec<String> = c.orders.iter().filter(|o| !o.chosen).filter_map(|o| match o.side {
                                Side::Player(p) => Some(view.players[p].name.clone()),
                                Side::Neutral => c.neutral_controller.map(|n| format!("{} (neutrals)", view.players[n].name)),
                            }).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
                            format!("Waiting for orders from {}", waiting.join(", "))
                        }
                        _ => "The battle rages…".into(),
                    };
                    b.spawn(bold(&fonts, msg, 16.0, INK));
                    b.spawn(txt(&fonts, "Strategies are secret until an army acts or is attacked. Defense retaliates once per round (unless ambushed); Ambush strikes first but costs 1.5× supply; Regroup refills supply but exposes your ranged units.", 12.0, MUTED));
                }
            });
        });
}

fn orders_panel(b: &mut ChildSpawnerCommands, fonts: &Fonts, view: &GameView, assets: &rexsilvae_shared::assets::AssetPack, c: &CombatView, army_id: u64, picking: Option<(u64, StratKind)>) {
    let Some(army) = find_army(view, army_id) else { return };
    let cost = army_supply_cost(army, assets);
    let stock = army.supply_stock;
    b.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(6), ..default() }).with_children(|p| {
        p.spawn(bold(fonts, format!("Orders for {} — supply {stock}, cost {cost}/round", army_title(view, army)), 16.0, GOLD));
        match picking.filter(|x| x.0 == army_id) {
            Some((_, StratKind::Retreat)) => {
                let dests = targeting::retreat_targets(&view.tiles, army.owner, c.tile);
                p.spawn(txt(fonts, "Retreat to which adjacent tile? (You give up this tile.)", 13.0, INK));
                p.spawn(Node { column_gap: px(8), flex_wrap: FlexWrap::Wrap, ..default() }).with_children(|r| {
                    for d in dests {
                        let name = view.tiles.get(&d.key()).and_then(|t| assets.tiles.get(&t.config_id)).map(|t| t.required.title.as_str()).unwrap_or("?");
                        button(r, fonts, &format!("{name} {d}"), UiAction::RetreatTo { army: army_id, to: d }, BUTTON, 14.0);
                    }
                    button(r, fonts, "Back", UiAction::Cancel, BUTTON_DANGER, 14.0);
                });
            }
            Some((_, kind)) => {
                p.spawn(bold(fonts, format!("{kind:?}: click a flashing enemy plate in the queue"), 14.0, FLASH));
                button(p, fonts, "Back", UiAction::Cancel, BUTTON_DANGER, 14.0);
            }
            None => {
                p.spawn(Node { column_gap: px(8), flex_wrap: FlexWrap::Wrap, row_gap: px(6), ..default() }).with_children(|r| {
                    let ambush = (cost * 3 + 1) / 2;
                    let opts = [
                        (StratKind::Attack, format!("Attack ({cost})"), Color::srgb(0.6, 0.2, 0.15), cost),
                        (StratKind::Ambush, format!("Ambush ({ambush})"), Color::srgb(0.4, 0.18, 0.5), ambush),
                        (StratKind::Defense, format!("Defense ({cost})"), Color::srgb(0.2, 0.35, 0.6), cost),
                        (StratKind::Regroup, "Regroup (+supply)".to_string(), Color::srgb(0.3, 0.5, 0.28), 0),
                    ];
                    for (kind, label, color, need) in opts {
                        let label = if need > stock { format!("{label} ⚠") } else { label };
                        button(r, fonts, &label, UiAction::StrategyPick { army: army_id, kind }, color, 15.0);
                    }
                    if targeting::retreat_targets(&view.tiles, army.owner, c.tile).is_empty() {
                        disabled_button(r, fonts, "Retreat (no safe tile)", 14.0);
                    } else {
                        button(r, fonts, "Retreat", UiAction::StrategyPick { army: army_id, kind: StratKind::Retreat }, Color::srgb(0.4, 0.4, 0.4), 15.0);
                    }
                });
                if cost > stock {
                    p.spawn(txt(fonts, "⚠ Not enough supply: Attack/Ambush/Defense would be forced into Regroup (and the enemy will see it).", 12.0, Color::srgb(0.95, 0.6, 0.4)));
                }
            }
        }
    });
}

fn hit_panel(b: &mut ChildSpawnerCommands, fonts: &Fonts, view: &GameView, assets: &rexsilvae_shared::assets::AssetPack, p: &PendingStrike, hits: &[(bool, usize)]) {
    let Some(target) = find_army(view, p.target) else { return };
    let (need_m, got_m, need_r, got_r, legal, done) = hit_state(view, assets, p, hits);
    let verb = if p.retaliation { "Retaliation" } else { "Strike" };
    b.spawn(bold(fonts, format!("{verb}! Assign damage to {}", army_title(view, target)), 17.0, GOLD));
    b.spawn(txt(fonts, format!("Melee {got_m}/{need_m} · Ranged {got_r}/{need_r} — click a unit for each point of damage. {}", if p.exposed { "The enemy is regrouping: melee can reach their ranged units!" } else { "Melee cannot reach ranged units while a melee unit stands." }), 13.0, INK));
    let mut preview: Vec<(usize, i32)> = Vec::new();
    for (_, i) in hits {
        match preview.iter_mut().find(|(k, _)| k == i) {
            Some((_, d)) => *d += 1,
            None => preview.push((*i, 1)),
        }
    }
    army_plate(b, fonts, assets, view, target, PlateOpts { hit_targets: Some(legal), preview_damage: preview, ..default() });
    b.spawn(Node { column_gap: px(10), ..default() }).with_children(|r| {
        button(r, fonts, "Undo", UiAction::HitUndo, Color::srgb(0.3, 0.3, 0.35), 15.0);
        button(r, fonts, "Auto-assign", UiAction::HitAuto, Color::srgb(0.3, 0.38, 0.55), 15.0);
        if done {
            button(r, fonts, "Confirm damage", UiAction::HitConfirm, Color::srgb(0.65, 0.5, 0.15), 16.0);
        } else {
            disabled_button(r, fonts, "Confirm damage", 16.0);
        }
    });
}

/// Tumbling dice: faces flicker before settling on the rolled value.
fn roll_dice(mut commands: Commands, time: Res<Time>, rig: Res<CamRig>, mut q: Query<(Entity, &mut RollingDie, &Children)>, children: Query<&Children>, mut texts: Query<&mut Text>, mut tf: Query<&mut UiTransform>) {
    for (e, mut r, kids) in &mut q {
        r.left -= time.delta_secs() * rig.anim_speed;
        r.seed = r.seed.wrapping_mul(1103515245).wrapping_add(12345);
        let shown = if r.left > 0.0 { ((r.seed >> 16) % 3) as i32 } else { r.stars };
        for k in kids.iter() {
            if let Ok(mut t) = tf.get_mut(k) {
                t.rotation = Rot2::degrees(if r.left > 0.0 { ((r.seed >> 8) % 60) as f32 - 30.0 } else { 0.0 });
            }
            for g in children.get(k).into_iter().flatten() {
                if let Ok(mut text) = texts.get_mut(*g) {
                    text.0 = match shown {
                        0 => "·".into(),
                        n => "★".repeat(n as usize),
                    };
                }
            }
        }
        if r.left <= 0.0 {
            commands.entity(e).remove::<RollingDie>();
        }
    }
}
