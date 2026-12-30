//! Station panels shown when the camera arrives at Deck, Armies, Market or the
//! Wheel Codex.

use bevy::prelude::*;
use rexsilvae_shared::assets::CardPick;
use rexsilvae_shared::state::GameView;
use rexsilvae_shared::types::{CardKind, Side, TileState};

use crate::camera::CamRig;
use crate::cards::{CardLook, Ctx, PlateOpts, army_plate, spawn_card};
use crate::hud::BlocksCamera;
use crate::play::{Play, Step, affordable, compute_step, valid_armies};
use crate::theme::*;
use crate::wheel::WheelPicture;
use crate::{Client, Screen, UiAction, UiVersion, View};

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

#[allow(clippy::too_many_arguments)]
fn build_panel(
    mut commands: Commands,
    client: Res<Client>,
    ui: Res<UiVersion>,
    rig: Res<CamRig>,
    play: Res<Play>,
    fonts: Res<Fonts>,
    icons: Res<Icons>,
    server: Res<AssetServer>,
    root_dir: Res<AssetsRoot>,
    mut art: ResMut<ArtCache>,
    roots: Query<Entity, With<PanelRoot>>,
    mut built: Local<(u64, u64, View, bool, String)>,
) {
    let arrived = !rig.moving();
    let sel_sig = format!("{:?}", play.sel);
    let key = (client.version, ui.0, rig.view, arrived, sel_sig);
    if *built == key {
        return;
    }
    *built = key;
    for e in &roots {
        commands.entity(e).despawn();
    }
    if !arrived || rig.view != View::Codex {
        return;
    }
    let (Some(view), Some(assets)) = (&client.view, &client.assets) else { return };
    let mut ctx = Ctx { fonts: &fonts, icons: &icons, assets, art: &mut art, server: &server, root: &root_dir };
    let step = play.sel.as_ref().map(|s| compute_step(s, assets, view));
    commands
        .spawn((
            PanelRoot,
            BlocksCamera,
            Node {
                position_type: PositionType::Absolute,
                top: px(62),
                bottom: px(if rig.view == View::Codex { 20.0 } else { 236.0 }),
                left: percent(3),
                right: percent(3),
                overflow: Overflow::scroll_y(),
                ..panel_node()
            },
            BackgroundColor(Color::srgba(0.07, 0.10, 0.08, 0.93)),
            BorderColor::all(LINE),
            GlobalZIndex(5),
        ))
        .with_children(|p| match rig.view {
            View::Deck => deck_panel(p, &mut ctx, view, &play, step),
            View::Army => army_panel(p, &mut ctx, view, step),
            View::Market => market_panel(p, &mut ctx, view, step),
            View::Codex => codex_panel(p, &mut ctx),
            _ => {}
        });
}

fn section(p: &mut ChildSpawnerCommands, fonts: &Fonts, title: &str, sub: &str) {
    p.spawn(Node { column_gap: px(12), align_items: AlignItems::Baseline, margin: UiRect::top(px(6)), ..default() }).with_children(|h| {
        h.spawn(serif(fonts, title, 22.0, GOLD));
        h.spawn(txt(fonts, sub, 13.0, MUTED));
    });
}

fn grid<'a>(p: &'a mut ChildSpawnerCommands) -> EntityCommands<'a> {
    p.spawn(Node { flex_direction: FlexDirection::Row, flex_wrap: FlexWrap::Wrap, column_gap: px(8), row_gap: px(8), ..default() })
}

fn deck_panel(p: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView, play: &Play, step: Option<Step>) {
    let fonts = ctx.fonts;
    let destroying = matches!(step, Some(Step::Cards(CardPick::Destroy(_))));
    section(p, fonts, "Your deck", &format!("{} cards to draw · {} per round", view.me.deck.len(), view.me.income.draw));
    p.spawn(txt(fonts, "Draw order is secret; cards are listed alphabetically. At the end of a round your hand goes to the discard pile and a fresh hand is dealt; the discard pile is reshuffled when the deck runs out.", 13.0, MUTED));
    grid(p).with_children(|g| {
        for id in &view.me.deck {
            spawn_card(g, ctx, CardKind::Action, id, CardLook { scale: 0.62, ..default() }, ());
        }
    });
    section(p, fonts, "Discard pile", &format!("{} cards{}", view.me.discard.len(), if destroying { " — click cards to destroy" } else { "" }));
    grid(p).with_children(|g| {
        for c in &view.me.discard {
            let picked = play.sel.as_ref().is_some_and(|s| s.action.cards.contains(&c.uid));
            let look = CardLook { scale: 0.62, flash: destroying && !picked, selected: picked, ..default() };
            if destroying {
                spawn_card(g, ctx, CardKind::Action, &c.config_id, look, (UiAction::PileCard(c.uid), Hoverable));
            } else {
                spawn_card(g, ctx, CardKind::Action, &c.config_id, look, ());
            }
        }
    });
    if !view.me.reserved.is_empty() {
        section(p, fonts, "Stored off-hand", "kept between rounds, playable any turn");
        grid(p).with_children(|g| {
            for c in &view.me.reserved {
                spawn_card(g, ctx, CardKind::Action, &c.config_id, CardLook { scale: 0.62, ..default() }, (UiAction::HandCard(c.uid), Hoverable));
            }
        });
    }
    if !view.me.destroyed.is_empty() {
        section(p, fonts, "Destroyed", "removed from the game");
        grid(p).with_children(|g| {
            for c in &view.me.destroyed {
                spawn_card(g, ctx, CardKind::Action, &c.config_id, CardLook { scale: 0.5, dim: true, ..default() }, ());
            }
        });
    }
}

