//! Matchups by types and base stats: which attack types hurt a defender, which of the team's moves hit it hardest,
//! which team member is the best switch-in, which types the team's moves cover, and which moves a Pokémon can learn.

use crate::i18n::trf;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::sync::Arc;

use crate::battle::PokemonId;
use crate::catching::Pokedex;
use crate::ruleset::{Category, Form, Language, Learnset, Learnsets, Method, Move, PokemonType, Ruleset, Stat, TypeChart, Way};

fn by_score_desc(a: f64, b: f64) -> Ordering {
    b.partial_cmp(&a).unwrap_or(Ordering::Equal)
}

// --- Team --------------------------------------------------------------------------------------------------------

/// One species evolving into another, by national dex number (Ralts 280 into Kirlia 281).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Evolution {
    pub from_species: u32,
    pub to_species: u32,
}

/// A team member: a Pokémon with up to four moves (move ids of the ruleset) and an optional nickname.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub pokemon: PokemonId,
    pub moves: Vec<u32>,
    /// The name the player gave it; empty for none.
    pub nickname: String,
}

impl Member {
    pub fn new(pokemon: PokemonId, moves: Vec<u32>) -> Member {
        Member::with_nickname(pokemon, moves, "")
    }

    pub fn with_nickname(pokemon: PokemonId, mut moves: Vec<u32>, nickname: &str) -> Member {
        moves.truncate(Team::MAX_MOVES);
        Member { pokemon, moves, nickname: nickname.trim().to_string() }
    }

    pub fn has_nickname(&self) -> bool {
        !self.nickname.is_empty()
    }
}

/// The player's team: up to six Pokémon with up to four moves each.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Team {
    pub members: Vec<Member>,
}

impl Team {
    pub const MAX_MEMBERS: usize = 6;
    pub const MAX_MOVES: usize = 4;

    pub fn new(mut members: Vec<Member>) -> Team {
        members.truncate(Team::MAX_MEMBERS);
        Team { members }
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// The national dex numbers of the members, in team order, without repeats.
    pub fn species(&self) -> Vec<u32> {
        let mut species = Vec::new();
        for member in &self.members {
            if !species.contains(&member.pokemon.species) {
                species.push(member.pokemon.species);
            }
        }
        species
    }

    /// The members' nicknames and who has them; members without one are left out.
    pub fn nicknames(&self) -> Vec<(String, PokemonId)> {
        let mut nicknames: Vec<(String, PokemonId)> = Vec::new();
        for member in self.members.iter().filter(|m| m.has_nickname()) {
            if !nicknames.iter().any(|(n, _)| *n == member.nickname) {
                nicknames.push((member.nickname.clone(), member.pokemon));
            }
        }
        nicknames
    }

    /// This team after a member evolved into `evolved` (read in battle): that member becomes `evolved` and keeps its
    /// moves and slot. `None`, so nothing is guessed, if `evolved` is already in the team, not exactly one member is an
    /// earlier stage of it, or the player declined this evolution (also its later stages).
    pub fn with_evolution(&self, evolved: PokemonId, pokedex: &Pokedex, declined: &[Evolution]) -> Option<Team> {
        if self.members.iter().any(|m| m.pokemon.species == evolved.species) {
            return None;
        }
        let earlier: Vec<usize> = (0..self.members.len())
            .filter(|&i| pokedex.is_ancestor_or_equal(self.members[i].pokemon.species, evolved.species))
            .collect();
        let [before] = earlier[..] else { return None };
        let before_species = self.members[before].pokemon.species;
        let is_declined = declined.iter().any(|e| {
            e.from_species == before_species && pokedex.is_ancestor_or_equal(e.to_species, evolved.species)
        });
        if is_declined {
            return None;
        }
        let mut members = self.members.clone();
        members[before].pokemon = evolved;
        Some(Team { members })
    }

    /// The evolutions undone from this team to `edited`: a species left the team and one of its earlier stages joined
    /// it (Kirlia changed back to Ralts: Ralts into Kirlia).
    pub fn undone_evolutions(&self, edited: &Team, pokedex: &Pokedex) -> Vec<Evolution> {
        let before = self.species();
        let after = edited.species();
        let mut undone = Vec::new();
        for &removed in &before {
            if after.contains(&removed) {
                continue;
            }
            for &added in &after {
                if !before.contains(&added) && added != removed && pokedex.is_ancestor_or_equal(added, removed) {
                    undone.push(Evolution { from_species: added, to_species: removed });
                }
            }
        }
        undone
    }
}

// --- Attack style ------------------------------------------------------------------------------------------------

/// Whether a Pokémon hits harder with physical or special moves, by its base Attack and Sp. Atk. Within 10 % both
/// kinds work about as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttackStyle {
    Physical,
    Special,
    Mixed,
}

