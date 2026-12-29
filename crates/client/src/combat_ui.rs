//! The battle, played on the table (spec 11.1): the fighting armies' boards in
//! a column in the order they act, each with its order card to the right.
//! Orders are cards placed from your hand; damage is assigned by clicking the
//! unit cards. Only the prompt and the dice are flat UI.

use std::collections::HashSet;

use bevy::prelude::*;
use rexsilvae_shared::assets::AssetPack;
use rexsilvae_shared::combat::{CombatView, DuelStep, HitAssignment, PendingStrike, UnitHit, auto_assign, forced_assignment};
use rexsilvae_shared::map_gen::{army_supply_cost, army_supply_income};
use rexsilvae_shared::protocol::ClientMessage;
use rexsilvae_shared::state::GameView;
use rexsilvae_shared::targeting;
use rexsilvae_shared::types::{Army, HexCoord, Side, Strategy, UnitClass};

use crate::camera::{CamRig, MainCamera, station_pos};
use crate::card3d::{Card3d, CardAssets, CardTextures, GlowState, Spawn3d, W};
use crate::cards::{OrderFace, army_title, die_face, side_color};
use crate::hud::BlocksCamera;
use crate::net::Net;
use crate::stations::{Hits, Labels, PlateLook, StationLabel, army_board, label, plate};
use crate::theme::*;
use crate::{Client, Screen, Toast, UiAction, View};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StratKind {
    Defense,
    Attack,
    Ambush,
    Regroup,
    Retreat,
}

#[derive(Resource, Default)]
pub struct Draft {
    /// Which of my armies is getting orders.
    selected: Option<u64>,
    /// Order waiting for a target army or a destination tile.
    picking: Option<(u64, StratKind)>,
    /// Tiles the retreating army may go to (flashed on the map).
    pub retreat: HashSet<HexCoord>,
    /// Damage clicks in order: (melee?, unit index).
    hits: Vec<(bool, usize)>,
    /// Identity of the strike the hits belong to.
    strike_key: String,
    version: u64,
}

/// The losses of the last battle, on screen until hidden.
#[derive(Resource, Default)]
struct Report {
    fighting: bool,
    open: bool,
}

pub struct CombatUiPlugin;

impl Plugin for CombatUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Draft>()
            .init_resource::<Report>()
            .add_systems(Update, (update_report, build_report).chain().run_if(in_state(Screen::Game)))
            .add_systems(Update, (combat_actions, sync_draft, build_battle, build_prompt, roll_dice).chain().run_if(in_state(Screen::Game)))
            .add_systems(OnExit(Screen::Game), |mut c: Commands, q: Query<Entity, Or<(With<BattleRoot>, With<PromptRoot>, With<ReportRoot>)>>, mut report: ResMut<Report>| {
                *report = default();
                for e in &q {
                    c.entity(e).despawn();
                }
            });
    }
}

/// The 3D boards and order cards.
#[derive(Component)]
struct BattleRoot;

#[derive(Component)]
struct PromptRoot;

#[derive(Component)]
struct ReportRoot;

#[derive(Component)]
struct RollingDie {
    left: f32,
    stars: i32,
    seed: u32,
}

