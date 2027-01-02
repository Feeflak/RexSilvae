//! Connect screen (server / lobby / name) and the pre-game lobby
//! (faction choice, host settings, start).

use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use rexsilvae_shared::protocol::{ClientMessage, LobbySettings};

use crate::net::Net;
use crate::theme::*;
use crate::{Args, Client, Screen, UiAction};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Server,
    Lobby,
    Name,
}

#[derive(Resource)]
pub struct ConnectForm {
    pub server: String,
    pub lobby: String,
    pub name: String,
    pub focus: Field,
    pub version: u64,
}

pub struct ConnectPlugin;

impl Plugin for ConnectPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, init_form)
            .add_systems(OnEnter(Screen::Connect), |f: Option<ResMut<ConnectForm>>| {
                if let Some(mut f) = f {
                    f.version += 1;
                }
            })
            .add_systems(
                Update,
                (connect_input, connect_actions, build_connect_screen).chain().run_if(in_state(Screen::Connect)),
            )
            .add_systems(Update, (lobby_actions, build_lobby_screen).chain().run_if(in_state(Screen::Lobby)));
    }
}

fn init_form(mut commands: Commands, args: Res<Args>, mut net: ResMut<Net>, mut client: ResMut<Client>) {
    commands.insert_resource(ConnectForm {
        server: args.server.clone(),
        lobby: args.lobby.clone(),
        name: args.name.clone(),
        focus: Field::Name,
        version: 1,
    });
    if args.autoconnect {
        let lobby = if args.lobby.is_empty() { "NEW".to_string() } else { args.lobby.clone() };
        client.status = format!("Connecting to {}…", args.server);
        net.connect(&args.server, &lobby, &args.name);
    }
}

fn connect_input(mut keys: MessageReader<KeyboardInput>, mut form: ResMut<ConnectForm>, mut actions: MessageWriter<UiAction>) {
    for k in keys.read() {
        if k.state != ButtonState::Pressed {
            continue;
        }
        let focus = form.focus;
        match &k.logical_key {
            Key::Backspace => {
                field_mut(&mut form, focus).pop();
            }
            Key::Tab => {
                form.focus = match focus {
                    Field::Server => Field::Lobby,
                    Field::Lobby => Field::Name,
                    Field::Name => Field::Server,
                };
            }
            Key::Enter => {
                let create = form.lobby.trim().is_empty();
                actions.write(UiAction::Connect { create });
            }
            _ => {
                if let Some(text) = &k.text {
                    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                    let f = field_mut(&mut form, focus);
                    if f.chars().count() < 32 {
                        f.push_str(&clean);
                    }
                }
            }
        }
        form.version += 1;
    }
}

fn field_mut(form: &mut ConnectForm, f: Field) -> &mut String {
    match f {
        Field::Server => &mut form.server,
        Field::Lobby => &mut form.lobby,
        Field::Name => &mut form.name,
    }
}

fn connect_actions(
    mut actions: MessageReader<UiAction>,
    mut form: ResMut<ConnectForm>,
    mut net: ResMut<Net>,
    mut client: ResMut<Client>,
) {
    for a in actions.read() {
        match a {
            UiAction::FocusField(f) => {
                form.focus = *f;
                form.version += 1;
            }
            UiAction::Connect { create } => {
                if form.name.trim().is_empty() {
                    client.status = "Please enter a name".into();
                } else {
                    let lobby = if *create { "NEW".to_string() } else { form.lobby.trim().to_uppercase() };
                    client.status = format!("Connecting to {}…", form.server);
                    net.connect(&form.server, &lobby, &form.name);
                }
                form.version += 1;
            }
            _ => {}
        }
    }
}

#[derive(Component)]
struct ConnectRoot;