impl AttackStyle {
    /// In tenths, so 110 vs 100 is exactly the margin.
    const MIXED_MARGIN_TENTHS: u32 = 11;

    pub fn of(form: &Form) -> AttackStyle {
        let attack = form.stat(Stat::Attack);
        let special = form.stat(Stat::SpecialAttack);
        if attack * 10 >= special * Self::MIXED_MARGIN_TENTHS {
            AttackStyle::Physical
        } else if special * 10 >= attack * Self::MIXED_MARGIN_TENTHS {
            AttackStyle::Special
        } else {
            AttackStyle::Mixed
        }
    }

    /// The kinds of move that suit this style: both for mixed attackers.
    pub fn categories(self) -> Vec<Category> {
        match self {
            AttackStyle::Physical => vec![Category::Physical],
            AttackStyle::Special => vec![Category::Special],
            AttackStyle::Mixed => vec![Category::Physical, Category::Special],
        }
    }

    /// "Special: SpA 65 > Atk 40" and what it means.
    pub fn explain(form: &Form) -> String {
        let attack = form.stat(Stat::Attack);
        let special = form.stat(Stat::SpecialAttack);
        let (attack, special) = (attack.to_string(), special.to_string());
        let values = [("attack", attack.as_str()), ("special", special.as_str())];
        match AttackStyle::of(form) {
            AttackStyle::Physical => trf("Physical: Atk {attack} > SpA {special}\nPhysical moves hit harder", &values),
            AttackStyle::Special => trf("Special: SpA {special} > Atk {attack}\nSpecial moves hit harder", &values),
            AttackStyle::Mixed => trf("Mixed: Atk {attack} ≈ SpA {special}\nBoth kinds of moves work", &values),
        }
    }
}

// --- Analysis ----------------------------------------------------------------------------------------------------

/// Attack types grouped by the damage multiplier they deal to a defender, highest first. Neutral (1×) types are left
/// out.
#[derive(Debug, Clone, PartialEq)]
pub struct Matchup {
    pub by_multiplier: Vec<(f64, Vec<PokemonType>)>,
}

impl Matchup {
    pub fn types_with(&self, multiplier: f64) -> &[PokemonType] {
        self.by_multiplier.iter().find(|(m, _)| *m == multiplier).map(|(_, t)| t.as_slice()).unwrap_or(&[])
    }
}

/// One of the team's moves against a defender. `score` = power × effectiveness × STAB × the user's attacking base stat
/// / the defender's defending base stat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveOption {
    pub user: PokemonId,
    pub move_id: u32,
    pub effectiveness: f64,
    pub stab: bool,
    pub score: f64,
}

/// One team member against the opponent: the damage it deals with its best move and the damage it takes from the
/// opponent's attacks of its own types. Base stats only: these rank the team, they are not real damage.
#[derive(Debug, Clone, PartialEq)]
pub struct SwitchIn {
    pub member: PokemonId,
    /// Multiplier per attack type of the opponent, in the order of its types.
    pub taken: Vec<(PokemonType, f64)>,
    pub worst: f64,
    pub best_move: Option<MoveOption>,
    pub damage_taken: f64,
    /// The score of `best_move` / `damage_taken`: deals much, takes little.
    pub rating: f64,
}

