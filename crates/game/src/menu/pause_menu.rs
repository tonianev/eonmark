//! The pause menu (M7; `docs/design/ui.md`, "Menus"): Esc in a live match
//! opens Resume, UI scale, Volume, Borderless fullscreen and Quit to menu
//! over the frozen world.
//!
//! `speed::GameSpeed` is the one switch: the menu is open exactly while the
//! pause reason is `PauseReason::Menu`, so the sim does not tick, world
//! input is off (`hud::gate_world_input`), and a rebuilt match closes it
//! (`GameSpeed::clear_pause`). [`sync_pause_menu`] spawns and despawns the
//! panel to match. A Space pause under the menu is still there after it.
//!
//! Esc opens the menu only in the normal order mode: in attack-move or
//! placement mode it leaves the mode (`orders::order_mode_keys`), and the
//! next Esc opens the menu. Opening clears the selection, as Esc always
//! did. There is no pause menu over the main menu or the game-over screen;
//! a spectator has one.
//!
//! Quit to menu is the game-over screen's Main Menu: `match_scope` finishes
//! the replay, which verifies to the tick the match was left at.

use bevy::picking::events::{Click, Pointer};
use bevy::picking::pointer::PointerButton;
use bevy::prelude::*;
use bevy::window::{MonitorSelection, PrimaryWindow, WindowMode};
use rules::strings::fill;

use super::AppState;
use super::main_menu::PendingMatch;
use super::widgets::{label, option_row, spawn_button};
use crate::economy_hud::UiStrings;
use crate::hud::{PADDING_PX, WorldInputSet};
use crate::orders::OrderMode;
use crate::outcome::{GAME_OVER_FONT_PX, TITLE_FONT_PX};
use crate::palette;
use crate::placement::PlacementGhost;
use crate::selection::{DragBox, Selection};
use crate::settings::{Settings, UI_SCALES, effective_percent};
use crate::sim_driver::{MatchOver, SimHandle, match_running};
use crate::speed::GameSpeed;

/// Above the HUD and the game-over screen (50), under the main menu (60).
pub const PAUSE_MENU_Z: i32 = 55;

/// The menu's full-window root; it exists only while the menu is open.
#[derive(Component, Debug, Clone, Copy)]
pub struct PauseMenu;

/// The line under the UI scale row: what the window holds the scale to.
#[derive(Component, Debug, Clone, Copy)]
pub struct ScaleNote;

/// The menu's buttons.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseButton {
    /// Close the menu.
    Resume,
    /// Set the UI scale, per cent.
    UiScale(u16),
    /// One volume step down.
    Quieter,
    /// The volume's readout between its two steps; a click does nothing.
    Volume,
    /// One volume step up.
    Louder,
    /// Borderless fullscreen on or off.
    Fullscreen(bool),
    /// Leave the match for the main menu.
    QuitToMenu,
}

/// Esc, the panel and its buttons.
pub struct PauseMenuPlugin;

impl Plugin for PauseMenuPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                pause_menu_keys
                    .run_if(match_running)
                    .run_if(not(resource_exists::<MatchOver>)),
                sync_pause_menu,
            )
                .chain()
                // The order mode is read before `order_mode_keys` leaves it,
                // and world input stops in the frame the menu opens.
                .before(WorldInputSet),
        )
        .add_systems(Update, update_pause_menu.after(sync_pause_menu));
    }
}

/// Esc opens the menu in the normal order mode and closes it again.
pub fn pause_menu_keys(
    keys: Res<ButtonInput<KeyCode>>,
    real: Res<Time<Real>>,
    sim: NonSend<SimHandle>,
    mode: Option<Res<OrderMode>>,
    mut speed: ResMut<GameSpeed>,
) {
    if !keys.just_pressed(KeyCode::Escape) {
        return;
    }
    if speed.menu_open() {
        speed.close_menu(sim.tick());
    } else if mode.is_none_or(|m| *m == OrderMode::Normal) {
        speed.open_menu(sim.tick(), real.elapsed_secs_f64());
    }
}

