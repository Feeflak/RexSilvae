//! The battle, played on the table (spec 11.1): your heroes' boards on the left
//! and the enemy's on the right, each in the order they act, with their order
//! cards between them. Orders are cards picked from your hand; targets and items
//! are chosen by clicking the boards. Only the prompt, the chronicle and the
//! wheels (see `wheel`) are flat UI.

use std::collections::HashSet;

use bevy::prelude::*;
use rexsilvae_shared::assets::{ActionSpec, AssetPack};
use rexsilvae_shared::combat::{ActionSource, CombatView, DuelStep, FighterView, Order, PlannedAction, action_targets, available_actions, find_action, repairable};
use rexsilvae_shared::protocol::ClientMessage;
use rexsilvae_shared::state::{GameState, GameView};
use rexsilvae_shared::targeting;
use rexsilvae_shared::types::{Hero, HexCoord, Side};

use crate::camera::{CamRig, MainCamera, station_pos};
use crate::card3d::{Card3d, CardAssets, CardTextures, GlowState, Spawn3d, W};
use crate::cards::{BoardFace, OrderFace, hero_board, hero_title, side_rgb};
use crate::hud::BlocksCamera;
use crate::net::Net;
use crate::stations::{ItemLook, PlateLook, plate};
use crate::theme::*;
use crate::wheel::Wheels;
use crate::{Client, Screen, Toast, UiAction, View};

/// A card in the order hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pick {
    Action(ActionSource),
    Wait,
    Retreat,
    /// Skip the second action.
    Done,
}

#[derive(Clone, Debug, PartialEq)]
enum Choosing {
    Targets { source: ActionSource, chosen: Vec<u64> },
    Repair { source: ActionSource, holder: u64 },
    Retreat,
}

#[derive(Resource, Default)]
pub struct Draft {
    /// Which of my heroes is getting orders.
    selected: Option<u64>,
    /// First action, when a second one is allowed.
    plan: Vec<PlannedAction>,
    choosing: Option<Choosing>,
    /// Tiles the retreating hero may go to (flashed on the map).
    pub retreat: HashSet<HexCoord>,
    /// Combat round the draft belongs to.
    round: (HexCoord, u32),
    version: u64,
}

impl Draft {
    fn clear(&mut self) {
        self.plan.clear();
        self.choosing = None;
        self.version += 1;
    }
}

/// The result of the last battles, on screen until hidden.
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
            .add_systems(Update, (combat_actions, sync_draft, build_battle, build_prompt).chain().run_if(in_state(Screen::Game)))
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

/// The hero whose orders I am choosing: the clicked one, else the first waiting.
fn selected(c: &CombatView, draft: &Draft) -> Option<u64> {
    draft.selected.filter(|h| c.awaiting_me.contains(h)).or_else(|| c.awaiting_me.first().copied())
}

fn find_hero(view: &GameView, id: u64) -> Option<&Hero> {
    targeting::find_hero(&view.tiles, id).map(|(_, h)| h)
}

fn sides(c: &CombatView) -> Vec<(u64, Side)> {
    c.fighters.iter().map(|f| (f.hero, f.side)).collect()
}

/// Heroes that could still be added to the targets being chosen.
fn legal_targets(view: &GameView, assets: &AssetPack, c: &CombatView, draft: &Draft) -> Vec<u64> {
    let (Some(user), Some(Choosing::Targets { source, .. })) = (selected(c, draft), &draft.choosing) else { return vec![] };
    let Some(spec) = find_hero(view, user).and_then(|h| find_action(h, *source, assets)) else { return vec![] };
    let mut legal = action_targets(&sides(c), user, spec);
    if spec.repair > 0 {
        legal.retain(|h| find_hero(view, *h).is_some_and(|h| h.items.iter().any(|i| repairable(i, assets))));
    }
    legal
}

fn send_order(net: &Net, hero: u64, order: Order, draft: &mut Draft) {
    net.send(ClientMessage::SubmitOrder { hero, order });
    draft.selected = None;
    draft.clear();
}