impl SwitchIn {
    /// The opponent's types it takes [`SwitchIn::worst`] from, if that is at least [`DANGER`]; empty otherwise.
    pub fn danger_types(&self) -> Vec<PokemonType> {
        if self.worst < DANGER {
            return Vec::new();
        }
        self.taken.iter().filter(|(_, m)| *m == self.worst).map(|(t, _)| *t).collect()
    }
}

/// From this multiplier on, a Pokémon on the field is warned to switch out.
pub const DANGER: f64 = 2.0;
/// From this multiplier on, it is likely knocked out in one hit: the warning stands out more.
pub const ONE_HIT: f64 = 4.0;

/// Everything the UI shows for one opposing Pokémon, with the name resolved for the chosen language.
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyAnalysis {
    pub name: String,
    /// Its types as they are now: the Tera type alone once it terastallized.
    pub types: Vec<PokemonType>,
    pub tera: bool,
    pub matchup: Matchup,
    /// The team's moves against it, strongest first; empty without a team.
    pub best_moves: Vec<MoveOption>,
    /// Every team member against it, best switch-in first; empty without a team.
    pub switch_ins: Vec<SwitchIn>,
    pub stats: [u32; 6],
}

impl EnemyAnalysis {
    pub fn stat(&self, stat: Stat) -> u32 {
        self.stats[stat as usize]
    }

    pub fn base_stat_total(&self) -> u32 {
        self.stats.iter().sum()
    }

    pub fn switch_in(&self, member: PokemonId) -> Option<&SwitchIn> {
        self.switch_ins.iter().find(|s| s.member == member)
    }
}

/// Works out which attack types hurt a defender, which of the team's moves hit it hardest and which team member is the
/// best switch-in against it. By types and base stats: abilities, items, levels and stat changes are not known.
pub struct MatchupCalculator {
    ruleset: Arc<Ruleset>,
}

const STAB: f64 = 1.5;
/// Multiplier an immune switch-in counts with: still the best defensively, without dividing by zero.
const MIN_TAKEN: f64 = 0.25;

impl MatchupCalculator {
    pub fn new(ruleset: Arc<Ruleset>) -> MatchupCalculator {
        MatchupCalculator { ruleset }
    }

    pub fn ruleset(&self) -> &Arc<Ruleset> {
        &self.ruleset
    }

    /// `tera`: the Tera type it terastallized into (it then has that type alone, but still attacks with its own types
    /// too). `None` if the species is not part of the ruleset.
    pub fn analyze(&self, id: PokemonId, language: Language, team: &Team, tera: Option<PokemonType>) -> Option<EnemyAnalysis> {
        let form = self.ruleset.form(id.species, id.form)?;
        let types = match tera {
            Some(t) => vec![t],
            None => form.types.clone(),
        };
        let mut threats = form.types.clone();
        if let Some(t) = tera
            && !threats.contains(&t) {
                threats.push(t);
            }
        let moves = self.rank_moves(team, form, &types);
        let switch_ins = self.switch_ins(team, form, &threats, &moves);
        Some(EnemyAnalysis {
            name: form.name(language).to_string(),
            matchup: self.defensive_matchup(&types),
            types,
            tera: tera.is_some(),
            best_moves: moves,
            switch_ins,
            stats: form.stats,
        })
    }

    /// Attack types grouped by the multiplier they deal to these defending types (1× left out).
    pub fn defensive_matchup(&self, defender: &[PokemonType]) -> Matchup {
        let chart = &self.ruleset.type_chart;
        let mut groups: Vec<(f64, Vec<PokemonType>)> = Vec::new();
        for &attack in chart.types() {
            let multiplier = chart.multiplier_against(attack, defender);
            if multiplier != 1.0 {
                match groups.iter_mut().find(|(m, _)| *m == multiplier) {
                    Some((_, types)) => types.push(attack),
                    None => groups.push((multiplier, vec![attack])),
                }
            }
        }
        groups.sort_by(|a, b| by_score_desc(a.0, b.0));
        Matchup { by_multiplier: groups }
    }

