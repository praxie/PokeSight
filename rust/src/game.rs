//! The playable games (`games/<id>.yaml`), listed in `games/index.yaml`, and the ruleset and learnsets each is judged
//! by, as its options change them.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::Deserialize;

use crate::matchup::MovePool;
use crate::ocr::TextColor;
use crate::resources;
use crate::ruleset::{Language, Learnsets, Ruleset};

/// Where a game is listed on the start screen, in this order: official games, ROM hacks, then custom games.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GameCategory {
    /// Main-series games by Game Freak.
    #[default]
    Official,
    /// Fan-made changes of a game's ROM, played in an emulator.
    RomHack,
    /// Fan games that are neither: e.g. Platinum Together, whose rules can be switched on the start screen.
    Custom,
}

impl GameCategory {
    pub fn section_title(self) -> &'static str {
        match self {
            GameCategory::Official => crate::i18n::tr("Games"),
            GameCategory::RomHack => crate::i18n::tr("ROM hacks"),
            GameCategory::Custom => crate::i18n::tr("Custom games"),
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            GameCategory::Official => "",
            GameCategory::RomHack => crate::i18n::tr("ROM hack"),
            GameCategory::Custom => crate::i18n::tr("Custom"),
        }
    }
}

/// Changes to the game's ruleset while an option is on: types first, then added species.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Rules {
    /// Ruleset whose type chart, species types and move data replace the game's (the newer games' types).
    pub types_from: Option<String>,
    /// Ruleset whose species and moves that the game lacks are added (Pokémon of newer games).
    pub species_from: Option<String>,
}

/// A switch of the game that changes its rules, chosen on the start screen (Platinum Together: "MODERN POKéMON").
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct GameOption {
    /// Key in the app settings; lower case letters, digits and "-".
    pub id: String,
    /// The game's own name of the setting.
    pub label: String,
    /// What it changes, shown as a tooltip.
    #[serde(default)]
    pub description: String,
    /// The value until the player sets it.
    #[serde(default)]
    pub enabled_by_default: bool,
    #[serde(default)]
    pub rules: Rules,
}

impl GameOption {
    /// Whether the option is on with these saved values (options not set use their default).
    pub fn is_on(&self, values: &BTreeMap<String, bool>) -> bool {
        values.get(&self.id).copied().unwrap_or(self.enabled_by_default)
    }
}

/// A playable game as described by `games/<id>.yaml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct GameDefinition {
    /// Set by [`load_catalog`] from the file name.
    #[serde(skip)]
    pub id: String,
    pub name: String,
    pub ruleset: String,
    pub languages: Vec<Language>,
    /// Where to download the game's Pokémon sprites, `{name}` = sprite name; `None` if there are none.
    pub sprite_url: Option<String>,
    /// The battle screen shows Pokémon names in capitals (Gen 1-4); OCR text in mixed case is then ignored.
    #[serde(default)]
    pub capital_names: bool,
    /// The game's region if it has regional forms (Sun/Moon: "alola").
    pub region: Option<String>,
    /// The opponent's name floats above it in the 3D scene (Legends: Arceus, Scarlet/Violet, Legends: Z-A).
    #[serde(default)]
    pub floating_names: bool,
    /// Candidate words must start with a capital letter.
    #[serde(default)]
    pub require_capital_start: bool,
    /// Some battle names are yellow instead of white (Platinum Together).
    #[serde(default)]
    pub yellow_names: bool,
    /// Opponents can terastallize into another type (Scarlet/Violet).
    #[serde(default)]
    pub terastal: bool,
    /// The sprite files are hg-engine sprite sheets: only the first frame is kept, with a transparent background.
    #[serde(default)]
    pub sprite_sheets: bool,
    /// Switches of the game that change its rules, shown on the start screen.
    #[serde(default)]
    pub options: Vec<GameOption>,
    /// The Smogon in-game tier list that decides the catch star (`tiers/<id>.yaml`).
    pub tier_list: Option<String>,
    /// Which moves each Pokémon learns in the game (`learnsets/<id>.yaml`); `None` for ROM hacks.
    pub learnsets: Option<String>,
    #[serde(skip)]
    pub category: GameCategory,
}

