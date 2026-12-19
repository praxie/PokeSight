//! The user's settings as readable YAML files in `%APPDATA%\PokeSight` (`~/.pokesight` elsewhere): `settings.yaml`
//! for the app and `games/<game id>.yaml` per game. Files are written atomically; a file that cannot be read is ignored
//! (defaults are used) and only replaced on the next save. Same format as the Java version, so both read each other's
//! files.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::battle::PokemonId;
use crate::capture::CaptureRegion;
use crate::matchup::{Evolution, Member, Team};
use crate::ruleset::Language;

const HEADER: &str = "# PokeSight settings, written by the app. Edit only while PokeSight is closed.\n";

/// Main window position and size; `maximized`: the bounds are then its last normal ones.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub maximized: bool,
}

/// App-wide settings, stored in `settings.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    /// Id of the last selected game.
    pub game: Option<String>,
    pub language: Option<Language>,
    pub window: Option<WindowBounds>,
    /// Ask GitHub on start whether a newer version exists; not set counts as yes.
    pub update_check: Option<bool>,
    /// Values of the games' options by game id and option id; options that are not set use their default.
    pub game_options: BTreeMap<String, BTreeMap<String, bool>>,
    /// The interface language; not set: the system's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface_language: Option<crate::i18n::UiLanguage>,
    /// Download and install newer versions without asking; not set counts as no (the app asks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
    /// What the opponent cards show.
    pub display: DisplaySettings,
}

/// The parts of an opponent card the user wants to see; all on by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DisplaySettings {
    /// "⚠ Kirlia takes 2× from GHOST".
    pub warnings: bool,
    pub best_moves: bool,
    pub switch_ins: bool,
    /// The types that hit it super effectively.
    pub weaknesses: bool,
    /// The types it resists or is immune to.
    pub resistances: bool,
    pub base_stats: bool,
}

impl Default for DisplaySettings {
    fn default() -> DisplaySettings {
        DisplaySettings { warnings: true, best_moves: true, switch_ins: true, weaknesses: true, resistances: true, base_stats: true }
    }
}

impl AppSettings {
    pub fn options(&self, game_id: &str) -> BTreeMap<String, bool> {
        self.game_options.get(game_id).cloned().unwrap_or_default()
    }

    pub fn set_option(&mut self, game_id: &str, option_id: &str, value: bool) {
        self.game_options.entry(game_id.to_string()).or_default().insert(option_id.to_string(), value);
    }

    pub fn checks_for_updates(&self) -> bool {
        self.update_check.unwrap_or(true)
    }

    pub fn installs_updates(&self) -> bool {
        self.auto_update.unwrap_or(false)
    }
}

/// One team slot: `{ pokemon: 390, form: 0, moves: [52, 10], nickname: Blaze }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMember {
    pub pokemon: u32,
    #[serde(default)]
    pub form: u32,
    #[serde(default)]
    pub moves: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
}

/// A species evolving into another, by national dex number: `{ from: 280, to: 281 }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclinedEvolution {
    pub from: u32,
    pub to: u32,
}

/// Settings of one game, stored in `games/<game id>.yaml`. Areas are `None` if not selected.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GameSettings {
    /// The opponent's name box in single battles.
    pub single_area: Option<CaptureRegion>,
    /// Both name boxes in double battles.
    pub double_area: Option<CaptureRegion>,
    pub team: Vec<TeamMember>,
    /// The move selection, read by the team editor.
    pub moves_area: Option<CaptureRegion>,
    /// The player's own name box in single battles, to know the active Pokémon.
    pub own_area: Option<CaptureRegion>,
    /// The Pokémon's name next to its moves, read by the team editor.
    pub name_area: Option<CaptureRegion>,
    /// Both of the player's name boxes in double battles.
    pub own_double_area: Option<CaptureRegion>,
    /// Evolutions the player undid in the team editor after PokeSight applied them: not applied again.
    pub declined_evolutions: Vec<DeclinedEvolution>,
}

impl GameSettings {
    pub fn set_team(&mut self, team: &Team) {
        self.team = team
            .members
            .iter()
            .map(|m| TeamMember {
                pokemon: m.pokemon.species,
                form: m.pokemon.form,
                moves: m.moves.clone(),
                nickname: m.has_nickname().then(|| m.nickname.clone()),
            })
            .collect();
    }

    pub fn to_team(&self) -> Team {
        Team::new(
            self.team
                .iter()
                .map(|m| {
                    Member::with_nickname(PokemonId::new(m.pokemon, m.form), m.moves.clone(), m.nickname.as_deref().unwrap_or(""))
                })
                .collect(),
        )
    }

    pub fn set_declined_evolutions(&mut self, evolutions: &[Evolution]) {
        self.declined_evolutions =
            evolutions.iter().map(|e| DeclinedEvolution { from: e.from_species, to: e.to_species }).collect();
    }

    pub fn declined(&self) -> Vec<Evolution> {
        self.declined_evolutions.iter().map(|e| Evolution { from_species: e.from, to_species: e.to }).collect()
    }
}

/// Where the settings files are.
pub struct SettingsStore {
    directory: PathBuf,
}