    /// The team's moves against a defender, strongest first. Unknown Pokémon or moves are skipped.
    pub fn rank_moves(&self, team: &Team, defender: &Form, defender_types: &[PokemonType]) -> Vec<MoveOption> {
        let chart = &self.ruleset.type_chart;
        let mut options = Vec::new();
        for member in &team.members {
            let Some(user) = self.ruleset.form(member.pokemon.species, member.pokemon.form) else { continue };
            for &move_id in &member.moves {
                let Some(m) = self.ruleset.find_move(move_id) else { continue };
                let effectiveness = chart.multiplier_against(m.move_type, defender_types);
                let stab = user.types.contains(&m.move_type);
                let physical = m.category == Category::Physical;
                let ratio = user.stat(if physical { Stat::Attack } else { Stat::SpecialAttack }) as f64
                    / defender.stat(if physical { Stat::Defense } else { Stat::SpecialDefense }) as f64;
                let score = m.power as f64 * effectiveness * if stab { STAB } else { 1.0 } * ratio;
                options.push(MoveOption { user: member.pokemon, move_id, effectiveness, stab, score });
            }
        }
        options.sort_by(|a, b| by_score_desc(a.score, b.score));
        options
    }

    /// Every team member against an attacker, best switch-in first: the most damage dealt for the damage taken; on a
    /// tie (no moves entered) the one that takes the least.
    pub fn switch_ins(&self, team: &Team, attacker: &Form, attack_types: &[PokemonType], moves: &[MoveOption]) -> Vec<SwitchIn> {
        let chart = &self.ruleset.type_chart;
        let mut result = Vec::new();
        for member in &team.members {
            let Some(form) = self.ruleset.form(member.pokemon.species, member.pokemon.form) else { continue };
            let taken: Vec<(PokemonType, f64)> =
                attack_types.iter().map(|&t| (t, chart.multiplier_against(t, &form.types))).collect();
            let worst = taken.iter().map(|(_, m)| *m).fold(f64::NEG_INFINITY, f64::max);
            let worst = if taken.is_empty() { 1.0 } else { worst };
            let best_move = moves.iter().find(|o| o.user == member.pokemon && o.score > 0.0).copied();
            let ratio = f64::max(
                attacker.stat(Stat::Attack) as f64 / form.stat(Stat::Defense) as f64,
                attacker.stat(Stat::SpecialAttack) as f64 / form.stat(Stat::SpecialDefense) as f64,
            );
            let damage_taken = worst.max(MIN_TAKEN) * ratio;
            let rating = best_move.map(|m| m.score).unwrap_or(0.0) / damage_taken;
            result.push(SwitchIn { member: member.pokemon, taken, worst, best_move, damage_taken, rating });
        }
        result.sort_by(|a, b| {
            by_score_desc(a.rating, b.rating).then(a.damage_taken.partial_cmp(&b.damage_taken).unwrap_or(Ordering::Equal))
        });
        result
    }
}

// --- Move pool ---------------------------------------------------------------------------------------------------

/// A move a Pokémon can learn.
#[derive(Debug, Clone, PartialEq)]
pub struct Learnable {
    pub pokemon: PokemonId,
    pub move_id: u32,
    pub learned_move: Move,
    /// How, easiest first (level-up, machine, tutor, reminder, egg).
    pub ways: Vec<Way>,
    /// The learnsets it comes from: the game's own, or a newer game's for a Pokémon the game lacks.
    pub source: String,
}

impl Learnable {
    /// Only by breeding: a Pokémon already in the team cannot learn it (in most games).
    pub fn egg_only(&self) -> bool {
        self.ways.iter().all(|w| w.method == Method::Egg)
    }

    fn first_method(&self) -> Method {
        self.ways.first().map(|w| w.method).unwrap_or(Method::Egg)
    }
}

/// The damaging moves Pokémon can learn in the game: its learnsets joined with the ruleset's moves. A game that takes
/// Pokémon from newer games has no learnsets of its own for them: those come from the newer games' learnsets.
pub struct MovePool {
    ruleset: Arc<Ruleset>,
    sources: Vec<Learnsets>,
}