/// An action is fully specified: send it, or wait for the second one.
fn planned(net: &Net, view: &GameView, assets: &AssetPack, user: u64, action: PlannedAction, draft: &mut Draft) {
    draft.choosing = None;
    draft.plan.push(action);
    let quick = find_hero(view, user).is_some_and(|h| draft.plan.iter().any(|a| find_action(h, a.source, assets).is_some_and(|s| s.second_action)));
    if draft.plan.len() == 2 || !quick {
        let actions = std::mem::take(&mut draft.plan);
        send_order(net, user, Order::Act { actions }, draft);
    }
    draft.version += 1;
}

/// The targets are known; some actions still need an item.
fn targets_chosen(net: &Net, view: &GameView, assets: &AssetPack, user: u64, source: ActionSource, targets: Vec<u64>, draft: &mut Draft) {
    let repair = find_hero(view, user).and_then(|h| find_action(h, source, assets)).is_some_and(|s| s.repair > 0);
    if !repair {
        planned(net, view, assets, user, PlannedAction { source, targets, repair: None }, draft);
        return;
    }
    let holder = targets.first().copied().unwrap_or(user);
    let worn: Vec<u64> = find_hero(view, holder).map(|h| h.items.iter().filter(|i| repairable(i, assets)).map(|i| i.uid).collect()).unwrap_or_default();
    match worn[..] {
        [only] => planned(net, view, assets, user, PlannedAction { source, targets, repair: Some(only) }, draft),
        _ => {
            draft.choosing = Some(Choosing::Repair { source, holder });
            draft.version += 1;
        }
    }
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
            UiAction::PickAction { hero, pick } => {
                let Some(h) = find_hero(view, *hero) else { continue };
                draft.choosing = None;
                draft.version += 1;
                let source = match pick {
                    Pick::Wait => {
                        send_order(&net, *hero, Order::Wait, &mut draft);
                        continue;
                    }
                    Pick::Done => {
                        let actions = std::mem::take(&mut draft.plan);
                        send_order(&net, *hero, Order::Act { actions }, &mut draft);
                        continue;
                    }
                    Pick::Retreat => {
                        let wait = GameState::rounds_until_retreat(c.round, assets);
                        if wait > 0 {
                            toasts.write(Toast::invalid(format!("you can retreat in {wait} more round(s)")));
                        } else if targeting::retreat_targets(&view.tiles, h.owner, c.tile).is_empty() {
                            toasts.write(Toast::invalid("there is no safe tile next to this battle"));
                        } else {
                            draft.plan.clear();
                            draft.choosing = Some(Choosing::Retreat);
                        }
                        continue;
                    }
                    Pick::Action(source) => *source,
                };
                let Some(spec) = find_action(h, source, assets) else { continue };
                if !spec.needs_target() {
                    targets_chosen(&net, view, assets, *hero, source, vec![], &mut draft);
                    continue;
                }
                draft.choosing = Some(Choosing::Targets { source, chosen: vec![] });
                let legal = legal_targets(view, assets, c, &draft);
                if legal.is_empty() {
                    draft.choosing = None;
                    toasts.write(Toast::invalid(format!("{} has nobody to target", spec.name)));
                } else if legal.len() == 1 {
                    targets_chosen(&net, view, assets, *hero, source, legal, &mut draft);
                }
            }
            // Clicking a board: a target while choosing one, else a selection.
            UiAction::Hero(id) => {
                let legal = legal_targets(view, assets, c, &draft);
                let user = selected(c, &draft);
                if let (Some(user), Some(Choosing::Targets { source, chosen })) = (user, &mut draft.choosing) {
                    if !legal.contains(id) {
                        toasts.write(Toast::invalid("that hero is not a valid target"));
                        continue;
                    }
                    match chosen.iter().position(|t| t == id) {
                        Some(i) => {
                            chosen.remove(i);
                        }
                        None => chosen.push(*id),
                    }
                    let max = find_hero(view, user).and_then(|h| find_action(h, *source, assets)).map(|s| s.max_targets()).unwrap_or(1);
                    let (source, chosen) = (*source, chosen.clone());
                    if chosen.len() >= max.min(legal.len()) {
                        targets_chosen(&net, view, assets, user, source, chosen, &mut draft);
                    }
                    draft.version += 1;
                } else if c.awaiting_me.contains(id) && user != Some(*id) {
                    draft.selected = Some(*id);
                    draft.clear();
                }
            }
            UiAction::Confirm => {
                if let (Some(user), Some(Choosing::Targets { source, chosen })) = (selected(c, &draft), draft.choosing.clone()) {
                    if !chosen.is_empty() {
                        targets_chosen(&net, view, assets, user, source, chosen, &mut draft);
                    }
                }
            }
            UiAction::Item(uid) => {
                if c.i_absorb {
                    net.send(ClientMessage::AbsorbHit { item: *uid });
                } else if let (Some(user), Some(Choosing::Repair { source, holder })) = (selected(c, &draft), draft.choosing.clone()) {
                    let needs_target = find_hero(view, user).and_then(|h| find_action(h, source, assets)).is_some_and(|s| s.needs_target());
                    let targets = if needs_target { vec![holder] } else { vec![] };
                    planned(&net, view, assets, user, PlannedAction { source, targets, repair: Some(*uid) }, &mut draft);
                }
            }
            UiAction::Tile(to) => {
                if let (Some(user), Some(Choosing::Retreat)) = (selected(c, &draft), &draft.choosing) {
                    if draft.retreat.contains(to) {
                        send_order(&net, user, Order::Retreat { to: *to }, &mut draft);
                    }
                }
            }
            UiAction::Cancel => {
                if draft.choosing.take().is_none() {
                    draft.plan.clear();
                }
                draft.version += 1;
            }
            _ => {}
        }
    }
    // The camera goes to the map while a retreat destination is being picked.
    let on_map = draft.choosing == Some(Choosing::Retreat);
    if rig.battle_map != on_map {
        rig.battle_map = on_map;
        if rig.view == View::Combat {
            rig.restart();
        }
    }
}

