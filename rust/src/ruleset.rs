//! Everything needed to judge a matchup in one generation (or ROM hack): types and their effectiveness, species with
//! their forms and base stats, damaging moves, and which moves each Pokémon learns. Loaded from the bundled YAML files
//! in `rulesets/<id>/` and `learnsets/<id>.yaml`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::resources;

/// Game language. Selects the display names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "EN")]
    En,
    #[serde(rename = "DE")]
    De,
    /// Spanish: not in the game data shared with the Java version; added when a game is loaded, see
    /// [`Ruleset::with_spanish_names`].
    #[serde(rename = "ES")]
    Es,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::En, Language::De, Language::Es];

    pub fn display_name(self) -> &'static str {
        match self {
            Language::En => "English",
            Language::De => "Deutsch",
            Language::Es => "Español",
        }
    }

    /// The Tesseract model of the language.
    pub fn ocr_model(self) -> &'static str {
        match self {
            Language::En => "eng",
            Language::De => "deu",
            Language::Es => "spa",
        }
    }
}

/// Spanish names by English name (`data/names-es.yaml`, generated from PokeAPI by
/// `tools/generate-spanish-names.py`). Only names that differ are listed.
#[derive(Debug, Default, Deserialize)]
struct SpanishNames {
    species: BTreeMap<String, String>,
    moves: BTreeMap<String, String>,
    types: BTreeMap<String, String>,
    /// "Alolan" -> "Alola": "Alolan Rattata" is "Rattata de Alola".
    regions: BTreeMap<String, String>,
}

fn spanish_names() -> &'static SpanishNames {
    static NAMES: std::sync::OnceLock<SpanishNames> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        serde_yaml::from_str(include_str!("../data/names-es.yaml")).expect("data/names-es.yaml is valid")
    })
}

impl SpanishNames {
    fn species(&self, english: &str) -> String {
        if let Some(spanish) = self.species.get(english) {
            return spanish.clone();
        }
        for (adjective, region) in &self.regions {
            if let Some(base) = english.strip_prefix(adjective).and_then(|rest| rest.strip_prefix(' ')) {
                return format!("{} de {region}", self.species(base));
            }
        }
        english.to_string()
    }

    fn lookup(map: &BTreeMap<String, String>, english: &str) -> String {
        map.get(english).cloned().unwrap_or_else(|| english.to_string())
    }
}

/// Adds the Spanish name, from the English one, where there is none yet.
fn add_spanish(names: &mut Names, translate: impl Fn(&str) -> String) {
    if names.contains_key(&Language::Es) {
        return;
    }
    if let Some(english) = names.get(&Language::En).cloned() {
        names.insert(Language::Es, translate(&english));
    }
}

/// All types across generations, plus the custom types of ROM hacks (Aether: Pokémon Odyssey). Which ones exist in a
/// game is defined by its [`TypeChart`]. The declaration order is the canonical type chart order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PokemonType {
    Normal,
    Fighting,
    Flying,
    Poison,
    Ground,
    Rock,
    Bug,
    Ghost,
    Steel,
    Fire,
    Water,
    Grass,
    Electric,
    Psychic,
    Ice,
    Dragon,
    Dark,
    Fairy,
    Aether,
}

impl PokemonType {
    pub const ALL: [PokemonType; 19] = [
        PokemonType::Normal,
        PokemonType::Fighting,
        PokemonType::Flying,
        PokemonType::Poison,
        PokemonType::Ground,
        PokemonType::Rock,
        PokemonType::Bug,
        PokemonType::Ghost,
        PokemonType::Steel,
        PokemonType::Fire,
        PokemonType::Water,
        PokemonType::Grass,
        PokemonType::Electric,
        PokemonType::Psychic,
        PokemonType::Ice,
        PokemonType::Dragon,
        PokemonType::Dark,
        PokemonType::Fairy,
        PokemonType::Aether,
    ];

    /// "FIRE", as the data files write it.
    pub fn code(self) -> &'static str {
        match self {
            PokemonType::Normal => "NORMAL",
            PokemonType::Fighting => "FIGHTING",
            PokemonType::Flying => "FLYING",
            PokemonType::Poison => "POISON",
            PokemonType::Ground => "GROUND",
            PokemonType::Rock => "ROCK",
            PokemonType::Bug => "BUG",
            PokemonType::Ghost => "GHOST",
            PokemonType::Steel => "STEEL",
            PokemonType::Fire => "FIRE",
            PokemonType::Water => "WATER",
            PokemonType::Grass => "GRASS",
            PokemonType::Electric => "ELECTRIC",
            PokemonType::Psychic => "PSYCHIC",
            PokemonType::Ice => "ICE",
            PokemonType::Dragon => "DRAGON",
            PokemonType::Dark => "DARK",
            PokemonType::Fairy => "FAIRY",
            PokemonType::Aether => "AETHER",
        }
    }
}