impl MovePool {
    /// `sources`: the game's learnsets first, then those of newer games for Pokémon it lacks; at least one.
    pub fn new(ruleset: Arc<Ruleset>, sources: Vec<Learnsets>) -> MovePool {
        assert!(!sources.is_empty(), "At least the game's learnsets are needed");
        MovePool { ruleset, sources }
    }

    /// The game's own learnsets' id.
    pub fn game_learnsets(&self) -> &str {
        &self.sources[0].id
    }

    /// The game's machine that teaches the move ("TM26"); `None` if no machine of the game teaches it.
    pub fn machine(&self, move_id: u32) -> Option<&str> {
        self.sources[0].machine(move_id)
    }

    /// Whether some learnsets have this Pokémon.
    pub fn knows(&self, pokemon: PokemonId) -> bool {
        self.learnset(pokemon).is_some()
    }

    fn learnset(&self, pokemon: PokemonId) -> Option<(&Learnsets, &Learnset)> {
        self.sources.iter().find_map(|s| s.find(pokemon.species, pokemon.form).map(|l| (s, l)))
    }

    /// Its damaging moves, strongest first; empty if no learnsets have it.
    pub fn of(&self, pokemon: PokemonId) -> Vec<Learnable> {
        let mut moves = Vec::new();
        if let Some((source, learnset)) = self.learnset(pokemon) {
            for (move_id, ways) in learnset.ways() {
                if let Some(m) = self.ruleset.find_move(move_id) {
                    moves.push(Learnable { pokemon, move_id, learned_move: m.clone(), ways, source: source.id.clone() });
                }
            }
        }
        moves.sort_by(|a, b| b.learned_move.power.cmp(&a.learned_move.power).then(a.first_method().cmp(&b.first_method())));
        moves
    }

    /// Every Pokémon and form of the ruleset with its moves, in dex order: the whole game's list.
    pub fn all(&self) -> Vec<Learnable> {
        let mut all = Vec::new();
        for (&species_id, species) in &self.ruleset.species {
            all.extend(self.of(PokemonId::new(species_id, 0)));
            // Forms only where they learn other moves than the species (Alolan Raichu), so no move is listed twice.
            for &form in species.forms.keys() {
                let own = self.sources.iter().any(|s| s.pokemon.get(&species_id).is_some_and(|l| l.forms.contains_key(&form)));
                if own {
                    all.extend(self.of(PokemonId::new(species_id, form)));
                }
            }
        }
        all
    }

    /// The move of this type that would hit hardest for this Pokémon: power × the attacking stat it uses, easier to
    /// learn first on a tie. Egg moves are left out: a Pokémon already caught cannot learn them.
    pub fn best(&self, pokemon: PokemonId, t: PokemonType) -> Option<Learnable> {
        let form = self.ruleset.form(pokemon.species, pokemon.form);
        let strength = |l: &Learnable| {
            let stat = form
                .map(|f| f.stat(if l.learned_move.category == Category::Physical { Stat::Attack } else { Stat::SpecialAttack }))
                .unwrap_or(1);
            l.learned_move.power * stat
        };
        let mut best: Option<Learnable> = None;
        for learnable in self.of(pokemon).into_iter().filter(|l| l.learned_move.move_type == t && !l.egg_only()) {
            let better = match &best {
                None => true,
                Some(current) => {
                    let (a, b) = (strength(&learnable), strength(current));
                    // On a full tie the first one stays.
                    a > b || (a == b && learnable.first_method() < current.first_method())
                }
            };
            if better {
                best = Some(learnable);
            }
        }
        best
    }
}

// --- Team coverage -----------------------------------------------------------------------------------------------

/// A team member with a free move slot; `learn` is the move of the suggested type it would learn.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub member: PokemonId,
    pub learn: Option<Learnable>,
}

/// A team member's move that could be replaced; `lost` are the types the team would no longer hit super effectively.
#[derive(Debug, Clone, PartialEq)]
pub struct Replacement {
    pub member: PokemonId,
    pub move_id: u32,
    pub lost: Vec<PokemonType>,
    pub learn: Option<Learnable>,
}