fn army_panel(p: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView, step: Option<Step>) {
    let fonts = ctx.fonts;
    let assets = ctx.assets;
    let valid: Vec<u64> = match step {
        Some(Step::Army { on_land }) => valid_armies(view, on_land),
        _ => vec![],
    };
    let mut order: Vec<Side> = vec![Side::Player(view.for_player)];
    order.extend(view.players.iter().filter(|x| x.id != view.for_player).map(|x| Side::Player(x.id)));
    order.push(Side::Neutral);
    for side in order {
        let armies: Vec<_> = view
            .tiles
            .values()
            .filter(|t| t.state != TileState::FaceDown)
            .flat_map(|t| t.armies.iter().filter(|a| a.owner == side).map(move |a| (t, a)))
            .collect();
        let title = match side {
            Side::Player(pid) if pid == view.for_player => "Your armies".to_string(),
            Side::Player(pid) => format!("{}'s armies", view.players[pid].name),
            Side::Neutral => "Neutral forces".to_string(),
        };
        let total_units: usize = armies.iter().map(|(_, a)| a.units.len()).sum();
        section(p, fonts, &title, &format!("{} armies · {} units", armies.len(), total_units));
        grid(p).with_children(|g| {
            for (tile, army) in armies {
                g.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(2), ..default() }).with_children(|c| {
                    c.spawn(txt(fonts, format!("at {}", tile.coord), 11.0, MUTED));
                    let flash = valid.contains(&army.id);
                    army_plate(c, fonts, assets, view, army, PlateOpts { clickable_army: flash, flash, ..default() });
                });
            }
        });
    }
}

fn market_panel(p: &mut ChildSpawnerCommands, ctx: &mut Ctx, view: &GameView, step: Option<Step>) {
    let fonts = ctx.fonts;
    let assets = ctx.assets;
    let filter = match step {
        Some(Step::Market(f)) => Some(f),
        _ => None,
    };
    if filter.is_none() {
        p.spawn(txt(fonts, "The market is shared by everyone. Play a buying card (Trade Caravan, Recruiting Drum, Architect's Plans…) to purchase. If two players buy the same card in one turn, a dice-off decides. Unsold cards are swept away at the end of every round.", 13.0, MUTED));
    }
    for kind in CardKind::ALL {
        let (title, sub) = match kind {
            CardKind::Action => ("Action cards", "go to your discard pile"),
            CardKind::Unit => ("Units", "join one of your armies standing on your land"),
            CardKind::Building => ("Buildings", "built on your land, captured with it"),
        };
        let deck = view.market.decks.get(kind.as_str()).map(|d| d.len()).unwrap_or(0);
        section(p, fonts, title, &format!("{sub} · {deck} left in the deck"));
        grid(p).with_children(|g| {
            for (i, id) in view.market.hand(kind).iter().enumerate() {
                let price = assets.market_price(kind, id).unwrap_or_default();
                let can = filter.is_some_and(|f| f.is_none_or(|k| k == kind)) && affordable(view, &price);
                g.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(4), align_items: AlignItems::Center, ..default() }).with_children(|c| {
                    let look = CardLook { scale: 0.92, flash: can, dim: filter.is_some() && !can, ..default() };
                    spawn_card(c, ctx, kind, id, look, (UiAction::Market(kind, i), Hoverable));
                    c.spawn(Node { column_gap: px(4), align_items: AlignItems::Center, ..default() }).with_children(|r| {
                        r.spawn(txt(fonts, "Price", 12.0, MUTED));
                        cost_row(r, fonts, ctx.icons, &price, 14.0, INK);
                    });
                });
            }
        });
    }
}

fn codex_panel(p: &mut ChildSpawnerCommands, ctx: &mut Ctx) {
    let fonts = ctx.fonts;
    let assets = ctx.assets;
    section(p, fonts, "Wheel Codex", "the three attack wheels, from weakest to deadliest, and who spins them");
    p.spawn(txt(fonts, "Every attack is one spin. ★ = 1 damage, dark field = miss. Melee wheels come first, then ranged. Square chips are melee attacks, round chips are ranged.", 13.0, MUTED));
    let mut dice: Vec<_> = assets.dice.iter().collect();
    dice.sort_by(|a, b| a.1.average().total_cmp(&b.1.average()));
    for (id, d) in dice {
        let color = hex_color(&d.required.color);
        p.spawn((
            Node { column_gap: px(18), align_items: AlignItems::Center, padding: UiRect::all(px(10)), border: UiRect::all(px(1.5)), border_radius: BorderRadius::all(px(12)), ..default() },
            BackgroundColor(PANEL_LIGHT),
            BorderColor::all(color),
        ))
        .with_children(|r| {
            r.spawn((ImageNode::default(), WheelPicture(id.clone()), Node { width: px(130), height: px(130), flex_shrink: 0.0, ..default() }));
            r.spawn(Node { flex_direction: FlexDirection::Column, width: px(240), row_gap: px(4), ..default() }).with_children(|c| {
                c.spawn(bold(fonts, d.required.name.clone(), 19.0, color));
                c.spawn(bold(fonts, format!("{:.1} damage per spin on average", d.average()), 14.0, INK));
                c.spawn(txt(fonts, d.required.description.clone(), 13.0, MUTED));
            });
            let users: Vec<&str> = assets
                .unit_cards
                .values()
                .filter(|u| u.stats.melee_dice.contains_key(id) || u.stats.ranged_dice.contains_key(id))
                .map(|u| u.required.title.as_str())
                .collect();
            r.spawn(Node { flex_direction: FlexDirection::Column, max_width: px(420), ..default() }).with_children(|c| {
                c.spawn(txt(fonts, "Spun by:", 11.0, MUTED));
                c.spawn(txt(fonts, if users.is_empty() { "nobody yet".into() } else { users.join(", ") }, 12.0, INK));
            });
        });
    }
}