impl fmt::Display for PokemonType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Names by language.
pub type Names = BTreeMap<Language, String>;

fn name_in(names: &Names, language: Language) -> &str {
    names.get(&language).or_else(|| names.values().next()).map(String::as_str).unwrap_or("?")
}

/// Base stats in the order they are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stat {
    Hp = 0,
    Attack = 1,
    Defense = 2,
    SpecialAttack = 3,
    SpecialDefense = 4,
    Speed = 5,
}

/// Generation-specific type effectiveness. Pairs that are not listed deal neutral (1×) damage.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeChart {
    names: BTreeMap<PokemonType, Names>,
    effectiveness: BTreeMap<PokemonType, BTreeMap<PokemonType, f64>>,
    types: Vec<PokemonType>,
}

impl TypeChart {
    pub fn new(
        names: BTreeMap<PokemonType, Names>,
        effectiveness: BTreeMap<PokemonType, BTreeMap<PokemonType, f64>>,
    ) -> Result<TypeChart, String> {
        if names.is_empty() {
            return Err("A type chart needs at least one type".into());
        }
        for (attacker, row) in &effectiveness {
            for t in std::iter::once(attacker).chain(row.keys()) {
                if !names.contains_key(t) {
                    return Err(format!("Type {t} is used in the chart but not declared in 'types'"));
                }
            }
        }
        let types = names.keys().copied().collect();
        Ok(TypeChart { names, effectiveness, types })
    }

    /// The types that exist in this generation, in canonical order.
    pub fn types(&self) -> &[PokemonType] {
        &self.types
    }

    pub fn contains(&self, t: PokemonType) -> bool {
        self.names.contains_key(&t)
    }

    pub fn multiplier(&self, attack: PokemonType, defending: PokemonType) -> f64 {
        self.effectiveness.get(&attack).and_then(|row| row.get(&defending)).copied().unwrap_or(1.0)
    }

    /// Combined multiplier against a single- or dual-typed defender.
    pub fn multiplier_against(&self, attack: PokemonType, defending: &[PokemonType]) -> f64 {
        defending.iter().map(|&d| self.multiplier(attack, d)).product()
    }

    pub fn name(&self, t: PokemonType, language: Language) -> String {
        self.names.get(&t).and_then(|names| names.get(&language)).cloned().unwrap_or_else(|| t.code().to_string())
    }
}

/// A species' form: its name, types, sprite, region and base stats.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub name: Names,
    pub types: Vec<PokemonType>,
    /// Sprite file name; for a base form `None` means the dex number, [`NO_SPRITE`] that there is none.
    pub sprite: Option<String>,
    /// The region of a regional form ("alola", "galar", "hisui", "paldea"); `None` for other forms.
    pub region: Option<String>,
    /// Base stats in the order of [`Stat`]; Gen 1's Special counts as both special stats.
    pub stats: [u32; 6],
}

impl Form {
    pub fn name(&self, language: Language) -> &str {
        name_in(&self.name, language)
    }

    pub fn stat(&self, stat: Stat) -> u32 {
        self.stats[stat as usize]
    }

    pub fn base_stat_total(&self) -> u32 {
        self.stats.iter().sum()
    }
}

/// [`Species::sprite`] of a species without any sprite to download (species a ROM hack made up).
pub const NO_SPRITE: &str = "none";

/// A species in its base form, plus the alternate forms whose types differ (keyed by the game's form index).
#[derive(Debug, Clone, PartialEq)]
pub struct Species {
    pub base: Form,
    pub forms: BTreeMap<u32, Form>,
}

impl Species {
    pub fn name(&self, language: Language) -> &str {
        self.base.name(language)
    }

    pub fn types(&self) -> &[PokemonType] {
        &self.base.types
    }

    pub fn stats(&self) -> &[u32; 6] {
        &self.base.stats
    }

    /// The given form; forms that are not listed are identical to the base form.
    pub fn form(&self, index: u32) -> &Form {
        self.forms.get(&index).unwrap_or(&self.base)
    }