/// A move type the team lacks, the uncovered types it hits super effectively and where such a move could go.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub move_type: PokemonType,
    pub hits: Vec<PokemonType>,
    /// Team members with fewer than four moves: room for it at no cost.
    pub empty_slots: Vec<Slot>,
    /// The team's moves that could make way for it: those whose loss costs no covered type; if there are none, those
    /// that cost the fewest. Moves without STAB and with less power first.
    pub replacements: Vec<Replacement>,
}

impl Suggestion {
    /// Whether some team member could take such a move.
    pub fn placeable(&self) -> bool {
        !self.empty_slots.is_empty() || !self.replacements.is_empty()
    }
}

/// Which types the team's damaging moves cover, all in type chart order.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamCoverage {
    pub move_types: Vec<PokemonType>,
    pub missing: Vec<PokemonType>,
    /// The types none of its moves hits super effectively.
    pub unhit: Vec<PokemonType>,
    pub suggestions: Vec<Suggestion>,
    pub learnsets_known: bool,
}

struct TeamMove<'a> {
    member: PokemonId,
    move_id: u32,
    learned: &'a Move,
    stab: bool,
}

impl TeamCoverage {
    /// Moves the ruleset does not know are left out. With the game's learnsets, a suggested move only goes to members
    /// that learn a move of its type; members the learnsets lack count as able to.
    pub fn of(team: &Team, ruleset: &Ruleset, pool: Option<&MovePool>) -> TeamCoverage {
        let chart = &ruleset.type_chart;
        let mut moves = Vec::new();
        for member in &team.members {
            for &move_id in &member.moves {
                if let Some(m) = ruleset.find_move(move_id) {
                    let stab = ruleset.form(member.pokemon.species, member.pokemon.form).is_some_and(|f| f.types.contains(&m.move_type));
                    moves.push(TeamMove { member: member.pokemon, move_id, learned: m, stab });
                }
            }
        }
        let present: BTreeSet<PokemonType> = moves.iter().map(|m| m.learned.move_type).collect();
        let types = chart.types();
        let unhit: Vec<PokemonType> = types.iter().copied().filter(|&d| !hit_by_some(present.iter().copied(), d, chart)).collect();
        let covered: Vec<PokemonType> = types.iter().copied().filter(|d| !unhit.contains(d)).collect();
        let missing: Vec<PokemonType> = types.iter().copied().filter(|t| !present.contains(t)).collect();
        let with_free_slot: Vec<PokemonId> =
            team.members.iter().filter(|m| m.moves.len() < Team::MAX_MOVES).map(|m| m.pokemon).collect();
        let mut suggestions: Vec<Suggestion> = missing
            .iter()
            .map(|&added| suggestion(added, &unhit, &covered, &moves, &with_free_slot, chart, pool))
            .filter(|s| !s.hits.is_empty())
            .collect();
        suggestions.sort_by(|a, b| b.placeable().cmp(&a.placeable()).then(b.hits.len().cmp(&a.hits.len())));
        TeamCoverage {
            move_types: types.iter().copied().filter(|t| present.contains(t)).collect(),
            missing,
            unhit,
            suggestions,
            learnsets_known: pool.is_some(),
        }
    }
}