/// Drop choices the game has moved past, and apply my strike once every wheel
/// has come to rest.
fn sync_draft(client: Res<Client>, net: Res<Net>, wheels: Res<Wheels>, mut draft: ResMut<Draft>, mut rig: ResMut<CamRig>, mut resolved: Local<(u64, u64)>) {
    let combat = client.view.as_ref().and_then(|v| v.combat.as_ref());
    if let Some((c, s)) = combat.and_then(|c| c.strike.as_ref().filter(|_| c.i_spin).map(|s| (c, s))) {
        // Sent again only if a newer state still shows the strike waiting.
        if s.all_spun() && wheels.ready(s) && *resolved != (s.id, client.version) {
            *resolved = (s.id, client.version);
            net.send(ClientMessage::ResolveStrike);
        }
        let _ = c;
    }
    let round = combat.map(|c| (c.tile, c.round)).unwrap_or_default();
    if draft.round != round || (draft.choosing.is_some() && combat.is_none_or(|c| c.awaiting_me.is_empty())) {
        draft.round = round;
        draft.selected = None;
        draft.clear();
        rig.battle_map = false;
    }
    let tiles = match (&client.view, combat, &draft.choosing) {
        (Some(view), Some(c), Some(Choosing::Retreat)) => selected(c, &draft)
            .and_then(|h| find_hero(view, h))
            .map(|h| targeting::retreat_targets(&view.tiles, h.owner, c.tile).into_iter().collect())
            .unwrap_or_default(),
        _ => HashSet::new(),
    };
    if draft.retreat != tiles {
        draft.retreat = tiles;
    }
}

fn spec_color(spec: &ActionSpec) -> [u8; 3] {
    if spec.is_attack() {
        [0x9c, 0x2f, 0x25]
    } else if spec.is_hostile() {
        [0x6d, 0x35, 0x86]
    } else if spec.is_reaction() {
        [0x27, 0x56, 0x92]
    } else {
        [0x3a, 0x74, 0x3c]
    }
}

fn action_face(view: &GameView, assets: &AssetPack, hero: &Hero, source: ActionSource, targets: &[u64]) -> Option<OrderFace> {
    // Looked up without `find_action`, which hides items broken meanwhile.
    let (spec, from) = match source {
        ActionSource::Base { index } => (assets.hero(&hero.config_id)?.actions.get(index)?, assets.hero_title(&hero.config_id).to_string()),
        ActionSource::Item { uid, index } => {
            let item = hero.item(uid)?;
            let cfg = assets.item(&item.config_id)?;
            (cfg.actions.get(index)?, format!("{} · {}/{} uses", cfg.required.title, item.uses, cfg.required.uses))
        }
    };
    Some(OrderFace {
        title: spec.name.clone(),
        source: from,
        text: spec.describe(),
        color: spec_color(spec),
        targets: targets.iter().filter_map(|t| find_hero(view, *t)).map(|h| (side_rgb(view, h.owner), h.index)).collect(),
        note: String::new(),
    })
}