/// The army whose orders I am choosing: the clicked one, else the first waiting.
fn selected(c: &CombatView, draft: &Draft) -> Option<u64> {
    draft.selected.filter(|a| c.awaiting_me.contains(a)).or_else(|| c.awaiting_me.first().copied())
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

/// The automatic assignment, one entry per point of damage.
fn auto_hits(target: &Army, p: &PendingStrike, assets: &AssetPack) -> Vec<(bool, usize)> {
    let auto = auto_assign(target, p, assets);
    let points = |melee: bool, list: Vec<UnitHit>| list.into_iter().flat_map(move |h| std::iter::repeat_n((melee, h.unit_index), h.damage as usize));
    points(true, auto.melee).chain(points(false, auto.ranged)).collect()
}

fn send_strategy(net: &Net, army: u64, s: Strategy) {
    net.send(ClientMessage::SubmitStrategy { army_id: army, strategy: s });
}

fn enemies(view: &GameView, c: &CombatView, army: u64) -> Vec<u64> {
    let Some(side) = c.orders.iter().find(|o| o.army == army).map(|o| o.side) else { return vec![] };
    c.orders.iter().filter(|o| o.side != side).map(|o| o.army).filter(|id| find_army(view, *id).is_some()).collect()
}

#[allow(clippy::too_many_arguments)]
fn combat_actions(mut actions: MessageReader<UiAction>, client: Res<Client>, net: Res<Net>, mut rig: ResMut<CamRig>, mut draft: ResMut<Draft>, mut toasts: MessageWriter<Toast>) {
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let Some(c) = &view.combat else {
        actions.clear();
        return;
    };
    for a in actions.read() {
        match a {
            UiAction::StrategyPick { army, kind } => {
                draft.picking = None;
                let strike = |target| if *kind == StratKind::Attack { Strategy::Attack { target } } else { Strategy::Ambush { target } };
                match kind {
                    StratKind::Defense => send_strategy(&net, *army, Strategy::Defense),
                    StratKind::Regroup => send_strategy(&net, *army, Strategy::Regroup),
                    StratKind::Attack | StratKind::Ambush => match enemies(view, c, *army)[..] {
                        [only] => send_strategy(&net, *army, strike(only)),
                        _ => draft.picking = Some((*army, *kind)),
                    },
                    StratKind::Retreat => {
                        let Some(side) = c.orders.iter().find(|o| o.army == *army).map(|o| o.side) else { continue };
                        if targeting::retreat_targets(&view.tiles, side, c.tile).is_empty() {
                            toasts.write(Toast::invalid("there is no safe tile next to this battle"));
                        } else {
                            draft.picking = Some((*army, *kind));
                        }
                    }
                }
                draft.version += 1;
            }
            // Clicking a board: a target while picking one, else a selection.
            UiAction::Army(id) => {
                match draft.picking {
                    Some((src, kind @ (StratKind::Attack | StratKind::Ambush))) if enemies(view, c, src).contains(id) => {
                        let s = if kind == StratKind::Attack { Strategy::Attack { target: *id } } else { Strategy::Ambush { target: *id } };
                        send_strategy(&net, src, s);
                        draft.picking = None;
                    }
                    _ if c.awaiting_me.contains(id) => {
                        draft.selected = Some(*id);
                        draft.picking = None;
                    }
                    _ => continue,
                }
                draft.version += 1;
            }
            UiAction::Tile(to) => {
                if let Some((army, StratKind::Retreat)) = draft.picking {
                    if draft.retreat.contains(to) {
                        send_strategy(&net, army, Strategy::Retreat { to: *to });
                        draft.picking = None;
                        draft.version += 1;
                    }
                }
            }
            UiAction::HitUnit(i) => {
                let Some(p) = c.pending.as_ref().filter(|_| c.i_assign) else { continue };
                let (need_m, got_m, _, _, legal, done) = hit_state(view, assets, p, &draft.hits);
                if done {
                    toasts.write(Toast::info("All damage is assigned: press Confirm"));
                } else if !legal.contains(i) {
                    toasts.write(Toast::invalid("melee hits cannot reach ranged units while a melee unit stands"));
                } else {
                    draft.hits.push((got_m < need_m, *i));
                    draft.version += 1;
                }
            }
            UiAction::HitUndo => {
                draft.hits.pop();
                draft.version += 1;
            }
            UiAction::HitAuto => {
                if let (Some(p), Some(t)) = (&c.pending, c.pending.as_ref().and_then(|p| find_army(view, p.target))) {
                    draft.hits = auto_hits(t, p, assets);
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
    // The camera goes to the map while a retreat destination is being picked.
    let on_map = matches!(draft.picking, Some((_, StratKind::Retreat)));
    if rig.battle_map != on_map {
        rig.battle_map = on_map;
        if rig.view == View::Combat {
            rig.restart();
        }
    }
}

/// Drop choices the game state has moved past.
fn sync_draft(client: Res<Client>, mut draft: ResMut<Draft>, mut rig: ResMut<CamRig>) {
    let combat = client.view.as_ref().and_then(|v| v.combat.as_ref());
    // A new strike resets the hit draft.
    if let (Some(c), Some(p)) = (combat, combat.and_then(|c| c.pending.as_ref())) {
        let k = format!("{}:{}:{}", c.round, c.history.len(), strike_key(p));
        if draft.strike_key != k {
            draft.strike_key = k;
            draft.hits.clear();
            if let (Some(view), Some(assets)) = (&client.view, &client.assets) {
                if let Some(t) = find_army(view, p.target).filter(|t| c.i_assign && forced_assignment(t, p)) {
                    draft.hits = auto_hits(t, p, assets);
                }
            }
            draft.version += 1;
        }
    }
    let waiting = |army| combat.is_some_and(|c| c.awaiting_me.contains(&army));
    if draft.picking.is_some_and(|(army, _)| !waiting(army)) {
        draft.picking = None;
        rig.battle_map = false;
        draft.version += 1;
    }
    let tiles = match (&client.view, combat, draft.picking) {
        (Some(view), Some(c), Some((army, StratKind::Retreat))) => c
            .orders
            .iter()
            .find(|o| o.army == army)
            .map(|o| targeting::retreat_targets(&view.tiles, o.side, c.tile).into_iter().collect())
            .unwrap_or_default(),
        _ => HashSet::new(),
    };
    if draft.retreat != tiles {
        draft.retreat = tiles;
    }
}

/// Armies in the order they appear: the current duel as it acts, then those
/// still waiting their turn in the gauntlet.
fn column(view: &GameView, c: &CombatView) -> (Vec<u64>, Vec<u64>) {
    let duel: Vec<u64> = if c.queue.is_empty() { c.orders.iter().map(|o| o.army).collect() } else { c.queue.clone() };
    let duel = duel.into_iter().filter(|id| find_army(view, *id).is_some()).collect();
    let waiting = view
        .tiles
        .get(&c.tile.key())
        .map(|t| c.remaining.iter().flat_map(|side| t.armies.iter().filter(|a| a.owner == *side).map(|a| a.id)).collect())
        .unwrap_or_default();
    (duel, waiting)
}

fn order_face(view: &GameView, assets: &AssetPack, army: &Army, strategy: Strategy, forced: bool) -> OrderFace {
    let kind = match strategy {
        Strategy::Attack { .. } => StratKind::Attack,
        Strategy::Ambush { .. } => StratKind::Ambush,
        Strategy::Defense => StratKind::Defense,
        Strategy::Regroup => StratKind::Regroup,
        Strategy::Retreat { .. } => StratKind::Retreat,
    };
    let cost = strategy.supply_cost(army_supply_cost(army, assets));
    let target = strategy.target().and_then(|t| find_army(view, t)).map(|t| {
        let [r, g, b, _] = side_color(view, t.owner, t).to_srgba().to_u8_array();
        ([r, g, b], t.index as u32)
    });
    OrderFace {
        kind,
        cost: matches!(kind, StratKind::Attack | StratKind::Ambush | StratKind::Defense).then_some(cost),
        gain: if kind == StratKind::Regroup { army_supply_income(army, assets) } else { 0 },
        target,
        note: if forced { "Not enough supply: forced to regroup." } else { "" },
    }
}

/// Board pitch in the column, and the gap before the waiting armies.
const PITCH: f32 = 3.45;
const WAITING_GAP: f32 = 0.7;
/// Order cards are bigger than the unit cards so they read from afar.
const ORDER_SCALE: f32 = 1.65;

#[allow(clippy::too_many_arguments)]
fn build_battle(
    mut commands: Commands,
    client: Res<Client>,
    mut rig: ResMut<CamRig>,
    draft: Res<Draft>,
    fonts: Res<Fonts>,
    mut tex: ResMut<CardTextures>,
    mut images: ResMut<Assets<Image>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    ca: Option<Res<CardAssets>>,
    cam: Query<Entity, With<MainCamera>>,
    roots: Query<Entity, With<BattleRoot>>,
    labels: Query<(Entity, &StationLabel)>,
    mut built: Local<(u64, u64, bool)>,
    // Order cards already on the table, so only new ones fly in.
    mut placed: Local<HashSet<(u64, u32)>>,
) {
    let showing = rig.view == View::Combat;
    let key = (client.version, draft.version, showing);
    let (Some(ca), Ok(cam)) = (ca, cam.single()) else { return };
    if *built == key {
        return;
    }
    *built = key;
    for e in &roots {
        commands.entity(e).despawn();
    }
    for (e, l) in &labels {
        if l.0 == View::Combat {
            commands.entity(e).despawn();
        }
    }
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let Some(c) = view.combat.as_ref().filter(|_| showing) else { return };

    let (duel, waiting) = column(view, c);
    let rows = duel.len() + waiting.len();
    let depth = rows as f32 * PITCH + if waiting.is_empty() { 0.0 } else { WAITING_GAP };
    if (rig.battle_depth - depth).abs() > 0.1 {
        rig.battle_depth = depth;
        if !rig.battle_map {
            rig.restart();
        }
    }
    let order_w = W * ORDER_SCALE;
    // Centre the board together with the order card beside it.
    let board_x = -(0.3 + order_w) / 2.0;
    let order_x = board_x + army_board::SIZE.x / 2.0 + 0.3 + order_w / 2.0;
    let origin = station_pos(View::Combat);

    let mine = selected(c, &draft);
    let targets = match draft.picking {
        Some((src, StratKind::Attack | StratKind::Ambush)) => enemies(view, c, src),
        _ => vec![],
    };
    let strike = c.pending.as_ref().filter(|_| c.i_assign).map(|p| (p.target, hit_state(view, assets, p, &draft.hits).4));
    let mut damage: Vec<(usize, i32)> = Vec::new();
    for (_, i) in &draft.hits {
        match damage.iter_mut().find(|(k, _)| k == i) {
            Some((_, d)) => *d += 1,
            None => damage.push((*i, 1)),
        }
    }

    let quad = meshes.add(Plane3d::new(Vec3::Y, Vec2::splat(0.5)));
    let mut sp = Spawn3d { tex: &mut tex, images: &mut images, mats: &mut mats, meshes: &mut meshes, ca: &ca };
    let mut texts: Labels = Vec::new();
    commands.spawn((BattleRoot, Transform::from_translation(origin), Visibility::default())).with_children(|root| {
        for (row, id) in duel.iter().chain(&waiting).enumerate() {
            let Some(army) = find_army(view, *id) else { continue };
            let gap = if row >= duel.len() { WAITING_GAP } else { 0.0 };
            let z = -depth / 2.0 + PITCH / 2.0 + row as f32 * PITCH + gap;
            let order = c.orders.iter().find(|o| o.army == *id);

            let choosing = c.step == DuelStep::Strategies && mine == Some(*id);
            let target = targets.contains(id);
            let border = if target {
                Some(sp.ca.glow_mat.clone())
            } else if choosing || c.pending.as_ref().is_some_and(|p| p.target == *id) {
                Some(sp.ca.select_mat.clone())
            } else {
                None
            };
            let hits = strike.as_ref().filter(|s| s.0 == *id).map(|s| Hits { legal: &s.1, damage: &damage });
            let click = target || (hits.is_none() && c.awaiting_me.contains(id));
            plate(root, &mut sp, assets, view, army, Vec3::new(board_x, 0.0, z), &quad, PlateLook { border, click, hits }, &mut texts);

            // The order card to the right of the board. Waiting armies have none.
            let Some(order) = order else { continue };
            let at = Vec3::new(order_x, 0.05, z);
            let active = c.step != DuelStep::Strategies && c.cursor > 0 && c.queue.get(c.cursor - 1) == Some(id);
            let mut card = Card3d {
                rest: Transform::from_translation(at).with_scale(Vec3::splat(ORDER_SCALE)),
                hover_offset: Vec3::Y * 0.3,
                hover_scale: 1.15,
                glow: if active { GlowState::Selected } else { GlowState::None },
                delay: 0.0,
                spawn_from: None,
            };
            if !order.chosen {
                // Empty slot, flashing when it is waiting for your card.
                let slot = Transform::from_translation(at).with_scale(Vec3::splat(ORDER_SCALE));
                root.spawn((Mesh3d(sp.ca.face.clone()), MeshMaterial3d(sp.ca.slot_mat.clone()), slot, Pickable::IGNORE));
                if choosing {
                    root.spawn((Mesh3d(sp.ca.glow.clone()), MeshMaterial3d(sp.ca.glow_mat.clone()), slot, Pickable::IGNORE));
                }
                continue;
            }
            if placed.insert((*id, c.round)) {
                card.spawn_from = Some(at + Vec3::new(0.0, 3.0, 5.0));
                card.rest.translation = at;
            }
            let face = order.strategy.map(|s| order_face(view, assets, army, s, order.forced_regroup));
            sp.order(root, face, card, order.acted && !active, ());
        }
    });
    for (pos, text, color, size) in texts {
        label(&mut commands, &fonts, View::Combat, origin + pos, text, color, size);
    }

    // Your hand: the order cards for the selected army.
    let Some(army) = mine.filter(|_| c.step == DuelStep::Strategies && !rig.battle_map).and_then(|id| find_army(view, id)) else { return };
    let hand = &assets.ui.hand;
    let kinds = [StratKind::Attack, StratKind::Ambush, StratKind::Defense, StratKind::Regroup, StratKind::Retreat];
    let can_retreat = !targeting::retreat_targets(&view.tiles, army.owner, c.tile).is_empty();
    // A little smaller than the action hand, to leave the boards room.
    let scale = hand.card_scale * 0.82;
    let step = scale * 1.12;
    let hand_root = commands
        .spawn((BattleRoot, Transform::IDENTITY, Visibility::default()))
        .with_children(|root| {
            for (i, kind) in kinds.into_iter().enumerate() {
                let strategy = match kind {
                    StratKind::Attack => Strategy::Attack { target: 0 },
                    StratKind::Ambush => Strategy::Ambush { target: 0 },
                    StratKind::Defense => Strategy::Defense,
                    StratKind::Regroup => Strategy::Regroup,
                    StratKind::Retreat => Strategy::Retreat { to: c.tile },
                };
                let short = strategy.supply_cost(army_supply_cost(army, assets)) > army.supply_stock;
                let mut face = order_face(view, assets, army, strategy, false);
                if short {
                    face.note = "Not enough supply: you would regroup.";
                } else if kind == StratKind::Retreat && !can_retreat {
                    face.note = "No safe tile next to this battle.";
                }
                let chosen = draft.picking == Some((army.id, kind));
                let x = (i as f32 - 2.0) * step;
                let mut rest = Transform::from_xyz(x, hand.height + 0.3, -3.2)
                    .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2))
                    .with_scale(Vec3::splat(scale));
                if chosen {
                    rest.translation.y += 0.18;
                }
                let card = Card3d {
                    rest,
                    hover_offset: Vec3::new(0.0, hand.hover_lift * 0.5, 0.3),
                    // A multiple of the resting size.
                    hover_scale: hand.hover_scale,
                    glow: if chosen { GlowState::Selected } else { GlowState::None },
                    delay: 0.0,
                    spawn_from: None,
                };
                let dim = short || (kind == StratKind::Retreat && !can_retreat);
                sp.order(root, Some(face), card, dim, (UiAction::StrategyPick { army: army.id, kind }, BlocksCamera));
            }
        })
        .id();
    commands.entity(cam).add_child(hand_root);
}

/// The strip under the top bar: what to do now, and the dice just rolled.
#[allow(clippy::too_many_arguments)]
fn build_prompt(
    mut commands: Commands,
    client: Res<Client>,
    rig: Res<CamRig>,
    draft: Res<Draft>,
    fonts: Res<Fonts>,
    roots: Query<Entity, With<PromptRoot>>,
    mut built: Local<(u64, u64, bool)>,
    mut last_history: Local<usize>,
) {
    let showing = rig.view == View::Combat;
    let key = (client.version, draft.version, showing);
    if *built == key {
        return;
    }
    *built = key;
    for e in &roots {
        commands.entity(e).despawn();
    }
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let Some(c) = view.combat.as_ref().filter(|_| showing) else { return };
    let fresh_roll = c.history.len() != *last_history;
    *last_history = c.history.len();
    let me = view.for_player;
    let player = |p: usize| view.players.get(p).map(|x| x.name.as_str()).unwrap_or("?");

    let strike = c.pending.as_ref().filter(|_| c.i_assign).map(|p| (p, hit_state(view, assets, p, &draft.hits)));
    let prompt = if let Some((p, (need_m, got_m, need_r, got_r, ..))) = &strike {
        let verb = if p.retaliation { "Retaliation" } else { "Strike" };
        format!("{verb}! Click units to assign damage: melee {got_m}/{need_m}, ranged {got_r}/{need_r}")
    } else if let Some(army) = selected(c, &draft).and_then(|id| find_army(view, id)) {
        match draft.picking {
            Some((_, StratKind::Retreat)) => "Click a flashing tile to retreat to".into(),
            Some(_) => "Click the army board to target".into(),
            None => format!("Place an order card for {}", army_title(view, army)),
        }
    } else if let Some(p) = &c.pending {
        format!("Waiting for {} to assign {} damage", player(p.by_player), p.melee + p.ranged)
    } else {
        let waiting: std::collections::BTreeSet<&str> = c
            .orders
            .iter()
            .filter(|o| !o.chosen)
            .filter_map(|o| match o.side {
                Side::Player(p) => Some(player(p)),
                Side::Neutral => c.neutral_controller.map(player),
            })
            .collect();
        format!("Waiting for orders from {}", waiting.into_iter().collect::<Vec<_>>().join(", "))
    };
    let neutrals = if c.neutral_controller == Some(me) { " · you command the neutrals" } else { "" };

    commands
        .spawn((PromptRoot, Node { position_type: PositionType::Absolute, top: px(56), width: percent(100), justify_content: JustifyContent::Center, ..default() }, Pickable::IGNORE, GlobalZIndex(8)))
        .with_children(|root| {
            root.spawn((
                BlocksCamera,
                Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(6), padding: UiRect::axes(px(18), px(8)), border_radius: BorderRadius::all(px(12)), max_width: percent(90), ..default() },
                BackgroundColor(Color::srgba(0.16, 0.05, 0.04, 0.9)),
            ))
            .with_children(|b| {
                b.spawn(txt(&fonts, format!("Battle at {} · round {}/{}{neutrals}", c.tile, c.round, c.max_rounds), 13.0, MUTED));
                b.spawn(bold(&fonts, prompt, 17.0, GOLD));
                if let Some(s) = c.history.last() {
                    b.spawn(Node { align_items: AlignItems::Center, column_gap: px(5), row_gap: px(5), flex_wrap: FlexWrap::Wrap, justify_content: JustifyContent::Center, ..default() }).with_children(|tray| {
                        tray.spawn(txt(&fonts, format!("{} hits {}: {} melee, {} ranged", s.attacker_label, s.target_label, s.melee, s.ranged), 13.0, INK));
                        for (n, die) in s.dice.iter().enumerate() {
                            let color = assets.dice.get(&die.dice_id).map(|x| hex_color(&x.required.color)).unwrap_or(MUTED);
                            let id = tray.spawn(Node::default()).id();
                            tray.commands().entity(id).with_children(|w| die_face(w, &fonts, color, die.stars, 32.0));
                            if fresh_roll {
                                tray.commands().entity(id).insert(RollingDie { left: 0.5 + n as f32 * 0.06, stars: die.stars, seed: n as u32 * 7 + 3 });
                            }
                        }
                    });
                }
                if let Some((_, (.., done))) = strike {
                    b.spawn(Node { column_gap: px(10), ..default() }).with_children(|r| {
                        button(r, &fonts, "Undo", UiAction::HitUndo, Color::srgb(0.3, 0.3, 0.35), 15.0);
                        button(r, &fonts, "Auto-assign", UiAction::HitAuto, Color::srgb(0.3, 0.38, 0.55), 15.0);
                        if done {
                            button(r, &fonts, "Confirm damage", UiAction::HitConfirm, Color::srgb(0.65, 0.5, 0.15), 16.0);
                        } else {
                            disabled_button(r, &fonts, "Confirm damage", 16.0);
                        }
                    });
                } else if draft.picking.is_some() {
                    button(b, &fonts, "Back", UiAction::Cancel, BUTTON_DANGER, 14.0);
                }
            });
        });
}

/// Open the summary when a battle ends.
fn update_report(mut actions: MessageReader<UiAction>, client: Res<Client>, mut report: ResMut<Report>) {
    // The report is written only on a change: touching it every frame would
    // rebuild the panel under the pointer and swallow clicks.
    if actions.read().any(|a| matches!(a, UiAction::HideReport)) && report.open {
        report.open = false;
    }
    let Some(view) = &client.view else { return };
    let fighting = view.combat.is_some();
    if report.fighting != fighting {
        report.fighting = fighting;
        report.open = !fighting && !view.battle_losses.is_empty();
    }
}

fn build_report(mut commands: Commands, report: Res<Report>, client: Res<Client>, fonts: Res<Fonts>, roots: Query<Entity, With<ReportRoot>>) {
    if !report.is_changed() {
        return;
    }
    for e in &roots {
        commands.entity(e).despawn();
    }
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    if !report.open {
        return;
    }
    commands
        .spawn((ReportRoot, Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() }, Pickable::IGNORE, GlobalZIndex(30)))
        .with_children(|root| {
            root.spawn((
                BlocksCamera,
                Node { width: px(520), max_width: percent(94), max_height: percent(80), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(10), ..panel_node() },
                BackgroundColor(Color::srgba(0.12, 0.05, 0.04, 0.97)),
                BorderColor::all(GOLD),
            ))
            .with_children(|p| {
                p.spawn(serif(&fonts, "Battle losses", 26.0, GOLD));
                p.spawn(Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(10), overflow: Overflow::scroll_y(), flex_shrink: 1.0, min_height: px(0), ..default() })
                    .with_children(|list| {
                        for army in &view.battle_losses {
                            let (name, color) = match army.side {
                                Side::Player(p) => (
                                    format!("{} · Army {}", view.players[p].name, army.index),
                                    hex_color(&view.players[p].color),
                                ),
                                Side::Neutral => (format!("Neutral army {}", army.index), hex_color("#95a5a6")),
                            };
                            list.spawn(Node { column_gap: px(10), align_items: AlignItems::FlexStart, ..default() }).with_children(|row| {
                                row.spawn((Node { width: px(14), height: px(18), flex_shrink: 0.0, ..default() }, BackgroundColor(color)));
                                row.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(2), ..default() }).with_children(|c| {
                                    let fate = if army.wiped_out { " · wiped out" } else { "" };
                                    c.spawn(bold(&fonts, format!("{name}{fate}"), 16.0, INK));
                                    if army.lost.is_empty() {
                                        c.spawn(txt(&fonts, "No losses", 14.0, MUTED));
                                    }
                                    let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
                                    for id in &army.lost {
                                        *counts.entry(assets.unit(id).map(|u| u.required.title.as_str()).unwrap_or(id)).or_default() += 1;
                                    }
                                    for (unit, n) in counts {
                                        c.spawn(txt(&fonts, format!("-{n}  {unit}"), 14.0, Color::srgb(0.95, 0.55, 0.45)));
                                    }
                                });
                            });
                        }
                    });
                button(p, &fonts, "Hide", UiAction::HideReport, BUTTON, 16.0);
            });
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