    /// The form games set in this region show (Alolan Rattata in Sun/Moon): the first form of that region, or the base
    /// form (0) if the species has none or the region is `None`.
    pub fn regional_form(&self, region: Option<&str>) -> u32 {
        let Some(region) = region else { return 0 };
        self.forms.iter().find(|(_, form)| form.region.as_deref() == Some(region)).map(|(&index, _)| index).unwrap_or(0)
    }
}

/// Gen 4+ decides per move whether Attack or Special Attack counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Category {
    Physical,
    Special,
}

impl Category {
    pub fn display_name(self) -> &'static str {
        match self {
            Category::Physical => "Physical",
            Category::Special => "Special",
        }
    }
}

/// A damaging move with its type and base power in the ruleset's generation.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub name: Names,
    #[serde(rename = "type")]
    pub move_type: PokemonType,
    pub power: u32,
    pub category: Category,
}

impl Move {
    pub fn name(&self, language: Language) -> &str {
        name_in(&self.name, language)
    }
}

/// Everything needed to judge a matchup in one generation (or ROM hack).
#[derive(Debug, Clone, PartialEq)]
pub struct Ruleset {
    pub id: String,
    pub type_chart: TypeChart,
    pub species: BTreeMap<u32, Species>,
    pub moves: BTreeMap<u32, Move>,
}

impl Ruleset {
    /// Gives every Pokémon, form, move and type its Spanish name, matched by English name. ROM hacks' own (or renamed)
    /// Pokémon and moves have no Spanish name and keep their English one, which is what such a hack shows anyway.
    pub fn with_spanish_names(mut self) -> Ruleset {
        let es = spanish_names();
        for species in self.species.values_mut() {
            add_spanish(&mut species.base.name, |n| es.species(n));
            for form in species.forms.values_mut() {
                add_spanish(&mut form.name, |n| es.species(n));
            }
        }
        for m in self.moves.values_mut() {
            add_spanish(&mut m.name, |n| SpanishNames::lookup(&es.moves, n));
        }
        for names in self.type_chart.names.values_mut() {
            add_spanish(names, |n| SpanishNames::lookup(&es.types, n));
        }
        self
    }

    pub fn find_species(&self, id: u32) -> Option<&Species> {
        self.species.get(&id)
    }

    pub fn find_move(&self, id: u32) -> Option<&Move> {
        self.moves.get(&id)
    }

    /// The form of a Pokémon, if the ruleset has its species.
    pub fn form(&self, species: u32, form: u32) -> Option<&Form> {
        self.find_species(species).map(|s| s.form(form))
    }

    /// Loads `rulesets/<id>/` from the bundled resources.
    pub fn load(id: &str) -> Result<Ruleset, String> {
        let directory = format!("rulesets/{id}/");
        let chart: TypeChartFile = resources::read_yaml(&format!("{directory}type-chart.yaml"))?;
        let pokemon: PokemonFile = resources::read_yaml(&format!("{directory}pokemon.yaml"))?;
        let moves: MovesFile = resources::read_yaml(&format!("{directory}moves.yaml"))?;
        let chart = TypeChart::new(chart.types, chart.effectiveness.unwrap_or_default())?;
        let mut species = BTreeMap::new();
        for (species_id, raw) in pokemon.pokemon {
            let parsed = raw.into_species().map_err(|e| format!("Species {species_id} in ruleset {id}: {e}"))?;
            species.insert(species_id, parsed);
        }
        let ruleset = Ruleset { id: id.to_string(), type_chart: chart, species, moves: moves.moves };
        ruleset.check().map_err(|e| format!("{e} in ruleset {id}"))?;
        Ok(ruleset)
    }

    /// Every type a species, form or move uses must be in the chart.
    pub fn check(&self) -> Result<(), String> {
        for (id, species) in &self.species {
            for form in std::iter::once(&species.base).chain(species.forms.values()) {
                if let Some(t) = form.types.iter().find(|t| !self.type_chart.contains(**t)) {
                    return Err(format!("Species {id} has unknown type {t}"));
                }
            }
        }
        for (id, m) in &self.moves {
            if !self.type_chart.contains(m.move_type) {
                return Err(format!("Move {id} has unknown type {}", m.move_type));
            }
            if m.power == 0 {
                return Err(format!("Move {id} needs a positive power"));
            }
        }
        Ok(())
    }