fn suggestion(
    added: PokemonType,
    unhit: &[PokemonType],
    covered: &[PokemonType],
    moves: &[TeamMove],
    with_free_slot: &[PokemonId],
    chart: &TypeChart,
    pool: Option<&MovePool>,
) -> Suggestion {
    let empty_slots = with_free_slot
        .iter()
        .filter(|&&m| can_learn(pool, m, added))
        .map(|&m| Slot { member: m, learn: pool.and_then(|p| p.best(m, added)) })
        .collect();
    let replaceable: Vec<usize> = (0..moves.len()).filter(|&i| can_learn(pool, moves[i].member, added)).collect();
    let mut candidates: Vec<(usize, Vec<PokemonType>)> = replaceable
        .into_iter()
        .map(|removed| {
            let mut remaining = BTreeSet::from([added]);
            remaining.extend(moves.iter().enumerate().filter(|(i, _)| *i != removed).map(|(_, m)| m.learned.move_type));
            let lost = covered.iter().copied().filter(|&d| !hit_by_some(remaining.iter().copied(), d, chart)).collect();
            (removed, lost)
        })
        .collect();
    let fewest = candidates.iter().map(|(_, lost)| lost.len()).min().unwrap_or(0);
    candidates.retain(|(_, lost)| lost.len() == fewest);
    candidates.sort_by(|a, b| {
        let (ma, mb) = (&moves[a.0], &moves[b.0]);
        ma.stab.cmp(&mb.stab).then(ma.learned.power.cmp(&mb.learned.power))
    });
    let replacements = candidates
        .into_iter()
        .map(|(i, lost)| Replacement {
            member: moves[i].member,
            move_id: moves[i].move_id,
            lost,
            learn: pool.and_then(|p| p.best(moves[i].member, added)),
        })
        .collect();
    Suggestion {
        move_type: added,
        hits: unhit.iter().copied().filter(|&d| chart.multiplier(added, d) > 1.0).collect(),
        empty_slots,
        replacements,
    }
}

fn can_learn(pool: Option<&MovePool>, member: PokemonId, t: PokemonType) -> bool {
    pool.map(|p| !p.knows(member) || p.best(member, t).is_some()).unwrap_or(true)
}