/// The panel exists exactly while [`GameSpeed::menu_open`]. On opening, the
/// selection, any order mode (`--pause-menu-at-tick` can open over one), a
/// half-drawn drag box and the placement ghost go: world input stops now,
/// and with it the systems that would end them.
#[allow(clippy::too_many_arguments)] // Bevy system: each parameter is one resource or query
pub fn sync_pause_menu(
    speed: Res<GameSpeed>,
    strings: Option<Res<UiStrings>>,
    menus: Query<Entity, With<PauseMenu>>,
    selection: Option<ResMut<Selection>>,
    mode: Option<ResMut<OrderMode>>,
    drag: Option<ResMut<DragBox>>,
    mut ghosts: Query<&mut Visibility, With<PlacementGhost>>,
    mut commands: Commands,
) {
    if !speed.menu_open() {
        for menu in &menus {
            commands.entity(menu).despawn();
        }
        return;
    }
    let (true, Some(strings)) = (menus.is_empty(), strings) else {
        return;
    };
    if let Some(mut selection) = selection {
        selection.clear();
    }
    if let Some(mut mode) = mode {
        *mode = OrderMode::Normal;
    }
    if let Some(mut drag) = drag {
        drag.0 = None;
    }
    for mut visibility in &mut ghosts {
        *visibility = Visibility::Hidden;
    }
    spawn_pause_menu(&mut commands, &strings);
}

/// The panel: a full-window column on the outcome overlay's scrim. The root
/// keeps the `bevy_ui` picking default, so it blocks every click on the
/// world and the HUD under it.
fn spawn_pause_menu(commands: &mut Commands, strings: &UiStrings) {
    let size = GAME_OVER_FONT_PX;
    commands
        .spawn((
            Name::new("Pause menu"),
            PauseMenu,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(PADDING_PX),
                ..default()
            },
            BackgroundColor(palette::GAME_OVER_SCRIM),
            GlobalZIndex(PAUSE_MENU_Z),
        ))
        .with_children(|menu| {
            menu.spawn(label(strings.hud("pause.title"), TITLE_FONT_PX));
            spawn_button(
                menu,
                "Pause menu Resume".into(),
                PauseButton::Resume,
                label(strings.hud("pause.resume"), size),
            )
            .observe(on_pause_click);
            // One left-aligned block, so the rows' label columns line up.
            menu.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(PADDING_PX),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|rows| {
                option_row(
                    rows,
                    strings.hud("pause.ui_scale"),
                    size,
                    UI_SCALES
                        .iter()
                        .map(|p| (PauseButton::UiScale(*p), format!("{p}%")))
                        .collect(),
                    on_pause_click,
                );
                rows.spawn((ScaleNote, label("", size)));
                option_row(
                    rows,
                    strings.hud("pause.volume"),
                    size,
                    vec![
                        (PauseButton::Quieter, "-".into()),
                        (PauseButton::Volume, String::new()),
                        (PauseButton::Louder, "+".into()),
                    ],
                    on_pause_click,
                );
                option_row(
                    rows,
                    strings.hud("pause.fullscreen"),
                    size,
                    vec![
                        (
                            PauseButton::Fullscreen(false),
                            strings.hud("pause.off").into(),
                        ),
                        (
                            PauseButton::Fullscreen(true),
                            strings.hud("pause.on").into(),
                        ),
                    ],
                    on_pause_click,
                );
            });
            spawn_button(
                menu,
                "Pause menu Quit to menu".into(),
                PauseButton::QuitToMenu,
                label(strings.hud("pause.quit_to_menu"), size),
            )
            .observe(on_pause_click);
        });
}