impl fmt::Display for GameDefinition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

impl GameDefinition {
    /// The text colours of the battle screen's names, for the battle scanner.
    pub fn name_colors(&self) -> Vec<TextColor> {
        if self.yellow_names {
            vec![TextColor::Dark, TextColor::LightOrYellow]
        } else {
            vec![TextColor::Dark, TextColor::Light]
        }
    }

    fn validate(&self) -> Result<(), String> {
        if self.languages.is_empty() {
            return Err("At least one language is required".into());
        }
        let id_pattern = |id: &str| !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        for (i, option) in self.options.iter().enumerate() {
            if !id_pattern(&option.id) {
                return Err(format!("Not a game option id: {}", option.id));
            }
            if self.options[..i].iter().any(|o| o.id == option.id) {
                return Err(format!("Game option ids must be unique: {}", option.id));
            }
        }
        Ok(())
    }

    /// The game's ruleset with these option values (options not set use their default). Takes all enabled options'
    /// changes in a fixed order, whatever the order of the options: types, then added species.
    pub fn load_ruleset(&self, options: &BTreeMap<String, bool>) -> Result<Ruleset, String> {
        self.ruleset_with(options, Ruleset::load)
    }

    pub(crate) fn ruleset_with(
        &self,
        options: &BTreeMap<String, bool>,
        loader: impl Fn(&str) -> Result<Ruleset, String>,
    ) -> Result<Ruleset, String> {
        let enabled: Vec<&Rules> = self.options.iter().filter(|o| o.is_on(options)).map(|o| &o.rules).collect();
        let mut ruleset = loader(&self.ruleset)?;
        for source in sources(&enabled, |r| r.types_from.as_deref()) {
            ruleset = ruleset.with_types_from(&loader(source)?)?;
        }
        for source in sources(&enabled, |r| r.species_from.as_deref()) {
            ruleset = ruleset.with_species_from(&loader(source)?)?;
        }
        Ok(ruleset.with_spanish_names())
    }

    /// Which moves the game's Pokémon learn: its own learnsets, plus those of newer games when an option brings their
    /// Pokémon (each learns what it learns in the newest of those games that has it). `None` for games without learnsets.
    pub fn load_move_pool(&self, options: &BTreeMap<String, bool>, ruleset: &Arc<Ruleset>) -> Result<Option<MovePool>, String> {
        self.move_pool_with(options, ruleset, Learnsets::load)
    }

    pub(crate) fn move_pool_with(
        &self,
        options: &BTreeMap<String, bool>,
        ruleset: &Arc<Ruleset>,
        loader: impl Fn(&str) -> Result<Learnsets, String>,
    ) -> Result<Option<MovePool>, String> {
        let Some(own) = &self.learnsets else { return Ok(None) };
        let mut sources = vec![loader(own)?];
        if self.options.iter().any(|o| o.is_on(options) && o.rules.species_from.is_some()) {
            for newer in NEWER_GAMES {
                sources.push(loader(newer)?);
            }
        }
        Ok(Some(MovePool::new(Arc::clone(ruleset), sources)))
    }
}

/// Learnsets of newer games, newest first, for the Pokémon an option brings from them (Platinum Together's MODERN
/// POKéMON).
pub const NEWER_GAMES: [&str; 6] = [
    "scarlet-violet",
    "sword-shield",
    "legends-arceus",
    "ultra-sun-ultra-moon",
    "omega-ruby-alpha-sapphire",
    "black-2-white-2",
];

fn sources<'a>(enabled: &[&'a Rules], source: impl Fn(&'a Rules) -> Option<&'a str>) -> Vec<&'a str> {
    let mut result: Vec<&str> = Vec::new();
    for rules in enabled {
        if let Some(s) = source(rules)
            && !result.contains(&s) {
                result.push(s);
            }
    }
    result
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Index {
    games: Vec<String>,
    #[serde(default)]
    rom_hacks: Vec<String>,
    #[serde(default)]
    custom: Vec<String>,
}