fn plain_face(title: &str, text: &str, note: String) -> OrderFace {
    OrderFace { title: title.into(), source: String::new(), text: text.into(), color: [0x60, 0x60, 0x60], targets: vec![], note }
}

/// The cards showing a revealed order.
fn order_faces(view: &GameView, assets: &AssetPack, hero: &Hero, order: &Order) -> Vec<OrderFace> {
    match order {
        Order::Wait => vec![plain_face("Wait", "Does nothing this round.", String::new())],
        Order::Retreat { to } => vec![plain_face("Retreat", &format!("Leaves for {to}."), String::new())],
        Order::Act { actions } => actions.iter().filter_map(|a| action_face(view, assets, hero, a.source, &a.targets)).collect(),
    }
}

/// Board pitch in a column.
const PITCH: f32 = 3.35;
/// Order cards are bigger than item cards so they read from afar.
const ORDER_SCALE: f32 = 1.55;
/// Half the strip between the two columns, where the order cards lie.
const AISLE: f32 = 1.85;

#[allow(clippy::too_many_arguments)]
fn build_battle(
    mut commands: Commands,
    client: Res<Client>,
    mut rig: ResMut<CamRig>,
    draft: Res<Draft>,
    mut tex: ResMut<CardTextures>,
    mut images: ResMut<Assets<Image>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    ca: Option<Res<CardAssets>>,
    cam: Query<Entity, With<MainCamera>>,
    roots: Query<Entity, With<BattleRoot>>,
    mut built: Local<(u64, u64, bool)>,
    // Order cards already on the table, so only new ones fly in.
    mut placed: Local<HashSet<(u64, HexCoord, u32)>>,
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
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let Some(c) = view.combat.as_ref().filter(|_| showing) else { return };

    // My side on the left; if I am not fighting, the defenders.
    let me = Side::Player(view.for_player);
    let left = if c.challenger == me || (c.champion != me && c.fighters.iter().any(|f| f.mine && f.side == c.challenger)) { c.challenger } else { c.champion };
    let columns: [Vec<&FighterView>; 2] = [
        c.fighters.iter().filter(|f| f.side == left).collect(),
        c.fighters.iter().filter(|f| f.side != left).collect(),
    ];
    let depth = columns.iter().map(|x| x.len()).max().unwrap_or(1).max(1) as f32 * PITCH;
    if (rig.battle_depth - depth).abs() > 0.1 {
        rig.battle_depth = depth;
        if !rig.battle_map {
            rig.restart();
        }
    }
    let origin = station_pos(View::Combat);
    let mine = selected(c, &draft);
    let legal = legal_targets(view, assets, c, &draft);
    let chosen = match &draft.choosing {
        Some(Choosing::Targets { chosen, .. }) => chosen.clone(),
        _ => vec![],
    };

    let quad = meshes.add(Plane3d::new(Vec3::Y, Vec2::splat(0.5)));
    let mut sp = Spawn3d { tex: &mut tex, images: &mut images, mats: &mut mats, meshes: &mut meshes, ca: &ca };
    commands.spawn((BattleRoot, Transform::from_translation(origin), Visibility::default())).with_children(|root| {
        for (col, fighters) in columns.iter().enumerate() {
            let dir = if col == 0 { -1.0 } else { 1.0 };
            for (row, f) in fighters.iter().enumerate() {
                let Some(hero) = find_hero(view, f.hero) else { continue };
                let z = -(fighters.len() as f32) * PITCH / 2.0 + PITCH / 2.0 + row as f32 * PITCH;
                let choosing = mine == Some(f.hero);
                let target = legal.contains(&f.hero);
                let picked = chosen.contains(&f.hero);
                let hit = c.strike.as_ref().is_some_and(|s| s.rolls.iter().any(|r| r.target == f.hero));
                let border = if target && !picked {
                    Some(sp.ca.glow_mat.clone())
                } else if picked || choosing || hit || c.active == Some(f.hero) {
                    Some(sp.ca.select_mat.clone())
                } else {
                    None
                };
                let absorbing = c.absorb.as_ref().filter(|a| c.i_absorb && a.hero == f.hero);
                let items = if absorbing.is_some() {
                    Some(hero.items.iter().filter(|i| i.uses > 0).map(|i| i.uid).collect())
                } else if matches!(draft.choosing, Some(Choosing::Repair { holder, .. }) if holder == f.hero) {
                    Some(hero.items.iter().filter(|i| repairable(i, assets)).map(|i| i.uid).collect())
                } else {
                    None
                };
                let look = PlateLook {
                    border,
                    click: target || c.awaiting_me.contains(&f.hero),
                    items: items.map(|flash| ItemLook { flash, selected: None }),
                };
                let x = dir * (AISLE + hero_board::SIZE.x / 2.0);
                plate(root, &mut sp, assets, BoardFace::new(view, assets, hero, &f.effects), hero, Vec3::new(x, 0.0, z), &quad, look);

                // The order card beside the board, in the aisle.
                let at = Vec3::new(dir * (0.1 + W * ORDER_SCALE / 2.0), 0.05, z);
                let active = c.active == Some(f.hero);
                let slot = Transform::from_translation(at).with_scale(Vec3::splat(ORDER_SCALE));
                if !f.chosen {
                    // Empty slot, flashing while it waits for your card.
                    root.spawn((Mesh3d(sp.ca.face.clone()), MeshMaterial3d(sp.ca.slot_mat.clone()), slot, Pickable::IGNORE));
                    if choosing {
                        root.spawn((Mesh3d(sp.ca.glow.clone()), MeshMaterial3d(sp.ca.glow_mat.clone()), slot, Pickable::IGNORE));
                    }
                    continue;
                }
                let fresh = placed.insert((f.hero, c.tile, c.round));
                let faces: Vec<Option<OrderFace>> = match &f.order {
                    Some(o) => order_faces(view, assets, hero, o).into_iter().map(Some).collect(),
                    None => vec![None],
                };
                let n = faces.len();
                for (i, face) in faces.into_iter().enumerate() {
                    // A second action peeks out below the first.
                    let shift = Vec3::new(0.0, 0.01 * (n - i) as f32, if n > 1 { i as f32 * 0.8 - 0.4 } else { 0.0 });
                    let scale = if n > 1 { ORDER_SCALE * 0.8 } else { ORDER_SCALE };
                    let card = Card3d {
                        rest: Transform::from_translation(at + shift).with_scale(Vec3::splat(scale)),
                        hover_offset: Vec3::Y * 0.5,
                        hover_scale: 1.25,
                        glow: if active { GlowState::Selected } else { GlowState::None },
                        delay: 0.0,
                        spawn_from: fresh.then_some(at + Vec3::new(0.0, 3.0, 5.0)),
                    };
                    sp.order(root, face, card, f.acted && !active, ());
                }
            }
        }
    });

    // Your hand: what the selected hero can do.
    if rig.battle_map || c.step != DuelStep::Orders {
        return;
    }
    let Some(hero) = mine.and_then(|id| find_hero(view, id)) else { return };
    let mut hand: Vec<(Pick, OrderFace, bool)> = available_actions(hero, assets)
        .into_iter()
        .filter(|(source, _)| draft.plan.iter().all(|p| p.source != *source))
        .filter_map(|(source, _)| action_face(view, assets, hero, source, &[]).map(|f| (Pick::Action(source), f, false)))
        .collect();
    if draft.plan.is_empty() {
        hand.push((Pick::Wait, plain_face("Wait", "Do nothing this round.", String::new()), false));
        if hero.owner != Side::Neutral {
            let wait = GameState::rounds_until_retreat(c.round, assets);
            let note = if wait > 0 { format!("In {wait} more round(s)") } else { String::new() };
            hand.push((Pick::Retreat, plain_face("Retreat", "Leave for a neighbouring tile without enemies. You will gather nothing this round.", note), wait > 0));
        }
    } else {
        hand.push((Pick::Done, plain_face("Done", "No second action.", String::new()), false));
    }
    let ui = &assets.ui.hand;
    // A little smaller than the action hand, to leave the boards room.
    let scale = ui.card_scale * 0.86;
    let n = hand.len();
    let step = (scale * 1.06).min(4.1 * (rig.aspect / (16.0 / 9.0)).min(1.0) / (n.max(2) - 1) as f32);
    let hand_root = commands
        .spawn((BattleRoot, Transform::IDENTITY, Visibility::default()))
        .with_children(|root| {
            for (i, (pick, face, dim)) in hand.into_iter().enumerate() {
                let chosen = match (&draft.choosing, pick) {
                    (Some(Choosing::Targets { source, .. } | Choosing::Repair { source, .. }), Pick::Action(s)) => *source == s,
                    (Some(Choosing::Retreat), Pick::Retreat) => true,
                    _ => false,
                };
                let x = (i as f32 - (n as f32 - 1.0) / 2.0) * step;
                let mut rest = Transform::from_xyz(x, ui.height + 0.24, -3.2 + i as f32 * 0.008)
                    .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2))
                    .with_scale(Vec3::splat(scale));
                if chosen {
                    rest.translation.y += 0.18;
                }
                let card = Card3d {
                    rest,
                    hover_offset: Vec3::new(0.0, ui.hover_lift * 0.6, 0.35),
                    hover_scale: ui.hover_scale * 1.1,
                    glow: if chosen { GlowState::Selected } else { GlowState::None },
                    delay: 0.0,
                    spawn_from: None,
                };
                sp.order(root, Some(face), card, dim, (UiAction::PickAction { hero: hero.id, pick }, BlocksCamera));
            }
        })
        .id();
    commands.entity(cam).add_child(hand_root);
}

