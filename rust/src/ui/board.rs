//! What the battle view shows: the scanned opponents with the user's corrections applied, followed by the Pokémon the
//! user added by hand.
//!
//! A correction belongs to a slot and to what was read there, so it stays while the screen keeps showing the misread
//! name and stops applying as soon as a different Pokémon is read in that slot. A Tera type the user picked belongs to
//! a slot and Pokémon the same way.

use std::collections::HashMap;

use crate::battle::{PokemonId, Sighting, State};
use crate::ruleset::PokemonType;

/// One card: `index` is the slot of the scanned opponent, or the position in the added list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub index: usize,
    /// Picked by the user instead of scanned.
    pub added: bool,
    /// OCR text of the slot (empty for added Pokémon).
    pub read_text: String,
    pub pokemon: PokemonId,
    /// The user replaced what the scan recognized.
    pub corrected: bool,
    /// The type it terastallized into.
    pub tera: Option<PokemonType>,
}

#[derive(Debug, Default)]
pub struct BattleBoard {
    sightings: Vec<Sighting>,
    /// Slot → (detected, chosen).
    corrections: HashMap<usize, (PokemonId, PokemonId)>,
    added: Vec<(PokemonId, Option<PokemonType>)>,
    /// Slot → (Pokémon, Tera type).
    scanned_tera: HashMap<usize, (PokemonId, PokemonType)>,
    last_state: Option<State>,
}

impl BattleBoard {
    pub fn update(&mut self, state: State, sightings: &[Sighting]) {
        if state == State::Waiting && self.last_state == Some(State::InBattle) {
            self.corrections.clear(); // the battle is over
            self.added.clear();
            self.scanned_tera.clear();
        }
        self.last_state = Some(state);
        self.sightings = sightings.to_vec();
    }

    pub fn entries(&self) -> Vec<Entry> {
        let mut entries = Vec::new();
        for (i, sighting) in self.sightings.iter().enumerate() {
            let correction = self.corrections.get(&i);
            let corrected = correction.is_some_and(|(detected, _)| *detected == sighting.pokemon);
            let pokemon = if corrected { correction.unwrap().1 } else { sighting.pokemon };
            let tera = self.scanned_tera.get(&i).filter(|(p, _)| *p == pokemon).map(|(_, t)| *t);
            entries.push(Entry { index: i, added: false, read_text: sighting.text.clone(), pokemon, corrected, tera });
        }
        for (i, (pokemon, tera)) in self.added.iter().enumerate() {
            entries.push(Entry { index: i, added: true, read_text: String::new(), pokemon: *pokemon, corrected: false, tera: *tera });
        }
        entries
    }

    pub fn change(&mut self, entry: &Entry, chosen: PokemonId) {
        if entry.added {
            self.added[entry.index] = (chosen, None);
        } else if let Some(sighting) = self.sightings.get(entry.index) {
            self.corrections.insert(entry.index, (sighting.pokemon, chosen));
        }
    }

    pub fn add(&mut self, pokemon: PokemonId) {
        self.added.push((pokemon, None));
    }

    /// `tera`: the Tera type, `None` to undo.
    pub fn terastallize(&mut self, entry: &Entry, tera: Option<PokemonType>) {
        if entry.added {
            self.added[entry.index].1 = tera;
        } else {
            match tera {
                Some(t) => {
                    self.scanned_tera.insert(entry.index, (entry.pokemon, t));
                }
                None => {
                    self.scanned_tera.remove(&entry.index);
                }
            }
        }
    }

    /// Only added Pokémon can be removed.
    pub fn remove(&mut self, entry: &Entry) {
        if entry.added && entry.index < self.added.len() {
            self.added.remove(entry.index);
        }
    }

    pub fn clear(&mut self) {
        self.sightings.clear();
        self.corrections.clear();
        self.added.clear();
        self.scanned_tera.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sighting(id: u32) -> Sighting {
        Sighting::new("text", PokemonId::of(id))
    }

    #[test]
    fn a_correction_applies_while_the_same_pokemon_is_read() {
        let mut board = BattleBoard::default();
        board.update(State::InBattle, &[sighting(94)]);
        let entry = board.entries()[0].clone();
        board.change(&entry, PokemonId::of(93));
        assert_eq!(board.entries()[0].pokemon, PokemonId::of(93));
        assert!(board.entries()[0].corrected);
        board.update(State::InBattle, &[sighting(25)]);
        assert_eq!(board.entries()[0].pokemon, PokemonId::of(25), "another Pokémon read in the slot");
    }

    #[test]
    fn added_pokemon_and_tera_types_are_forgotten_after_the_battle() {
        let mut board = BattleBoard::default();
        board.update(State::InBattle, &[sighting(94)]);
        board.add(PokemonId::of(1));
        let scanned = board.entries()[0].clone();
        board.terastallize(&scanned, Some(PokemonType::Fire));
        assert_eq!(board.entries()[0].tera, Some(PokemonType::Fire));
        assert_eq!(board.entries()[1].pokemon, PokemonId::of(1));
        board.update(State::Waiting, &[]);
        assert!(board.entries().is_empty());
    }

    #[test]
    fn added_pokemon_can_be_removed() {
        let mut board = BattleBoard::default();
        board.add(PokemonId::of(1));
        board.add(PokemonId::of(4));
        let first = board.entries()[0].clone();
        board.remove(&first);
        assert_eq!(board.entries()[0].pokemon, PokemonId::of(4));
    }
}