fn hit_by_some(attackers: impl IntoIterator<Item = PokemonType>, defender: PokemonType, chart: &TypeChart) -> bool {
    attackers.into_iter().any(|a| chart.multiplier(a, defender) > 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ruleset::tests::species;
    use PokemonType::*;

    fn ruleset() -> Arc<Ruleset> {
        Arc::new(Ruleset::load("gen4").unwrap())
    }

    fn id(species: u32) -> PokemonId {
        PokemonId::new(species, 0)
    }

    #[test]
    fn garchomp_takes_four_times_from_ice() {
        let calculator = MatchupCalculator::new(ruleset());
        let analysis = calculator.analyze(id(445), Language::En, &Team::default(), None).unwrap();
        assert_eq!(analysis.name, "Garchomp");
        assert_eq!(analysis.matchup.types_with(4.0), &[Ice]);
        assert_eq!(analysis.matchup.types_with(0.0), &[Electric]);
        assert_eq!(analysis.matchup.by_multiplier[0].0, 4.0, "highest first");
        assert!(analysis.best_moves.is_empty());
    }

    #[test]
    fn ranks_the_teams_moves_by_power_effectiveness_stab_and_stats() {
        let calculator = MatchupCalculator::new(ruleset());
        // Empoleon (395) with Ice Beam (58) and Surf (57) against Garchomp (445).
        let team = Team::new(vec![Member::new(id(395), vec![57, 58])]);
        let analysis = calculator.analyze(id(445), Language::En, &team, None).unwrap();
        assert_eq!(analysis.best_moves[0].move_id, 58);
        assert_eq!(analysis.best_moves[0].effectiveness, 4.0);
        assert!(analysis.best_moves[1].stab, "Surf is a Water move of a Water Pokémon");
        assert_eq!(analysis.switch_ins.len(), 1);
        assert_eq!(analysis.switch_ins[0].best_move.unwrap().move_id, 58);
    }

    #[test]
    fn tera_type_replaces_the_types_but_the_old_ones_still_attack() {
        let calculator = MatchupCalculator::new(Arc::new(Ruleset::load("gen9").unwrap()));
        let team = Team::new(vec![Member::new(id(282), vec![])]); // Gardevoir: Psychic/Fairy
        let analysis = calculator.analyze(id(445), Language::En, &team, Some(Steel)).unwrap();
        assert_eq!(analysis.types, vec![Steel]);
        assert!(analysis.tera);
        let switch_in = &analysis.switch_ins[0];
        assert_eq!(switch_in.taken.iter().map(|(t, _)| *t).collect::<Vec<_>>(), vec![Dragon, Ground, Steel]);
        assert_eq!(switch_in.worst, 2.0);
        assert_eq!(switch_in.danger_types(), vec![Steel]);
    }

    #[test]
    fn attack_style_needs_ten_percent() {
        let physical = species("A", &[Normal], [50, 110, 50, 100, 50, 50]);
        let mixed = species("B", &[Normal], [50, 109, 50, 100, 50, 50]);
        let special = species("C", &[Normal], [50, 100, 50, 110, 50, 50]);
        assert_eq!(AttackStyle::of(&physical.base), AttackStyle::Physical);
        assert_eq!(AttackStyle::of(&mixed.base), AttackStyle::Mixed);
        assert_eq!(AttackStyle::of(&special.base), AttackStyle::Special);
    }

    #[test]
    fn evolution_read_in_battle_updates_the_single_earlier_stage() {
        let pokedex = Pokedex::shared();
        let team = Team::new(vec![Member::new(id(280), vec![93]), Member::new(id(390), vec![])]);
        let evolved = team.with_evolution(id(281), pokedex, &[]).unwrap();
        assert_eq!(evolved.members[0], Member::new(id(281), vec![93]));
        let declined = [Evolution { from_species: 280, to_species: 281 }];
        assert!(team.with_evolution(id(282), pokedex, &declined).is_none(), "declined Kirlia blocks Gardevoir");
        let two_chimchar = Team::new(vec![Member::new(id(390), vec![]), Member::new(id(390), vec![])]);
        assert!(two_chimchar.with_evolution(id(391), pokedex, &[]).is_none());
        assert!(team.with_evolution(id(1), pokedex, &[]).is_none());
    }

    #[test]
    fn changing_kirlia_back_to_ralts_is_an_undone_evolution() {
        let pokedex = Pokedex::shared();
        let before = Team::new(vec![Member::new(id(281), vec![])]);
        let after = Team::new(vec![Member::new(id(280), vec![])]);
        assert_eq!(before.undone_evolutions(&after, pokedex), vec![Evolution { from_species: 280, to_species: 281 }]);
    }

    #[test]
    fn coverage_suggests_a_move_type_for_uncovered_types() {
        let ruleset = ruleset();
        // Infernape (392) with Flamethrower (53) only.
        let team = Team::new(vec![Member::new(id(392), vec![53])]);
        let coverage = TeamCoverage::of(&team, &ruleset, None);
        assert_eq!(coverage.move_types, vec![Fire]);
        assert!(coverage.unhit.contains(&Water));
        assert!(!coverage.unhit.contains(&Grass));
        let first = &coverage.suggestions[0];
        assert!(first.placeable());
        assert_eq!(first.empty_slots[0].member, id(392));
        assert!(coverage.suggestions.windows(2).all(|w| w[0].placeable() >= w[1].placeable()));
    }

    #[test]
    fn coverage_with_learnsets_names_the_move_to_learn() {
        let ruleset = ruleset();
        let pool = MovePool::new(Arc::clone(&ruleset), vec![Learnsets::load("platinum").unwrap()]);
        let team = Team::new(vec![Member::new(id(392), vec![53])]);
        let coverage = TeamCoverage::of(&team, &ruleset, Some(&pool));
        assert!(coverage.learnsets_known);
        let ground = coverage.suggestions.iter().find(|s| s.move_type == Ground).unwrap();
        let learn = ground.empty_slots[0].learn.as_ref().unwrap();
        assert_eq!(learn.learned_move.move_type, Ground);
        assert!(!learn.egg_only());
    }

    #[test]
    fn move_pool_lists_strongest_first_and_the_whole_game() {
        let ruleset = ruleset();
        let pool = MovePool::new(Arc::clone(&ruleset), vec![Learnsets::load("platinum").unwrap()]);
        let moves = pool.of(id(445));
        assert!(moves.windows(2).all(|w| w[0].learned_move.power >= w[1].learned_move.power));
        assert!(pool.all().len() > moves.len());
        assert_eq!(pool.game_learnsets(), "platinum");
    }
}