fn build_connect_screen(
    mut commands: Commands,
    form: Res<ConnectForm>,
    client: Res<Client>,
    fonts: Res<Fonts>,
    roots: Query<Entity, With<ConnectRoot>>,
    mut built: Local<(u64, String)>,
) {
    if built.0 == form.version && built.1 == client.status {
        return;
    }
    *built = (form.version, client.status.clone());
    for e in &roots {
        commands.entity(e).despawn();
    }
    commands
        .spawn((
            ConnectRoot,
            DespawnOnExit(Screen::Connect),
            Node { width: percent(100), height: percent(100), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.04, 0.55)),
        ))
        .with_children(|root| {
            root.spawn((
                Node { width: px(560), ..panel_node() },
                BackgroundColor(PANEL),
                BorderColor::all(LINE),
            ))
            .with_children(|p| {
                p.spawn(serif(&fonts, "Rex Silvae", 54.0, GOLD));
                p.spawn(txt(&fonts, "A forest of crowns. Hold the Heartwood five times to be crowned King of the Forest.", 16.0, MUTED));
                p.spawn(Node { height: px(10), ..default() });
                for (field, label, value, hint) in [
                    (Field::Server, "Server address", &form.server, "e.g. 192.168.1.20:7979"),
                    (Field::Lobby, "Lobby code", &form.lobby, "leave empty to create a new lobby"),
                    (Field::Name, "Your name", &form.name, "how other players see you"),
                ] {
                    let focused = form.focus == field;
                    p.spawn(bold(&fonts, label, 15.0, INK));
                    p.spawn((
                        Node {
                            padding: UiRect::axes(px(14), px(12)),
                            border: UiRect::all(px(2)),
                            border_radius: BorderRadius::all(px(10)),
                            min_height: px(50),
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.05, 0.08, 0.06)),
                        BorderColor::all(if focused { GOLD } else { LINE }),
                        UiAction::FocusField(field),
                        Hoverable,
                    ))
                    .with_children(|f| {
                        let shown = if value.is_empty() && !focused { hint.to_string() } else { format!("{value}{}", if focused { "▏" } else { "" }) };
                        f.spawn(txt(&fonts, shown, 20.0, if value.is_empty() && !focused { MUTED } else { INK }));
                    });
                }
                p.spawn(Node { height: px(8), ..default() });
                p.spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(12), ..default() }).with_children(|row| {
                    button(row, &fonts, "Create new lobby", UiAction::Connect { create: true }, BUTTON, 18.0);
                    button(row, &fonts, "Join lobby", UiAction::Connect { create: false }, Color::srgb(0.3, 0.38, 0.55), 18.0);
                });
                if !client.status.is_empty() {
                    p.spawn(txt(&fonts, client.status.clone(), 15.0, GOLD));
                }
                p.spawn(txt(&fonts, "Tip: the server's LAN page (http://SERVER:7979) lists open lobbies. Tab switches fields, Enter connects.", 13.0, MUTED));
            });
        });
}

fn lobby_actions(
    mut actions: MessageReader<UiAction>,
    mut client: ResMut<Client>,
    mut nets: ResMut<Net>,
    mut next: ResMut<NextState<Screen>>,
) {
    let Some(lobby) = client.lobby.clone() else { return };
    for a in actions.read() {
        let mut settings: LobbySettings = lobby.settings.clone();
        match a {
            UiAction::ChooseFaction(f) => nets.send(ClientMessage::ChooseFaction(f.clone())),
            UiAction::ChooseClass(c) => nets.send(ClientMessage::ChooseClass(c.clone())),
            UiAction::StartGame => nets.send(ClientMessage::StartGame),
            UiAction::Radius(d) => {
                settings.map_radius += d;
                nets.send(ClientMessage::UpdateSettings(settings));
            }
            UiAction::WinPoints(d) => {
                settings.win_points = (settings.win_points as i32 + d).max(1) as u32;
                nets.send(ClientMessage::UpdateSettings(settings));
            }
            UiAction::Disconnect => {
                *nets = Net::default();
                client.lobby = None;
                client.status = "Left the lobby".into();
                crate::show_in_url(None);
                next.set(Screen::Connect);
            }
            _ => {}
        }
    }
}

#[derive(Component)]
struct LobbyRoot;