impl SettingsStore {
    pub fn new(directory: PathBuf) -> SettingsStore {
        SettingsStore { directory }
    }

    /// `%APPDATA%\PokeSight`, else `~/.pokesight`.
    pub fn open_default() -> SettingsStore {
        let directory = match std::env::var_os("APPDATA") {
            Some(app_data) => PathBuf::from(app_data).join("PokeSight"),
            None => home().join(".pokesight"),
        };
        SettingsStore::new(directory)
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn app(&self) -> AppSettings {
        read(&self.directory.join("settings.yaml"))
    }

    pub fn save_app(&self, settings: &AppSettings) -> Result<(), String> {
        write(&self.directory.join("settings.yaml"), settings)
    }

    pub fn game(&self, game_id: &str) -> GameSettings {
        match self.game_file(game_id) {
            Ok(file) => read(&file),
            Err(e) => {
                log::warn!("{e}");
                GameSettings::default()
            }
        }
    }

    pub fn save_game(&self, game_id: &str, settings: &GameSettings) -> Result<(), String> {
        write(&self.game_file(game_id)?, settings)
    }

    fn game_file(&self, game_id: &str) -> Result<PathBuf, String> {
        let valid = !game_id.is_empty() && game_id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !valid {
            return Err(format!("Not a game id: {game_id}"));
        }
        Ok(self.directory.join("games").join(format!("{game_id}.yaml")))
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// `%LOCALAPPDATA%\PokeSight` (else `~/.pokesight`): learned and downloaded data (letter shapes, sprites), not settings.
pub fn local_data_dir() -> PathBuf {
    match std::env::var_os("LOCALAPPDATA") {
        Some(local) => PathBuf::from(local).join("PokeSight"),
        None => home().join(".pokesight"),
    }
}

fn read<T: DeserializeOwned + Default>(file: &Path) -> T {
    let Ok(text) = std::fs::read_to_string(file) else {
        return T::default();
    };
    if text.trim().lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#')) {
        return T::default();
    }
    match serde_yaml::from_str(&text) {
        Ok(value) => value,
        Err(e) => {
            log::warn!("Ignoring unreadable settings file {}: {e}", file.display());
            T::default()
        }
    }
}

fn write<T: Serialize>(file: &Path, value: &T) -> Result<(), String> {
    let yaml = serde_yaml::to_string(value).map_err(|e| e.to_string())?;
    write_atomically(file, format!("{HEADER}{yaml}").as_bytes())
        .map_err(|e| format!("Cannot save settings to {}: {e}", file.display()))
}

/// Writes to a temporary file next to the target and moves it over the target, so a crash never leaves half a file.
pub fn write_atomically(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(file).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().to_path_buf());
        assert_eq!(store.app(), AppSettings::default());
        let mut app = AppSettings { game: Some("platinum".into()), language: Some(Language::De), ..Default::default() };
        app.set_option("platinum-together", "modern-pokemon", true);
        store.save_app(&app).unwrap();
        assert_eq!(store.app(), app);
        let text = std::fs::read_to_string(dir.path().join("settings.yaml")).unwrap();
        assert!(text.starts_with(HEADER));
        assert!(text.contains("language: DE"), "{text}");

        let mut game = GameSettings { single_area: CaptureRegion::new(1, 2, 300, 100).ok(), ..Default::default() };
        game.set_team(&Team::new(vec![Member::with_nickname(PokemonId::new(445, 0), vec![89, 200], "Chompy")]));
        store.save_game("platinum", &game).unwrap();
        assert_eq!(store.game("platinum"), game);
        assert_eq!(store.game("platinum").to_team().members[0].nickname, "Chompy");
        assert!(store.save_game("../evil", &game).is_err());
    }

    #[test]
    fn files_of_the_java_version_are_read() {
        let yaml = "# PokeSight settings\nsingleArea:\n  x: 10\n  y: 20\n  width: 300\n  height: 120\ndoubleArea: null\n\
                    team:\n- pokemon: 390\n  form: 0\n  moves:\n  - 52\n  - 10\n  nickname: Blaze\nmovesArea: null\n\
                    declinedEvolutions:\n- from: 280\n  to: 281\nsomethingNew: 1\n";
        let game: GameSettings = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(game.single_area, CaptureRegion::new(10, 20, 300, 120).ok());
        assert_eq!(game.team[0].nickname.as_deref(), Some("Blaze"));
        assert_eq!(game.declined()[0], Evolution { from_species: 280, to_species: 281 });
    }

    #[test]
    fn display_settings_default_to_everything_shown() {
        let app: AppSettings = serde_yaml::from_str("game: platinum\ndisplay:\n  baseStats: false\n").unwrap();
        assert!(!app.display.base_stats);
        assert!(app.display.best_moves && app.display.weaknesses);
        assert_eq!(serde_yaml::from_str::<AppSettings>("game: platinum\n").unwrap().display, DisplaySettings::default());
        assert!(!app.installs_updates(), "the app asks before updating unless told otherwise");
    }

    #[test]
    fn unreadable_files_give_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.yaml"), "game: [unclosed").unwrap();
        assert_eq!(SettingsStore::new(dir.path().to_path_buf()).app(), AppSettings::default());
    }
}