    /// The newer games' types: the source's type chart, the source's types for every species and form of the base
    /// (Ralts becomes Psychic/Fairy) and the source's data of the base's moves (Knock Off 65). Species the source lacks
    /// keep their types. Species keep their own names, base stats and sprites.
    pub fn with_types_from(&self, source: &Ruleset) -> Result<Ruleset, String> {
        let species = self
            .species
            .iter()
            .map(|(&id, own)| {
                let retyped = match source.find_species(id) {
                    None => own.clone(),
                    Some(newer) => {
                        let mut base = own.base.clone();
                        base.types = newer.base.types.clone();
                        let forms = own
                            .forms
                            .iter()
                            .map(|(&index, form)| {
                                let mut form = form.clone();
                                if let Some(newer_form) = newer.forms.get(&index) {
                                    form.types = newer_form.types.clone();
                                }
                                (index, form)
                            })
                            .collect();
                        Species { base, forms }
                    }
                };
                (id, retyped)
            })
            .collect();
        let moves = self
            .moves
            .iter()
            .map(|(&id, own)| (id, source.find_move(id).cloned().unwrap_or_else(|| own.clone())))
            .collect();
        let merged = Ruleset {
            id: format!("{}+types:{}", self.id, source.id),
            type_chart: source.type_chart.clone(),
            species,
            moves,
        };
        merged.check().map_err(|e| format!("{e}, which the merged type chart lacks"))?;
        Ok(merged)
    }

    /// The source's species and moves that the base lacks (Pokémon of newer games), as the source has them. Types they
    /// bring along (Fairy) are added to the chart with the source's effectiveness; pairs of the base's own types keep the
    /// base's.
    pub fn with_species_from(&self, source: &Ruleset) -> Result<Ruleset, String> {
        let mut species = self.species.clone();
        for (&id, s) in &source.species {
            species.entry(id).or_insert_with(|| s.clone());
        }
        let mut moves = self.moves.clone();
        for (&id, m) in &source.moves {
            moves.entry(id).or_insert_with(|| m.clone());
        }
        let merged = Ruleset {
            id: format!("{}+species:{}", self.id, source.id),
            type_chart: chart_with_missing_types(&self.type_chart, &source.type_chart)?,
            species,
            moves,
        };
        merged.check().map_err(|e| format!("{e}, which the merged type chart lacks"))?;
        Ok(merged)
    }
}

fn chart_with_missing_types(base: &TypeChart, source: &TypeChart) -> Result<TypeChart, String> {
    let missing: BTreeSet<PokemonType> = source.types().iter().copied().filter(|t| !base.contains(*t)).collect();
    if missing.is_empty() {
        return Ok(base.clone());
    }
    let all: BTreeSet<PokemonType> = base.types().iter().copied().chain(missing.iter().copied()).collect();
    let mut names = BTreeMap::new();
    for &t in &all {
        let from = if base.contains(t) { base } else { source };
        names.insert(t, Language::ALL.iter().map(|&l| (l, from.name(t, l))).collect());
    }
    let mut effectiveness: BTreeMap<PokemonType, BTreeMap<PokemonType, f64>> = BTreeMap::new();
    for &attacker in &all {
        for &defender in &all {
            let new_pair = missing.contains(&attacker) || missing.contains(&defender);
            let multiplier = if new_pair { source } else { base }.multiplier(attacker, defender);
            if multiplier != 1.0 {
                effectiveness.entry(attacker).or_default().insert(defender, multiplier);
            }
        }
    }
    TypeChart::new(names, effectiveness)
}