/// A primary click on a pause menu button.
#[allow(clippy::too_many_arguments)] // Bevy observer: each parameter is one resource or query
pub fn on_pause_click(
    click: On<Pointer<Click>>,
    buttons: Query<&PauseButton>,
    sim: NonSend<SimHandle>,
    mut speed: ResMut<GameSpeed>,
    mut settings: ResMut<Settings>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    next: Option<ResMut<NextState<AppState>>>,
    mut commands: Commands,
) {
    if click.event().event.button != PointerButton::Primary {
        return;
    }
    let Ok(button) = buttons.get(click.event().entity) else {
        return;
    };
    match *button {
        PauseButton::Resume => speed.close_menu(sim.tick()),
        PauseButton::UiScale(percent) => settings.ui_scale_percent = percent,
        PauseButton::Quieter => settings.quieter(),
        PauseButton::Volume => {}
        PauseButton::Louder => settings.louder(),
        PauseButton::Fullscreen(on) => {
            if let Ok(mut window) = windows.single_mut() {
                window.mode = if on {
                    // Never exclusive fullscreen (docs/design/ui.md).
                    WindowMode::BorderlessFullscreen(MonitorSelection::Current)
                } else {
                    WindowMode::Windowed
                };
            }
        }
        PauseButton::QuitToMenu => {
            println!("pause-menu: quit to menu tick={}", sim.tick());
            commands.insert_resource(PendingMatch::MainMenu);
            if let Some(mut next) = next {
                next.set(AppState::Menu);
            }
        }
    }
}

/// The chosen options in amber, hover and press colours on the rest, the
/// volume's readout and the scale note.
pub fn update_pause_menu(
    settings: Option<Res<Settings>>,
    strings: Option<Res<UiStrings>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut buttons: Query<(
        &PauseButton,
        &Interaction,
        &mut BackgroundColor,
        Option<&Children>,
    )>,
    mut notes: Query<&mut Text, With<ScaleNote>>,
    mut texts: Query<&mut Text, Without<ScaleNote>>,
) {
    let (Some(settings), Some(strings)) = (settings, strings) else {
        return;
    };
    let window = windows.single().ok();
    let fullscreen = window.is_some_and(|w| w.mode != WindowMode::Windowed);
    for (button, interaction, mut background, children) in &mut buttons {
        let chosen = match *button {
            PauseButton::UiScale(p) => p == settings.ui_scale_percent,
            PauseButton::Fullscreen(on) => on == fullscreen,
            _ => false,
        };
        let want = if chosen {
            palette::HUD_AMBER
        } else if *button == PauseButton::Volume {
            Color::NONE
        } else {
            super::widgets::button_color(*interaction)
        };
        if background.0 != want {
            background.0 = want;
        }
        if *button == PauseButton::Volume {
            for child in children.into_iter().flatten() {
                if let Ok(mut text) = texts.get_mut(*child) {
                    set_text(&mut text, format!("{}%", settings.volume_percent));
                }
            }
        }
    }
    let room = window.map_or(settings.ui_scale_percent, |w| {
        effective_percent(settings.ui_scale_percent, Vec2::new(w.width(), w.height()))
    });
    let note = if room < settings.ui_scale_percent {
        fill(
            strings.hud("pause.ui_scale_limited"),
            &[("count", &room.to_string())],
        )
    } else {
        String::new()
    };
    for mut text in &mut notes {
        set_text(&mut text, note.clone());
    }
}