/// The strip under the top bar (what to do now) and the battle chronicle.
#[allow(clippy::too_many_arguments)]
fn build_prompt(
    mut commands: Commands,
    client: Res<Client>,
    rig: Res<CamRig>,
    draft: Res<Draft>,
    wheels: Res<Wheels>,
    fonts: Res<Fonts>,
    roots: Query<Entity, With<PromptRoot>>,
    mut built: Local<(u64, u64, u64, bool)>,
) {
    let showing = rig.view == View::Combat;
    let key = (client.version, draft.version, wheels.version, showing);
    if *built == key {
        return;
    }
    *built = key;
    for e in &roots {
        commands.entity(e).despawn();
    }
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let Some(c) = view.combat.as_ref().filter(|_| showing) else { return };
    let player = |p: usize| view.players.get(p).map(|x| x.name.as_str()).unwrap_or("?");
    let name = |id: u64| find_hero(view, id).map(|h| hero_title(view, assets, h)).unwrap_or_else(|| "a fallen hero".into());

    let user = selected(c, &draft);
    let prompt = if let Some(a) = &c.absorb {
        if c.i_absorb {
            format!("{} damage would kill {}! Click an item to take the hit", a.damage, name(a.hero))
        } else {
            format!("Waiting for {} to choose the item that takes the hit", player(a.by_player))
        }
    } else if let Some(s) = &c.strike {
        if c.i_spin { format!("Press SPIN for each wheel ({}/{} stopped)", wheels.landed_count(s), s.rolls.len()) } else { format!("Waiting for {} to spin the wheels", player(s.by_player)) }
    } else if let Some(hero) = user {
        let spec = |source| find_hero(view, hero).and_then(|h| find_action(h, source, assets));
        match &draft.choosing {
            Some(Choosing::Retreat) => "Click a flashing tile to retreat to".into(),
            Some(Choosing::Repair { holder, .. }) => format!("Click the item of {} to repair", name(*holder)),
            Some(Choosing::Targets { source, chosen }) => match spec(*source) {
                Some(s) if s.max_targets() > 1 => format!("{}: click up to {} flashing boards ({} chosen)", s.name, s.max_targets(), chosen.len()),
                Some(s) => format!("{}: click a flashing board", s.name),
                None => String::new(),
            },
            None if !draft.plan.is_empty() => format!("Choose a second action for {}", name(hero)),
            None => format!("Choose an action for {}", name(hero)),
        }
    } else {
        let waiting: std::collections::BTreeSet<&str> = c
            .fighters
            .iter()
            .filter(|f| !f.chosen)
            .filter_map(|f| match f.side {
                Side::Player(p) => Some(player(p)),
                Side::Neutral => c.neutral_controller.map(player),
            })
            .collect();
        format!("Waiting for orders from {}", waiting.into_iter().collect::<Vec<_>>().join(", "))
    };
    let neutrals = if c.neutral_controller == Some(view.for_player) { " · you command the neutrals" } else { "" };
    let next: Vec<&str> = c.remaining.iter().map(|s| s.player_index().map(player).unwrap_or("the neutrals")).collect();
    let next = if next.is_empty() { String::new() } else { format!(" · the winner then faces {}", next.join(", ")) };

    commands
        .spawn((PromptRoot, Node { position_type: PositionType::Absolute, top: px(56), width: percent(100), justify_content: JustifyContent::Center, ..default() }, Pickable::IGNORE, GlobalZIndex(8)))
        .with_children(|root| {
            root.spawn((
                BlocksCamera,
                Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(6), padding: UiRect::axes(px(18), px(8)), border_radius: BorderRadius::all(px(12)), max_width: percent(90), ..default() },
                BackgroundColor(Color::srgba(0.16, 0.05, 0.04, 0.9)),
            ))
            .with_children(|b| {
                b.spawn(txt(&fonts, format!("Battle at {} · round {}{neutrals}{next}", c.tile, c.round), 13.0, MUTED));
                b.spawn(bold(&fonts, prompt, 17.0, GOLD));
                if user.is_some() && (draft.choosing.is_some() || !draft.plan.is_empty()) {
                    b.spawn(Node { column_gap: px(10), ..default() }).with_children(|r| {
                        button(r, &fonts, "Back", UiAction::Cancel, BUTTON_DANGER, 14.0);
                        if matches!(&draft.choosing, Some(Choosing::Targets { chosen, .. }) if !chosen.is_empty()) {
                            button(r, &fonts, "Confirm targets", UiAction::Confirm, Color::srgb(0.65, 0.5, 0.15), 14.0);
                        }
                    });
                }
            });
        });
    if c.log.is_empty() {
        return;
    }
    commands
        .spawn((
            PromptRoot,
            BlocksCamera,
            Node { position_type: PositionType::Absolute, top: px(56), left: px(10), width: px(270), flex_direction: FlexDirection::Column, row_gap: px(2), padding: UiRect::all(px(10)), border_radius: BorderRadius::all(px(10)), ..default() },
            BackgroundColor(Color::srgba(0.08, 0.05, 0.04, 0.82)),
            GlobalZIndex(7),
        ))
        .with_children(|p| {
            let lines: Vec<&String> = c.log.iter().rev().take(9).collect();
            for (i, line) in lines.into_iter().rev().enumerate() {
                p.spawn(txt(&fonts, line.clone(), 12.0, if i >= 6 { INK } else { MUTED }));
            }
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
        report.open = !fighting && !view.battle_report.is_empty();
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
                p.spawn(serif(&fonts, "After the battle", 26.0, GOLD));
                p.spawn(Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(8), overflow: Overflow::scroll_y(), flex_shrink: 1.0, min_height: px(0), ..default() })
                    .with_children(|list| {
                        for r in &view.battle_report {
                            let [cr, cg, cb] = side_rgb(view, r.side);
                            let owner = r.side.player_index().and_then(|p| view.players.get(p)).map(|p| format!("{} · ", p.name)).unwrap_or_default();
                            let (fate, color) = if r.hp_after <= 0 {
                                ("has fallen".to_string(), Color::srgb(0.95, 0.45, 0.4))
                            } else if r.retreated {
                                (format!("retreated, ♥{} → ♥{}", r.hp_before, r.hp_after), Color::srgb(0.95, 0.8, 0.45))
                            } else {
                                (format!("♥{} → ♥{}", r.hp_before, r.hp_after), MUTED)
                            };
                            list.spawn(Node { column_gap: px(10), align_items: AlignItems::Center, ..default() }).with_children(|row| {
                                row.spawn((Node { width: px(14), height: px(18), flex_shrink: 0.0, ..default() }, BackgroundColor(Color::srgb_u8(cr, cg, cb))));
                                row.spawn(bold(&fonts, format!("{owner}{} {}", assets.hero_title(&r.config_id), r.index), 16.0, INK));
                                row.spawn(txt(&fonts, fate, 14.0, color));
                            });
                        }
                    });
                button(p, &fonts, "Hide", UiAction::HideReport, BUTTON, 16.0);
            });
        });
}
