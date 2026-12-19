//! Which Pokémon of a game are worth catching (the star next to a name), and why.

use crate::i18n::{tr, trf};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

use serde::Deserialize;

use crate::game::GameDefinition;
use crate::resources;
use crate::ruleset::{Language, PokemonType, Ruleset, Species};

/// Pokémon met once or twice per game, which are always worth catching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Group {
    Legendary,
    Mythical,
    UltraBeast,
    Paradox,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Legendary => tr("Legendary Pokémon"),
            Group::Mythical => tr("Mythical Pokémon"),
            Group::UltraBeast => tr("Ultra Beast"),
            Group::Paradox => tr("Paradox Pokémon"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The species it evolves from; `None` for a first stage.
    pub from: Option<u32>,
    pub group: Option<Group>,
}

/// Evolutions and rare groups of all species, by national dex number (`pokedex.yaml`). Species a ROM hack added after
/// `last_dex` are unknown: no evolutions, no group.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Pokedex {
    pub last_dex: u32,
    pub species: BTreeMap<u32, Entry>,
}

impl Pokedex {
    pub fn load() -> Result<Pokedex, String> {
        resources::read_yaml("pokedex.yaml")
    }

    /// The bundled Pokédex, loaded once on first use.
    pub fn shared() -> &'static Pokedex {
        static POKEDEX: OnceLock<Pokedex> = OnceLock::new();
        POKEDEX.get_or_init(|| Pokedex::load().expect("bundled pokedex.yaml"))
    }

    pub fn knows(&self, species: u32) -> bool {
        species >= 1 && species <= self.last_dex
    }

    fn entry(&self, species: u32) -> Entry {
        if self.knows(species) { self.species.get(&species).copied().unwrap_or_default() } else { Entry::default() }
    }

    /// The species it evolves from, or 0 for a first stage or an unknown species.
    pub fn evolves_from(&self, species: u32) -> u32 {
        self.entry(species).from.unwrap_or(0)
    }

    /// Its rare group; `None` for an ordinary or unknown species.
    pub fn group(&self, species: u32) -> Option<Group> {
        self.entry(species).group
    }

    /// Whether `ancestor` is `species` or one of its earlier stages (Abra for Alakazam).
    pub fn is_ancestor_or_equal(&self, ancestor: u32, species: u32) -> bool {
        let mut current = species;
        let mut steps = 0;
        while current != 0 && steps < 16 {
            if current == ancestor {
                return true;
            }
            current = self.evolves_from(current);
            steps += 1;
        }
        false
    }
}

/// One entry of a tier list.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TierEntry {
    pub tier: String,
    pub name: String,
    /// The Pokémon the entry names.
    pub species: u32,
    /// For an entry about one evolution path, the last stage it rates; `None` if it rates the whole line.
    pub up_to: Option<u32>,
    /// The games the entry is for (version exclusives); `None` for all.
    pub games: Option<Vec<String>>,
}

impl TierEntry {
    fn applies_to(&self, game: &str) -> bool {
        self.games.as_ref().is_none_or(|games| games.iter().any(|g| g == game))
    }

    /// Its species with the earlier stages, and the later stages (only up to `up_to` if set).
    fn covers(&self, species: u32, pokedex: &Pokedex) -> bool {
        pokedex.is_ancestor_or_equal(species, self.species)
            || (pokedex.is_ancestor_or_equal(self.species, species)
                && self.up_to.is_none_or(|up_to| pokedex.is_ancestor_or_equal(species, up_to)))
    }
}

/// A Smogon in-game tier list (`tiers/<id>.yaml`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TierList {
    pub name: String,
    pub author: Option<String>,
    pub url: String,
    /// The highest national dex number of the game; newer Pokémon are not rated.
    pub last_dex: u32,
    /// The tiers that earn the catch star, best first.
    pub starred: Vec<String>,
    pub entries: Vec<TierEntry>,
}

impl TierList {
    pub fn load(id: &str) -> Result<TierList, String> {
        let list: TierList = resources::read_yaml(&format!("tiers/{id}.yaml"))?;
        if list.starred.is_empty() {
            return Err(format!("Tier list {id} needs at least one starred tier"));
        }
        Ok(list)
    }
}

/// Which Pokémon of a game are worth catching, and why:
/// 1. legendary and mythical Pokémon, Ultra Beasts and Paradox Pokémon, always;
/// 2. else the starred tiers of the game's Smogon in-game tier list;
/// 3. Pokémon no list rates: the five best final evolutions of each type by base stat total (ties included).
///
/// A star always goes to the earlier stages too: Magikarp gets Gyarados's.
#[derive(Debug, Clone, Default)]
pub struct CatchAdvice {
    reasons: HashMap<u32, String>,
}

pub const TOP_PER_TYPE: usize = 5;

impl CatchAdvice {
    pub fn new(game_id: &str, tier_list: Option<&TierList>, ruleset: &Ruleset, pokedex: &Pokedex, language: Language) -> CatchAdvice {
        let mut advice = CatchAdvice::default();
        advice.add_base_stat_leaders(tier_list, ruleset, pokedex, language);
        if let Some(list) = tier_list {
            advice.add_tier_list(game_id, list, ruleset, pokedex); // a list's verdict beats raw stats
        }
        for &species in ruleset.species.keys() {
            if let Some(group) = pokedex.group(species) {
                advice.reasons.insert(species, group.label().to_string());
            }
        }
        advice
    }