fn set_text(text: &mut Mut<Text>, want: String) {
    if text.0 != want {
        text.0 = want;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::gate_world_input;
    use crate::match_scope::{MatchScopePlugin, ReplayDirectory};
    use crate::menu::new_game::NewGameSettings;
    use crate::sim_driver::{LocalInput, SimPlugin, new_replay_path};
    use crate::speed::{PauseReason, SpeedPlugin};
    use bevy::camera::NormalizedRenderTarget;
    use bevy::picking::backend::HitData;
    use bevy::picking::pointer::{Location, PointerId};
    use bevy::time::TimeUpdateStrategy;
    use rules::Rules;
    use sim::MatchSetup;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    fn data() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
    }

    fn strings() -> UiStrings {
        UiStrings(rules::strings::Strings::load(data(), "en").unwrap())
    }

    fn dir(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("eonmark-pause-menu-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[derive(Resource, Default)]
    struct WorldInputRuns(u32);

    /// A running match against the Standard bot with the menu, the speed
    /// plugin, the match lifecycle and the world-input gate, and the real
    /// systems that share Esc; each update is 50 ms, one tick.
    fn app(replays: &Path) -> App {
        let rules = Rules::load(data()).unwrap();
        let handle = SimHandle::vs_bot(rules, 7, ai::BOT_STANDARD, "standard");
        let path = new_replay_path(replays, handle.seed());
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<WorldInputRuns>()
            .init_resource::<Selection>()
            .init_resource::<DragBox>()
            .init_resource::<OrderMode>()
            .init_resource::<Settings>()
            .init_resource::<NewGameSettings>()
            .insert_resource(strings())
            .insert_resource(ReplayDirectory(replays.to_path_buf()))
            .add_plugins(SimPlugin::new(handle, Box::new(LocalInput)).recording(Some(path)))
            .insert_state(AppState::Skirmish)
            .add_plugins((SpeedPlugin::default(), MatchScopePlugin, PauseMenuPlugin))
            .add_systems(
                Update,
                (
                    crate::selection::clear_selection_on_escape,
                    crate::orders::order_mode_keys,
                    |mut runs: ResMut<WorldInputRuns>| runs.0 += 1,
                )
                    .chain()
                    .in_set(WorldInputSet),
            );
        gate_world_input(&mut app);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.update();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )));
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(tick(&app), 10);
        app
    }

    fn tick(app: &App) -> u32 {
        app.world().non_send::<SimHandle>().tick()
    }

    fn press(app: &mut App, key: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release_all();
        keys.clear();
    }

    fn paused(app: &App) -> Option<PauseReason> {
        app.world().resource::<GameSpeed>().paused
    }

    fn panels(app: &mut App) -> usize {
        app.world_mut()
            .query_filtered::<(), With<PauseMenu>>()
            .iter(app.world())
            .count()
    }

    fn click(app: &mut App, button: PauseButton) {
        let entity = app
            .world_mut()
            .query::<(Entity, &PauseButton)>()
            .iter(app.world())
            .find(|(_, b)| **b == button)
            .map(|(e, _)| e)
            .expect("the button exists");
        app.world_mut().trigger(Pointer::new(
            PointerId::Mouse,
            Location {
                target: NormalizedRenderTarget::None {
                    width: 1,
                    height: 1,
                },
                position: Vec2::ZERO,
            },
            Click {
                button: PointerButton::Primary,
                hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
                duration: Duration::ZERO,
                count: 1,
            },
            entity,
        ));
        app.update();
    }

    fn select_all(app: &mut App) {
        let ids: Vec<sim::UnitId> = {
            let sim = app.world().non_send::<SimHandle>();
            sim.view().units().map(|u| u.id).collect()
        };
        assert!(!ids.is_empty());
        app.world_mut().resource_mut::<Selection>().set(ids);
    }

    #[test]
    fn esc_opens_the_menu_pauses_the_sim_and_clears_the_selection() {
        let mut app = app(&dir("open"));
        select_all(&mut app);
        press(&mut app, KeyCode::Escape);
        assert_eq!(paused(&app), Some(PauseReason::Menu));
        assert_eq!(panels(&mut app), 1);
        assert!(app.world().resource::<Selection>().is_empty());
        press(&mut app, KeyCode::Escape);
        assert_eq!(paused(&app), None);
        assert_eq!(panels(&mut app), 0, "Esc again closes it");
    }

    /// One Esc leaves attack-move with the selection kept and the match
    /// running; the next one opens the menu.
    #[test]
    fn esc_in_attack_move_only_leaves_the_mode() {
        let mut app = app(&dir("attack-move"));
        select_all(&mut app);
        *app.world_mut().resource_mut::<OrderMode>() = OrderMode::AttackMove;
        press(&mut app, KeyCode::Escape);
        assert_eq!(*app.world().resource::<OrderMode>(), OrderMode::Normal);
        assert_eq!(paused(&app), None);
        assert_eq!(panels(&mut app), 0);
        assert!(!app.world().resource::<Selection>().is_empty());
        press(&mut app, KeyCode::Escape);
        assert_eq!(paused(&app), Some(PauseReason::Menu));
    }

    #[test]
    fn resume_restores_a_space_pause() {
        let mut app = app(&dir("space"));
        press(&mut app, KeyCode::Space);
        assert_eq!(paused(&app), Some(PauseReason::Key));
        press(&mut app, KeyCode::Escape);
        assert_eq!(paused(&app), Some(PauseReason::Menu));
        press(&mut app, KeyCode::Space);
        assert_eq!(paused(&app), Some(PauseReason::Menu), "Space is off");
        click(&mut app, PauseButton::Resume);
        assert_eq!(paused(&app), Some(PauseReason::Key));
        assert_eq!(panels(&mut app), 0);
        let at = tick(&app);
        press(&mut app, KeyCode::Space);
        app.update();
        app.update();
        assert!(tick(&app) > at, "Space resumes the match");
    }

    /// Two seconds of frames step nothing and run no world input; Resume
    /// steps one frame's worth, no burst. `--pause-menu-at-tick` lands on
    /// its tick.
    #[test]
    fn no_tick_while_the_menu_is_open() {
        let mut app = app(&dir("no-tick"));
        app.world_mut().resource_mut::<GameSpeed>().menu_at = Some(15);
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(paused(&app), Some(PauseReason::Menu));
        assert_eq!(panels(&mut app), 1);
        let runs = app.world().resource::<WorldInputRuns>().0;
        for _ in 0..40 {
            app.update();
        }
        assert_eq!(tick(&app), 15);
        assert_eq!(app.world().resource::<WorldInputRuns>().0, runs);
        click(&mut app, PauseButton::Resume);
        app.update();
        assert!((16..=17).contains(&tick(&app)), "{}", tick(&app));
        assert!(app.world().resource::<WorldInputRuns>().0 > runs);
    }

    /// Quit to menu ends the replay at the current tick with no outcome,
    /// and it verifies; the main menu's fresh match is not paused.
    #[test]
    fn quit_to_menu_finishes_a_replay_that_verifies() {
        let replays = dir("quit");
        let mut app = app(&replays);
        press(&mut app, KeyCode::Escape);
        let (at, hash) = {
            let sim = app.world().non_send::<SimHandle>();
            (sim.tick(), sim.hash())
        };
        click(&mut app, PauseButton::QuitToMenu);
        app.update();
        let state = *app.world().resource::<State<AppState>>().get();
        assert_eq!(state, AppState::Menu);
        assert_eq!(tick(&app), 0, "a fresh, unstarted match");
        assert_eq!(paused(&app), None);
        assert_eq!(panels(&mut app), 0);
        assert!(!app.world().contains_resource::<MatchOver>());
        press(&mut app, KeyCode::Escape);
        assert_eq!(paused(&app), None, "no pause menu over the main menu");
        let files: Vec<PathBuf> = std::fs::read_dir(&replays)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");
        let bots = Box::new(|setup: &MatchSetup, rules: &Rules| {
            ai::controller_for(setup, rules).map_err(|e| e.to_string())
        });
        assert_eq!(
            sim::replay::verify_with(&files[0], &data(), bots).unwrap(),
            sim::replay::VerifyOutcome::Ok {
                final_hash: hash,
                ticks: at
            }
        );
    }

    #[test]
    fn no_pause_menu_after_the_outcome() {
        let mut app = app(&dir("outcome"));
        app.insert_resource(MatchOver {
            result: sim::MatchResult {
                outcome: sim::Outcome::Draw,
                reason: sim::OutcomeReason::Surrender,
                tick: 1,
            },
            hash: 0,
            replay: None,
        });
        press(&mut app, KeyCode::Escape);
        assert_eq!(paused(&app), None);
        assert_eq!(panels(&mut app), 0);
    }

    /// The rows change the settings and the window, and show what is
    /// chosen.
    #[test]
    fn the_rows_set_scale_volume_and_borderless_fullscreen() {
        let mut app = app(&dir("rows"));
        press(&mut app, KeyCode::Escape);
        click(&mut app, PauseButton::UiScale(150));
        click(&mut app, PauseButton::Louder);
        click(&mut app, PauseButton::Volume);
        app.update();
        let s = *app.world().resource::<Settings>();
        assert_eq!((s.ui_scale_percent, s.volume_percent), (150, 90));
        let note = app
            .world_mut()
            .query_filtered::<&Text, With<ScaleNote>>()
            .single(app.world())
            .unwrap()
            .0
            .clone();
        assert_eq!(note, "Held to 100% by the window size");
        let shown: Vec<String> = app
            .world_mut()
            .query::<&Text>()
            .iter(app.world())
            .map(|t| t.0.clone())
            .collect();
        assert!(shown.contains(&"90%".to_string()), "{shown:?}");
        let mode = |app: &mut App| {
            app.world_mut()
                .query::<&Window>()
                .single(app.world())
                .unwrap()
                .mode
        };
        click(&mut app, PauseButton::Fullscreen(true));
        assert_eq!(
            mode(&mut app),
            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
        );
        click(&mut app, PauseButton::Fullscreen(false));
        assert_eq!(mode(&mut app), WindowMode::Windowed);
    }

    /// Every text and button is on the window at every scale the window
    /// gets, nothing under 16 px at 100 %, and each label fits its button.
    #[test]
    fn the_pause_menu_fits_1280x720() {
        use crate::ui_test::{layout_app, rect, settle};
        for (window, scale) in [
            (UVec2::new(1280, 720), 0.75),
            (UVec2::new(1280, 720), 1.0),
            (UVec2::new(1600, 900), 1.25),
            (UVec2::new(1920, 1080), 1.5),
        ] {
            let mut app = layout_app(window);
            app.insert_resource(strings())
                .insert_resource(UiScale(scale))
                .add_systems(Startup, |mut commands: Commands, s: Res<UiStrings>| {
                    spawn_pause_menu(&mut commands, &s);
                });
            settle(&mut app);
            settle(&mut app);
            // `rect` is in UI px: the window over the scale.
            let ui = Rect::from_corners(Vec2::ZERO, window.as_vec2() / scale);
            let inside = |outer: Rect, r: Rect| outer.contains(r.min) && outer.contains(r.max);
            let buttons: Vec<(Entity, Vec<Entity>)> = app
                .world_mut()
                .query_filtered::<(Entity, &Children), With<PauseButton>>()
                .iter(app.world())
                .map(|(e, c)| (e, c.iter().collect()))
                .collect();
            assert_eq!(buttons.len(), 11);
            for (button, children) in buttons {
                let outer = rect(&app, button);
                assert!(inside(ui, outer), "{outer:?} off {ui:?}");
                for child in children {
                    let r = rect(&app, child);
                    assert!(inside(outer, r), "a label at {r:?} leaves {outer:?}");
                }
            }
            let texts: Vec<(Entity, String, FontSize)> = app
                .world_mut()
                .query_filtered::<(Entity, &Text, &TextFont), With<ComputedNode>>()
                .iter(app.world())
                .map(|(e, t, f)| (e, t.0.clone(), f.font_size))
                .collect();
            for (e, text, size) in texts {
                let r = rect(&app, e);
                assert!(inside(ui, r), "{text:?} at {r:?} is off {ui:?}");
                let FontSize::Px(px) = size else {
                    panic!("{text:?}: not px");
                };
                assert!(px >= GAME_OVER_FONT_PX, "{text:?} is {px} px");
            }
        }
    }
}
