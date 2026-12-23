//! The player's settings (M7; PLAN D10): UI scale and volume, the only two
//! things that persist between sessions, stored as RON in the `directories`
//! config directory of the project whose data directory holds the replays.
//!
//! The file is read once at startup and written on every change (the pause
//! menu, `crate::menu::pause_menu`). A missing or unreadable file, or a
//! value the menu cannot show, gives the defaults and one `warn!`; it never
//! stops the game. Automated runs (`Cli::uses_settings_file`) neither read
//! nor write it, so a player's scale cannot move what a script measures.
//!
//! UI scale goes through Bevy's `UiScale`, which multiplies every
//! `Val::Px` and font size. The HUD is laid out for 1280 x 720 logical px,
//! so a scale over 100 % is held to what the window has room for
//! ([`effective_percent`]): 150 % needs 1920 x 1080. Code that turns window
//! px into UI px, or back, must divide or multiply by `UiScale`
//! ([`ui_scale`]): the drag box and the minimap's drag do.
//!
//! Volume is stored here and applied by the audio work (M7-3).

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use serde::{Deserialize, Serialize};

/// The UI scales the pause menu offers, per cent.
pub const UI_SCALES: [u16; 4] = [75, 100, 125, 150];
/// The volume's step, per cent.
pub const VOLUME_STEP: u16 = 10;
/// The logical window the HUD is laid out for at 100 %.
pub const HUD_FITS_PX: Vec2 = Vec2::new(1280.0, 720.0);

/// What persists between sessions.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// One of [`UI_SCALES`].
    pub ui_scale_percent: u16,
    /// 0 to 100 in steps of [`VOLUME_STEP`].
    pub volume_percent: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ui_scale_percent: 100,
            volume_percent: 80,
        }
    }
}

impl Settings {
    /// Whether the pause menu can show these values.
    fn is_valid(self) -> bool {
        UI_SCALES.contains(&self.ui_scale_percent)
            && self.volume_percent <= 100
            && self.volume_percent.is_multiple_of(VOLUME_STEP)
    }

    /// One step louder, up to 100.
    pub fn louder(&mut self) {
        self.volume_percent = (self.volume_percent + VOLUME_STEP).min(100);
    }

    /// One step quieter, down to 0.
    pub fn quieter(&mut self) {
        self.volume_percent = self.volume_percent.saturating_sub(VOLUME_STEP);
    }

    /// Read `path`.
    ///
    /// # Errors
    ///
    /// The file is missing, is not this RON, or holds a value the menu
    /// cannot show.
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let settings: Self = ron::from_str(&text).map_err(|e| e.to_string())?;
        if settings.is_valid() {
            Ok(settings)
        } else {
            Err(format!("a value is out of range: {settings:?}"))
        }
    }

    /// [`Settings::read`], or the defaults with one warning.
    pub fn load(path: &Path) -> Self {
        Self::read(path).unwrap_or_else(|e| {
            warn!("settings: {}: {e}; using the defaults", path.display());
            Self::default()
        })
    }

    /// Write `path` (and its directory), through a temporary file beside it
    /// so a crash never leaves half a file.
    ///
    /// # Errors
    ///
    /// Any file system error.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("ron.tmp");
        std::fs::write(&tmp, text + "\n").map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}

/// Where the settings live; `None` keeps them in memory only.
#[derive(Resource, Debug, Clone, Default)]
pub struct SettingsFile(pub Option<PathBuf>);

/// `ProjectDirs::from("com", "tonianev", "Eonmark").config_dir()/settings.ron`,
/// or `None` when the platform has no config directory.
pub fn default_settings_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "tonianev", "Eonmark")
        .map(|d| d.config_dir().join("settings.ron"))
}

/// The scale a `window` of logical px gets for the `chosen` one: at most
/// what keeps [`HUD_FITS_PX`] in the window, and never pushed under 100 by
/// a small window.
pub fn effective_percent(chosen: u16, window: Vec2) -> u16 {
    let room = (window / HUD_FITS_PX).min_element() * 100.0;
    chosen.min((room.floor() as u16).max(100))
}

/// The factor between UI px and logical window px (1 without `UiScale`, as
/// in most tests).
pub fn ui_scale(scale: Option<&UiScale>) -> f32 {
    scale.map_or(1.0, |s| s.0)
}