    /// The advice for a game, with its tier list if it has one.
    pub fn for_game(game: &GameDefinition, ruleset: &Ruleset, language: Language) -> CatchAdvice {
        let list = game.tier_list.as_deref().and_then(|id| match TierList::load(id) {
            Ok(list) => Some(list),
            Err(e) => {
                log::warn!("{e}");
                None
            }
        });
        CatchAdvice::new(&game.id, list.as_ref(), ruleset, Pokedex::shared(), language)
    }

    /// Why this species is worth catching; `None` if it is not starred.
    pub fn reason(&self, species: u32) -> Option<&str> {
        self.reasons.get(&species).map(String::as_str)
    }

    fn add_tier_list(&mut self, game_id: &str, list: &TierList, ruleset: &Ruleset, pokedex: &Pokedex) {
        for &species in ruleset.species.keys() {
            if !pokedex.knows(species) {
                continue;
            }
            let found = list.starred.iter().find_map(|tier| {
                list.entries.iter().find(|e| &e.tier == tier && e.applies_to(game_id) && e.covers(species, pokedex))
            });
            if let Some(entry) = found {
                let author = list.author.as_deref().unwrap_or("");
                self.reasons.insert(
                    species,
                    trf(
                        "Smogon in-game tier {tier}: {tier_name}\n{list} ({author})",
                        &[("tier", &entry.tier.to_string()), ("tier_name", &entry.name), ("list", &list.name), ("author", &author)],
                    ),
                );
            }
        }
    }

    fn add_base_stat_leaders(&mut self, list: Option<&TierList>, ruleset: &Ruleset, pokedex: &Pokedex, language: Language) {
        let species = &ruleset.species;
        let total = |id: &u32| -> u32 { species[id].stats().iter().sum() };
        // Final in this game: Golbat in Gen 1, where Crobat does not exist yet.
        let evolving: BTreeSet<u32> = species.keys().map(|&id| pokedex.evolves_from(id)).collect();
        let mut finals: Vec<u32> = species
            .keys()
            .copied()
            .filter(|&id| pokedex.knows(id) && !evolving.contains(&id) && pokedex.group(id).is_none())
            .collect();
        finals.sort_by(|a, b| total(b).cmp(&total(a)).then(a.cmp(b)));
        // Final evolution -> the types it is among the best of, in type chart order.
        let mut leaders: BTreeMap<u32, Vec<PokemonType>> = BTreeMap::new();
        for &t in ruleset.type_chart.types() {
            let of_type: Vec<u32> = finals.iter().copied().filter(|id| species[id].types().contains(&t)).collect();
            if of_type.is_empty() {
                continue;
            }
            let cutoff = total(&of_type[TOP_PER_TYPE.min(of_type.len()) - 1]);
            for id in of_type.into_iter().filter(|id| total(id) >= cutoff) {
                leaders.entry(id).or_default().push(t);
            }
        }
        // Strongest first, so an earlier stage of several leaders (Eevee) names the best of them.
        for id in finals.iter().copied().filter(|id| leaders.contains_key(id)) {
            let leader: &Species = &species[&id];
            let types: Vec<String> = leader
                .types()
                .iter()
                .filter(|t| leaders[&id].contains(t))
                .map(|&t| ruleset.type_chart.name(t, language))
                .collect();
            let reason = trf(
                "Top {count} {types} Pokémon by base stats: {leader} ({total})",
                &[
                    ("count", &TOP_PER_TYPE.to_string()),
                    ("types", &types.join("/")),
                    ("leader", leader.name(language)),
                    ("total", &total(&id).to_string()),
                ],
            );
            let mut stage = id;
            let mut steps = 0;
            while stage != 0 && steps < 16 {
                if list.is_none_or(|l| stage > l.last_dex) {
                    self.reasons.entry(stage).or_insert_with(|| reason.clone());
                }
                stage = pokedex.evolves_from(stage);
                steps += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legendaries_and_starred_tiers_get_the_star() {
        let ruleset = Ruleset::load("gen4").unwrap();
        let list = TierList::load("platinum").unwrap();
        let advice = CatchAdvice::new("platinum", Some(&list), &ruleset, Pokedex::shared(), Language::En);
        assert_eq!(advice.reason(150), Some("Legendary Pokémon"));
        let chimchar = advice.reason(390).unwrap();
        assert!(chimchar.starts_with("Smogon in-game tier High: Chimchar"), "{chimchar}");
        assert!(advice.reason(392).is_some(), "Infernape is covered by Chimchar's entry");
        assert!(advice.reason(10).is_none(), "Caterpie");
    }

    #[test]
    fn without_a_list_the_strongest_of_each_type_and_their_earlier_stages_get_it() {
        let ruleset = Ruleset::load("gen1").unwrap();
        let advice = CatchAdvice::new("red-blue", None, &ruleset, Pokedex::shared(), Language::En);
        let dragonite = advice.reason(149).unwrap();
        assert!(dragonite.contains("Dragonite"), "{dragonite}");
        assert!(advice.reason(147).unwrap().contains("Dragonite"), "Dratini gets Dragonite's star");
    }

    #[test]
    fn ancestry_follows_the_evolution_chain() {
        let pokedex = Pokedex::shared();
        assert!(pokedex.is_ancestor_or_equal(63, 65));
        assert!(pokedex.is_ancestor_or_equal(65, 65));
        assert!(!pokedex.is_ancestor_or_equal(65, 63));
        assert_eq!(pokedex.evolves_from(5000), 0);
    }
}