// --- YAML file layouts -------------------------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TypeChartFile {
    types: BTreeMap<PokemonType, Names>,
    effectiveness: Option<BTreeMap<PokemonType, BTreeMap<PokemonType, f64>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PokemonFile {
    pokemon: BTreeMap<u32, RawSpecies>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MovesFile {
    moves: BTreeMap<u32, Move>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpecies {
    name: Names,
    types: Vec<PokemonType>,
    stats: Vec<u32>,
    #[serde(default)]
    forms: BTreeMap<u32, RawForm>,
    sprite: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawForm {
    name: Names,
    types: Vec<PokemonType>,
    stats: Vec<u32>,
    sprite: Option<String>,
    region: Option<String>,
}

impl RawSpecies {
    fn into_species(self) -> Result<Species, String> {
        let base = make_form(self.name, self.types, self.stats, self.sprite, None)?;
        let mut forms = BTreeMap::new();
        for (index, form) in self.forms {
            forms.insert(index, make_form(form.name, form.types, form.stats, form.sprite, form.region)?);
        }
        Ok(Species { base, forms })
    }
}

fn make_form(
    name: Names,
    types: Vec<PokemonType>,
    stats: Vec<u32>,
    sprite: Option<String>,
    region: Option<String>,
) -> Result<Form, String> {
    if types.is_empty() || types.len() > 2 {
        return Err(format!("A Pokémon has one or two types, got {types:?}"));
    }
    let stats: [u32; 6] =
        stats.clone().try_into().map_err(|_| format!("Base stats need 6 positive values, got {stats:?}"))?;
    if stats.contains(&0) {
        return Err(format!("Base stats need 6 positive values, got {stats:?}"));
    }
    Ok(Form { name, types, sprite, region, stats })
}

// --- Learnsets ---------------------------------------------------------------------------------------------------

/// How a move is learned, easiest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Method {
    Level,
    Machine,
    Tutor,
    Reminder,
    Egg,
}

/// One way to learn a move; `level` is the level for [`Method::Level`] (0: when it evolves), 0 for the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Way {
    pub method: Method,
    pub level: u32,
}

/// The damaging moves one Pokémon learns in one game, by how it learns them (see `learnsets/<id>.yaml`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Learnset {
    /// Move id -> level it is learned at; 0 means when the Pokémon evolves (Gen 7 on).
    pub level: BTreeMap<u32, u32>,
    pub machine: Vec<u32>,
    pub tutor: Vec<u32>,
    pub egg: Vec<u32>,
    /// Moves only the move reminder teaches (Scarlet/Violet, Legends: Z-A).
    pub reminder: Vec<u32>,
    /// Form index -> a form's own learnset where it differs (Alolan Raichu); other forms learn these.
    pub forms: BTreeMap<u32, Learnset>,
}

impl Learnset {
    /// This form's learnset: its own one, or the species' (this one).
    pub fn form(&self, form: u32) -> &Learnset {
        self.forms.get(&form).unwrap_or(self)
    }

    /// Every move it learns, with all ways to learn it, easiest first; moves in the order they are first met.
    pub fn ways(&self) -> Vec<(u32, Vec<Way>)> {
        let mut ways: Vec<(u32, Vec<Way>)> = Vec::new();
        let mut add = |move_id: u32, way: Way| match ways.iter_mut().find(|(id, _)| *id == move_id) {
            Some((_, list)) => list.push(way),
            None => ways.push((move_id, vec![way])),
        };
        for (&id, &level) in &self.level {
            add(id, Way { method: Method::Level, level });
        }
        for &id in &self.machine {
            add(id, Way { method: Method::Machine, level: 0 });
        }
        for &id in &self.tutor {
            add(id, Way { method: Method::Tutor, level: 0 });
        }
        for &id in &self.reminder {
            add(id, Way { method: Method::Reminder, level: 0 });
        }
        for &id in &self.egg {
            add(id, Way { method: Method::Egg, level: 0 });
        }
        ways
    }
}

/// Which damaging moves each Pokémon learns in one game, and how.
#[derive(Debug, Clone, PartialEq)]
pub struct Learnsets {
    pub id: String,
    /// Move id -> the machine that teaches it ("TM26", "HM04").
    pub machines: BTreeMap<u32, String>,
    /// National dex number -> learnset; species the game does not have are missing.
    pub pokemon: BTreeMap<u32, Learnset>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LearnsetsFile {
    #[serde(default)]
    machines: BTreeMap<u32, String>,
    pokemon: BTreeMap<u32, Learnset>,
}

impl Learnsets {
    /// Loads `learnsets/<id>.yaml` from the bundled resources.
    pub fn load(id: &str) -> Result<Learnsets, String> {
        let file: LearnsetsFile = resources::read_yaml(&format!("learnsets/{id}.yaml"))?;
        Ok(Learnsets { id: id.to_string(), machines: file.machines, pokemon: file.pokemon })
    }

    /// A form's learnset (its species' one unless the form learns other moves); `None` if the game lacks the species.
    pub fn find(&self, species: u32, form: u32) -> Option<&Learnset> {
        self.pokemon.get(&species).map(|l| l.form(form))
    }