/// Loads the settings, keeps `UiScale` on them and writes them back on a
/// change.
pub struct SettingsPlugin {
    /// The file, or `None` for an automated run.
    pub path: Option<PathBuf>,
}

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        let settings = self.path.as_deref().map(Settings::load).unwrap_or_default();
        app.insert_resource(settings)
            .insert_resource(SettingsFile(self.path.clone()))
            .init_resource::<UiScale>()
            .add_systems(Update, (apply_ui_scale, save_settings));
    }
}

/// `UiScale` follows the setting and the window's size.
fn apply_ui_scale(
    settings: Res<Settings>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut scale: ResMut<UiScale>,
) {
    let window = windows
        .single()
        .map_or(HUD_FITS_PX, |w| Vec2::new(w.width(), w.height()));
    let want = f32::from(effective_percent(settings.ui_scale_percent, window)) / 100.0;
    if scale.0 != want {
        scale.0 = want;
    }
}

fn save_settings(settings: Res<Settings>, file: Res<SettingsFile>) {
    if !settings.is_changed() || settings.is_added() {
        return;
    }
    if let Some(path) = &file.0
        && let Err(e) = settings.save(path)
    {
        warn!("settings: cannot write {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "eonmark-settings-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("config").join("settings.ron")
    }

    fn app(path: &Path) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins).add_plugins(SettingsPlugin {
            path: Some(path.to_path_buf()),
        });
        app.update();
        app
    }

    /// A change is written at once, directory included, and the next
    /// session starts with it.
    #[test]
    fn ui_scale_and_volume_round_trip_through_settings_ron() {
        let path = temp("round-trip");
        let mut first = app(&path);
        assert!(!path.exists(), "nothing is written before a change");
        {
            let mut s = first.world_mut().resource_mut::<Settings>();
            s.ui_scale_percent = 75;
            s.quieter();
        }
        first.update();
        let second = app(&path);
        let want = Settings {
            ui_scale_percent: 75,
            volume_percent: 70,
        };
        assert_eq!(*second.world().resource::<Settings>(), want);
        assert_eq!(second.world().resource::<UiScale>().0, 0.75);
        assert!(!path.with_extension("ron.tmp").exists());
    }

    /// Missing, not RON, or out of range: the defaults, and the file is
    /// left as it was.
    #[test]
    fn an_unreadable_settings_file_gives_the_defaults() {
        let path = temp("unreadable");
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for bad in [
            "not ron",
            "(ui_scale_percent: 5000, volume_percent: 80)",
            "(ui_scale_percent: 100, volume_percent: 101)",
            "(ui_scale_percent: 100, volume_percent: 55)",
            "(ui_scale_percent: -1)",
        ] {
            std::fs::write(&path, bad).unwrap();
            assert!(Settings::read(&path).is_err(), "{bad}");
            let app = app(&path);
            assert_eq!(*app.world().resource::<Settings>(), Settings::default());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
        }
    }

    #[test]
    fn volume_steps_stop_at_0_and_100() {
        let mut s = Settings::default();
        for _ in 0..12 {
            s.louder();
        }
        assert_eq!(s.volume_percent, 100);
        for _ in 0..12 {
            s.quieter();
        }
        assert_eq!(s.volume_percent, 0);
    }

    /// The HUD always has its 1280 x 720: a scale over 100 % waits for a
    /// window with room for it, and a small window never shrinks the UI.
    #[test]
    fn a_large_scale_is_held_to_what_the_window_has_room_for() {
        for (chosen, w, h, want) in [
            (75, 1280.0, 720.0, 75),
            (100, 1280.0, 800.0, 100),
            (150, 1280.0, 800.0, 100),
            (125, 1600.0, 900.0, 125),
            (150, 1600.0, 900.0, 125),
            (150, 1920.0, 1080.0, 150),
            (150, 2560.0, 720.0, 100),
            (100, 800.0, 600.0, 100),
        ] {
            let window = Vec2::new(w, h);
            let got = effective_percent(chosen, window);
            assert_eq!(got, want, "{chosen}% in {window}");
            if got > 100 {
                let room = window / (f32::from(got) / 100.0);
                assert!(room.cmpge(HUD_FITS_PX).all(), "{room}");
            }
        }
    }
}