fn build_lobby_screen(
    mut commands: Commands,
    client: Res<Client>,
    fonts: Res<Fonts>,
    icons: Res<Icons>,
    server: Res<AssetServer>,
    root_dir: Res<AssetsRoot>,
    mut art: ResMut<ArtCache>,
    roots: Query<Entity, With<LobbyRoot>>,
    mut built: Local<u64>,
) {
    if *built == client.version {
        return;
    }
    *built = client.version;
    let (Some(lobby), Some(assets)) = (&client.lobby, &client.assets) else { return };
    for e in &roots {
        commands.entity(e).despawn();
    }
    let me = lobby.you;
    let is_host = me == lobby.host;
    let my_class = lobby.players.get(me).and_then(|p| p.class.clone());
    let my_faction = lobby.players.get(me).and_then(|p| p.faction.clone());
    commands
        .spawn((
            LobbyRoot,
            DespawnOnExit(Screen::Lobby),
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::all(px(24)),
                row_gap: px(16),
                overflow: Overflow::scroll_y(),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.04, 0.6)),
        ))
        .with_children(|root| {
            root.spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(24), align_items: AlignItems::Center, ..default() })
                .with_children(|h| {
                    h.spawn(serif(&fonts, "Lobby", 40.0, GOLD));
                    h.spawn((
                        Node { padding: UiRect::axes(px(16), px(6)), border_radius: BorderRadius::all(px(10)), ..default() },
                        BackgroundColor(Color::srgb(0.05, 0.07, 0.05)),
                    ))
                    .with_children(|c| {
                        c.spawn(bold(&fonts, format!("Code: {}", lobby.code), 30.0, INK));
                    });
                    button(h, &fonts, "Leave", UiAction::Disconnect, BUTTON_DANGER, 15.0);
                });
            // Players
            root.spawn((Node { flex_direction: FlexDirection::Row, column_gap: px(12), flex_wrap: FlexWrap::Wrap, ..default() },))
                .with_children(|row| {
                    for (i, p) in lobby.players.iter().enumerate() {
                        let fac = p.faction.as_ref().and_then(|f| assets.factions.get(f));
                        let color = fac.map(|f| hex_color(&f.required.accent)).unwrap_or(MUTED);
                        row.spawn((
                            Node { padding: UiRect::axes(px(14), px(8)), border: UiRect::all(px(2)), border_radius: BorderRadius::all(px(12)), column_gap: px(8), align_items: AlignItems::Center, ..default() },
                            BackgroundColor(PANEL),
                            BorderColor::all(color),
                        ))
                        .with_children(|c| {
                            let crown = if i == lobby.host { "♛ " } else { "" };
                            let you = if i == me { " (you)" } else { "" };
                            c.spawn(bold(&fonts, format!("{crown}{}{you}", p.name), 18.0, INK));
                            c.spawn(txt(&fonts, fac.map(|f| f.required.title.clone()).unwrap_or_else(|| "choosing…".into()), 15.0, color));
                            if let Some(class) = &p.class {
                                c.spawn(txt(&fonts, assets.hero_title(class).to_string(), 15.0, MUTED));
                            }
                            c.spawn(txt(&fonts, if p.connected { "●" } else { "○" }, 14.0, if p.connected { Color::srgb(0.4, 0.9, 0.4) } else { MUTED }));
                        });
                    }
                });
            root.spawn(bold(&fonts, "Choose your faction", 22.0, INK));
            root.spawn(Node { flex_direction: FlexDirection::Row, column_gap: px(16), flex_wrap: FlexWrap::Wrap, justify_content: JustifyContent::Center, row_gap: px(16), ..default() })
                .with_children(|row| {
                    for (id, f) in &assets.factions {
                        let taken_by = lobby.players.iter().enumerate().find(|(i, p)| *i != me && p.faction.as_deref() == Some(id.as_str()));
                        let mine = my_faction.as_deref() == Some(id.as_str());
                        let accent = hex_color(&f.required.accent);
                        let mut card = row.spawn((
                            Node {
                                width: px(300),
                                flex_direction: FlexDirection::Column,
                                padding: UiRect::all(px(12)),
                                row_gap: px(6),
                                border: UiRect::all(px(if mine { 4 } else { 2 })),
                                border_radius: BorderRadius::all(px(16)),
                                ..default()
                            },
                            BackgroundColor(if mine { PANEL_LIGHT } else { PANEL }),
                            BorderColor::all(if mine { GOLD } else { accent }),
                            UiAction::ChooseFaction(id.clone()),
                            Hoverable,
                        ));
                        if taken_by.is_some() {
                            card.insert(UiAction::None);
                        }
                        card.with_children(|c| {
                            if let Some(img) = art.get(&server, &root_dir, &format!("factions/{id}"), &f.required.ilustration) {
                                c.spawn((ImageNode::new(img), Node { width: percent(100), height: px(84), border_radius: BorderRadius::all(px(10)), ..default() }));
                            }
                            c.spawn(serif(&fonts, f.required.title.clone(), 22.0, accent));
                            c.spawn(txt(&fonts, f.required.description.clone(), 14.0, INK));
                            let palace_title = if f.palace.title.is_empty() { "Palace".to_string() } else { f.palace.title.clone() };
                            c.spawn(bold(&fonts, format!("{palace_title} — every round:"), 13.0, MUTED));
                            cost_row(c, &fonts, &icons, &f.palace.production, 15.0, INK);
                            c.spawn(txt(&fonts, format!("Draw {} cards per round", f.settings.draw_per_round), 13.0, MUTED));
                            if let Some((_, p)) = taken_by {
                                c.spawn(bold(&fonts, format!("Taken by {}", p.name), 14.0, Color::srgb(0.9, 0.5, 0.4)));
                            } else if mine {
                                c.spawn(bold(&fonts, "✔ Your faction", 15.0, GOLD));
                            }
                        });
                    }
                });
            root.spawn(bold(&fonts, "Choose your first hero", 22.0, INK));
            root.spawn(Node { column_gap: px(12), row_gap: px(12), flex_wrap: FlexWrap::Wrap, justify_content: JustifyContent::Center, ..default() }).with_children(|row| {
                for (id, h) in assets.starter_classes() {
                    let mine = my_class.as_ref() == Some(id);
                    row.spawn((
                        Node { width: px(246), flex_direction: FlexDirection::Column, padding: UiRect::all(px(10)), row_gap: px(4), border: UiRect::all(px(if mine { 4 } else { 2 })), border_radius: BorderRadius::all(px(14)), ..default() },
                        BackgroundColor(if mine { PANEL_LIGHT } else { PANEL }),
                        BorderColor::all(if mine { GOLD } else { hex_color(&h.required.accent) }),
                        UiAction::ChooseClass(id.clone()),
                        Hoverable,
                    ))
                    .with_children(|c| {
                        c.spawn(Node { column_gap: px(10), align_items: AlignItems::Center, ..default() }).with_children(|t| {
                            if let Some(img) = art.get(&server, &root_dir, &format!("hero_cards/cards/{id}"), &h.required.ilustration) {
                                t.spawn((ImageNode::new(img), Node { width: px(74), height: px(52), border_radius: BorderRadius::all(px(6)), ..default() }));
                            }
                            t.spawn(Node { flex_direction: FlexDirection::Column, ..default() }).with_children(|t| {
                                t.spawn(serif(&fonts, h.required.title.clone(), 20.0, if mine { GOLD } else { INK }));
                                t.spawn(txt(&fonts, format!("♥{} · initiative {} · regen +{}", h.stats.hp, h.stats.initiative, h.stats.regen), 13.0, MUTED));
                            });
                        });
                        for a in &h.actions {
                            rich_text(c, &fonts, &icons, &crate::cards::action_text(a), 12.0, INK);
                        }
                        let items: Vec<&str> = h.starting_items.iter().map(|i| assets.item_title(i)).collect();
                        c.spawn(txt(&fonts, format!("Carries: {}", items.join(", ")), 12.0, MUTED));
                    });
                }
            });
            // Settings + start
            root.spawn((Node { flex_direction: FlexDirection::Row, column_gap: px(18), align_items: AlignItems::Center, ..panel_node() }, BackgroundColor(PANEL), BorderColor::all(LINE)))
                .with_children(|s| {
                    s.spawn(bold(&fonts, format!("Map radius: {}", lobby.settings.map_radius), 17.0, INK));
                    if is_host {
                        button(s, &fonts, "−", UiAction::Radius(-1), BUTTON, 16.0);
                        button(s, &fonts, "+", UiAction::Radius(1), BUTTON, 16.0);
                    }
                    s.spawn(bold(&fonts, format!("Points to win: {}", lobby.settings.win_points), 17.0, INK));
                    if is_host {
                        button(s, &fonts, "−", UiAction::WinPoints(-1), BUTTON, 16.0);
                        button(s, &fonts, "+", UiAction::WinPoints(1), BUTTON, 16.0);
                    }
                    if is_host {
                        button(s, &fonts, "Start the game", UiAction::StartGame, Color::srgb(0.65, 0.5, 0.15), 20.0);
                    } else {
                        s.spawn(txt(&fonts, "Waiting for the host to start…", 16.0, MUTED));
                    }
                });
            root.spawn(txt(&fonts, "No AI: ruin guards and the Coalition are commanded by a randomly chosen human player in every battle.", 13.0, MUTED));
        });
}