    pub fn machine(&self, move_id: u32) -> Option<&str> {
        self.machines.get(&move_id).map(String::as_str)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn names(en: &str) -> Names {
        [(Language::En, en.to_string()), (Language::De, en.to_string())].into_iter().collect()
    }

    pub fn form(name: &str, types: &[PokemonType], stats: [u32; 6]) -> Form {
        Form { name: names(name), types: types.to_vec(), sprite: None, region: None, stats }
    }

    pub fn species(name: &str, types: &[PokemonType], stats: [u32; 6]) -> Species {
        Species { base: form(name, types, stats), forms: BTreeMap::new() }
    }

    #[test]
    fn every_bundled_ruleset_loads() {
        for id in [
            "gen1", "gen2", "gen3", "gen4", "gen5", "gen6", "gen7", "gen8", "gen9", "lets-go", "heartfelt-gold",
            "odyssey", "rowe", "unbound", "glazed", "emerald-rogue", "lazarus",
        ] {
            let ruleset = Ruleset::load(id).unwrap_or_else(|e| panic!("{e}"));
            assert!(!ruleset.species.is_empty(), "{id} has species");
            assert!(!ruleset.moves.is_empty(), "{id} has moves");
        }
    }

    #[test]
    fn gen4_chart_has_no_fairy_and_ghost_does_nothing_to_normal() {
        let gen4 = Ruleset::load("gen4").unwrap();
        assert!(!gen4.type_chart.contains(PokemonType::Fairy));
        assert_eq!(gen4.type_chart.multiplier(PokemonType::Ghost, PokemonType::Normal), 0.0);
        assert_eq!(gen4.type_chart.multiplier(PokemonType::Ghost, PokemonType::Steel), 0.5);
        let gen9 = Ruleset::load("gen9").unwrap();
        assert_eq!(gen9.type_chart.multiplier(PokemonType::Ghost, PokemonType::Steel), 1.0);
    }

    #[test]
    fn regional_forms_are_found_by_region() {
        let gen7 = Ruleset::load("gen7").unwrap();
        let rattata = gen7.find_species(19).unwrap();
        assert_eq!(rattata.regional_form(Some("alola")), 1);
        assert_eq!(rattata.regional_form(None), 0);
        assert_eq!(rattata.form(1).types, vec![PokemonType::Dark, PokemonType::Normal]);
    }

    #[test]
    fn types_from_a_newer_generation_make_ralts_fairy() {
        let gen4 = Ruleset::load("gen4").unwrap();
        let gen9 = Ruleset::load("gen9").unwrap();
        let merged = gen4.with_types_from(&gen9).unwrap();
        assert_eq!(merged.find_species(280).unwrap().types(), &[PokemonType::Psychic, PokemonType::Fairy]);
        assert_eq!(merged.find_species(280).unwrap().stats(), gen4.find_species(280).unwrap().stats());
        assert!(merged.find_species(700).is_none(), "no new species");
        let more = merged.with_species_from(&gen9).unwrap();
        assert!(more.find_species(700).is_some(), "Sylveon joins");
    }

    #[test]
    fn species_from_a_newer_generation_bring_their_type() {
        let gen4 = Ruleset::load("gen4").unwrap();
        let gen9 = Ruleset::load("gen9").unwrap();
        let merged = gen4.with_species_from(&gen9).unwrap();
        assert!(merged.type_chart.contains(PokemonType::Fairy));
        // Old pairs keep the base's effectiveness, new ones the source's.
        assert_eq!(merged.type_chart.multiplier(PokemonType::Ghost, PokemonType::Steel), 0.5);
        assert_eq!(merged.type_chart.multiplier(PokemonType::Dragon, PokemonType::Fairy), 0.0);
    }

    #[test]
    fn learnsets_list_level_moves_first() {
        let learnsets = Learnsets::load("platinum").unwrap();
        let bulbasaur = learnsets.find(1, 0).unwrap();
        let ways = bulbasaur.ways();
        assert_eq!(ways[0].1[0].method, Method::Level);
        assert_eq!(learnsets.machine(89), Some("TM26"));
    }

    #[test]
    fn spanish_names_come_from_the_english_ones() {
        let ruleset = Ruleset::load("gen7").unwrap().with_spanish_names();
        let rattata = ruleset.find_species(19).unwrap();
        assert_eq!(rattata.name(Language::Es), "Rattata");
        assert_eq!(rattata.form(1).name(Language::Es), "Rattata de Alola");
        assert_eq!(ruleset.find_species(772).unwrap().name(Language::Es), "Código Cero");
        assert_eq!(ruleset.find_move(33).unwrap().name(Language::Es), "Placaje");
        assert_eq!(ruleset.find_move(57).unwrap().name(Language::Es), "Surf");
        assert_eq!(ruleset.type_chart.name(PokemonType::Psychic, Language::Es), "Psíquico");
        assert_eq!(ruleset.type_chart.name(PokemonType::Psychic, Language::De), "Psycho");
    }
}