/// The games listed in `games/index.yaml`: the official games, then the ROM hacks, then custom games.
pub fn load_catalog() -> Result<Vec<GameDefinition>, String> {
    let index: Index = resources::read_yaml("games/index.yaml")?;
    let mut games = Vec::new();
    for (ids, category) in
        [(&index.games, GameCategory::Official), (&index.rom_hacks, GameCategory::RomHack), (&index.custom, GameCategory::Custom)]
    {
        for id in ids {
            let path = format!("games/{id}.yaml");
            let mut game: GameDefinition = resources::read_yaml(&path)?;
            game.validate().map_err(|e| format!("Invalid resource {path}: {e}"))?;
            game.id = id.clone();
            game.category = category;
            // Every official game came out in Spanish; the shared game data lists only the languages the Java
            // version reads. ROM hacks are in English.
            if category == GameCategory::Official && !game.languages.contains(&Language::Es) {
                game.languages.push(Language::Es);
            }
            games.push(game);
        }
    }
    Ok(games)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<GameDefinition> {
        load_catalog().unwrap()
    }

    fn game(id: &str) -> GameDefinition {
        catalog().into_iter().find(|g| g.id == id).unwrap()
    }

    #[test]
    fn lists_official_games_then_rom_hacks_then_custom_games() {
        let games = catalog();
        assert_eq!(games.first().unwrap().id, "red-blue");
        let categories: Vec<GameCategory> = games.iter().map(|g| g.category).collect();
        let first_hack = categories.iter().position(|c| *c == GameCategory::RomHack).unwrap();
        let first_custom = categories.iter().position(|c| *c == GameCategory::Custom).unwrap();
        assert!(categories[..first_hack].iter().all(|c| *c == GameCategory::Official));
        assert!(first_hack < first_custom);
        assert_eq!(games.last().unwrap().id, "platinum-together");
    }

    #[test]
    fn every_game_has_a_loadable_ruleset_and_learnsets() {
        for game in catalog() {
            let ruleset = Arc::new(game.load_ruleset(&BTreeMap::new()).unwrap_or_else(|e| panic!("{}: {e}", game.id)));
            game.load_move_pool(&BTreeMap::new(), &ruleset).unwrap_or_else(|e| panic!("{}: {e}", game.id));
            if let Some(tiers) = &game.tier_list {
                crate::catching::TierList::load(tiers).unwrap_or_else(|e| panic!("{}: {e}", game.id));
            }
        }
    }

    #[test]
    fn modern_pokemon_changes_platinum_together_rules() {
        let together = game("platinum-together");
        let off = together.load_ruleset(&BTreeMap::new()).unwrap();
        assert!(off.find_species(700).is_none());
        let on: BTreeMap<String, bool> = [("modern-pokemon".to_string(), true)].into_iter().collect();
        let modern = Arc::new(together.load_ruleset(&on).unwrap());
        assert!(modern.find_species(700).is_some(), "Sylveon");
        assert!(modern.type_chart.contains(crate::ruleset::PokemonType::Fairy));
        let pool = together.load_move_pool(&on, &modern).unwrap().unwrap();
        assert!(pool.knows(crate::battle::PokemonId::new(700, 0)), "Sylveon learns moves from a newer game");
    }

    #[test]
    fn yellow_names_are_read_in_yellow_too() {
        assert_eq!(game("platinum-together").name_colors(), vec![TextColor::Dark, TextColor::LightOrYellow]);
        assert_eq!(game("platinum").name_colors(), vec![TextColor::Dark, TextColor::Light]);
    }

    #[test]
    fn official_games_are_offered_in_spanish() {
        let games = catalog();
        let platinum = games.iter().find(|g| g.id == "platinum").unwrap();
        assert!(platinum.languages.contains(&Language::Es));
        let unbound = games.iter().find(|g| g.id == "unbound").unwrap();
        assert_eq!(unbound.languages, vec![Language::En]);
    }
}
