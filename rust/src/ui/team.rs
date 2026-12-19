//! The team editor: up to six Pokémon with up to four damaging moves each, read from the game or typed in, and how
//! well the team's moves cover the types.

use crate::i18n::{tr, trf};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use egui::{RichText, Ui};

use super::card::pokemon_name;
use super::learnable::{easiest, how};
use super::sprites::{SpriteLibrary, sprite};
use super::start::AreaKind;
use super::theme;
use super::widgets::{SearchOption, hint, search_field};
use crate::battle::{BattleScanner, MoveReader, NameMatcher, PokemonId, Preferred, ScannerOptions};
use crate::capture::{CaptureRegion, DesktopScreen, ScreenSource};
use crate::game::GameDefinition;
use crate::matchup::{Learnable, Member, MovePool, Team, TeamCoverage};
use crate::ocr::open_recognizer;
use crate::ruleset::{Language, Ruleset};

const SUGGESTIONS_SHOWN: usize = 3;
const REPLACEMENTS_SHOWN: usize = 3;

/// What one read of the game found: the Pokémon whose name was read (if a name area is selected) and its moves.
pub struct Reading {
    pub pokemon: Option<PokemonId>,
    pub moves: Vec<u32>,
}

/// Captures the name and moves areas and reads them, with its own OCR engine (the monitor's is busy on its thread).
/// Blocks for a moment: run it off the UI thread.
pub fn read_team_member(
    game: &GameDefinition,
    ruleset: &Ruleset,
    language: Language,
    moves_area: CaptureRegion,
    name_area: Option<CaptureRegion>,
    nicknames: BTreeMap<String, PokemonId>,
) -> Result<Reading, String> {
    let mut screen = DesktopScreen;
    let mut recognizer = open_recognizer(language)?;
    let mut pokemon = None;
    if let Some(area) = name_area {
        // The summary's name box is a fixed box in every game, also in those whose battle names float.
        let options = ScannerOptions { capital_names: game.capital_names, ..ScannerOptions::default() };
        let matcher = Arc::new(NameMatcher::new(ruleset, language, game.region.as_deref()));
        let mut names = BattleScanner::new(recognizer, matcher, options, None);
        let image = screen.capture(&area)?;
        // A nicknamed Pokémon's summary shows its nickname: matched to that team member, not to a species.
        let preferred = Preferred { species: HashSet::new(), nicknames };
        pokemon = names.scan(&image, &preferred)?.first().map(|s| s.pokemon);
        recognizer = open_recognizer(language)?;
    }
    let moves = MoveReader::new(ruleset, language).read(recognizer.as_mut(), &screen.capture(&moves_area)?)?;
    Ok(Reading { pokemon, moves })
}

#[derive(Default, Clone)]
struct Row {
    pokemon: Option<PokemonId>,
    search: String,
    nickname: String,
    show_nickname: bool,
    moves: [Option<u32>; 4],
    move_texts: [String; 4],
}

pub enum EditorAction {
    None,
    Save(Team),
    Cancel,
    SelectArea(AreaKind),
    OpenLearnable(String),
}

pub struct TeamEditor {
    rows: Vec<Row>,
    game: GameDefinition,
    ruleset: Arc<Ruleset>,
    language: Language,
    pokemon_options: Vec<SearchOption<PokemonId>>,
    move_options: Vec<SearchOption<u32>>,
    pub moves_area: Option<CaptureRegion>,
    pub name_area: Option<CaptureRegion>,
    /// A read in progress: the row it is for and where its result comes.
    reading: Option<(usize, Receiver<Result<Reading, String>>)>,
    message: Option<String>,
}

impl TeamEditor {
    pub fn new(
        team: &Team,
        game: &GameDefinition,
        ruleset: Arc<Ruleset>,
        language: Language,
        pokemon_options: Vec<SearchOption<PokemonId>>,
        moves_area: Option<CaptureRegion>,
        name_area: Option<CaptureRegion>,
    ) -> TeamEditor {
        let mut rows = vec![Row::default(); Team::MAX_MEMBERS];
        for (row, member) in rows.iter_mut().zip(&team.members) {
            row.pokemon = Some(member.pokemon);
            row.search = pokemon_name(&ruleset, member.pokemon, language);
            row.nickname = member.nickname.clone();
            row.show_nickname = member.has_nickname();
            for (i, &m) in member.moves.iter().enumerate().take(4) {
                row.moves[i] = Some(m);
                row.move_texts[i] = ruleset.find_move(m).map(|mv| mv.name(language).to_string()).unwrap_or_default();
            }
        }
        let move_options = super::widgets::move_options(&ruleset, language);
        TeamEditor {
            rows,
            game: game.clone(),
            ruleset,
            language,
            pokemon_options,
            move_options,
            moves_area,
            name_area,
            reading: None,
            message: None,
        }
    }

    pub fn team(&self) -> Team {
        Team::new(
            self.rows
                .iter()
                .filter_map(|r| {
                    let pokemon = r.pokemon?;
                    let moves: Vec<u32> = r.moves.iter().flatten().copied().collect();
                    Some(Member::with_nickname(pokemon, moves, if r.show_nickname { &r.nickname } else { "" }))
                })
                .collect(),
        )
    }

    pub fn show(&mut self, ctx: &egui::Context, sprites: &mut SpriteLibrary, pool: Option<&MovePool>) -> EditorAction {
        let mut action = EditorAction::None;
        let mut open = true;
        self.poll_reading();
        egui::Window::new(tr("Your team"))
            .open(&mut open)
            .default_size([760.0, 600.0])
            .vscroll(true)
            .show(ctx, |ui| action = self.ui(ui, sprites, pool));
        if !open {
            return EditorAction::Cancel;
        }
        action
    }

    fn poll_reading(&mut self) {
        let Some((row, receiver)) = &self.reading else {
            return;
        };
        let Ok(result) = receiver.try_recv() else {
            return;
        };
        let row = *row;
        self.reading = None;
        match result {
            Ok(reading) => {
                if let Some(pokemon) = reading.pokemon {
                    let nickname = self.rows.iter().find(|r| r.pokemon == Some(pokemon)).map(|r| r.nickname.clone());
                    let r = &mut self.rows[row];
                    r.pokemon = Some(pokemon);
                    r.search = pokemon_name(&self.ruleset, pokemon, self.language);
                    if let Some(nickname) = nickname.filter(|n| !n.is_empty()) {
                        r.nickname = nickname;
                        r.show_nickname = true;
                    }
                }
                if reading.moves.is_empty() {
                    self.message = Some(tr("No damaging move was read - is the move list on screen?").into());
                }
                let r = &mut self.rows[row];
                for i in 0..4 {
                    r.moves[i] = reading.moves.get(i).copied();
                    r.move_texts[i] = r.moves[i]
                        .and_then(|m| self.ruleset.find_move(m))
                        .map(|m| m.name(self.language).to_string())
                        .unwrap_or_default();
                }
            }
            Err(e) => self.message = Some(trf("Reading failed: {error}", &[("error", &e)])),
        }
    }

    fn start_reading(&mut self, row: usize, ctx: &egui::Context) {
        let Some(moves_area) = self.moves_area else {
            self.message = Some(tr("Select the moves area first (Moves area…)").into());
            return;
        };
        let (sender, receiver) = channel();
        let game = self.game.clone();
        let ruleset = self.ruleset.clone();
        let language = self.language;
        let name_area = self.name_area;
        let nicknames: BTreeMap<String, PokemonId> = self.team().nicknames().into_iter().collect();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("team-scan".into()).spawn(move || {
            let _ = sender.send(read_team_member(&game, &ruleset, language, moves_area, name_area, nicknames));
            ctx.request_repaint();
        });
        self.reading = Some((row, receiver));
        self.message = None;
    }

    fn ui(&mut self, ui: &mut Ui, sprites: &mut SpriteLibrary, pool: Option<&MovePool>) -> EditorAction {
        let mut action = EditorAction::None;
        let language = self.language;
        let ruleset = self.ruleset.clone();
        let chart = &ruleset.type_chart;
        hint(ui, tr("Read a Pokémon from the game's move list (fight menu or summary page), or type it in."));
        ui.horizontal(|ui| {
            let moves = self.moves_area.map(|a| a.to_string()).unwrap_or_else(|| tr("not selected").into());
            let names = self.name_area.map(|a| a.to_string()).unwrap_or_else(|| tr("not selected").into());
            if ui.button(tr("Moves area…")).on_hover_text(trf("Moves area: {area}", &[("area", &moves)])).clicked() {
                action = EditorAction::SelectArea(AreaKind::Moves);
            }
            if ui.button(tr("Name area…")).on_hover_text(trf("Name area: {area}", &[("area", &names)])).clicked() {
                action = EditorAction::SelectArea(AreaKind::Name);
            }
            if pool.is_some() && ui.button(tr("Learnable moves")).clicked() {
                action = EditorAction::OpenLearnable(String::new());
            }
        });
        if let Some(message) = &self.message {
            ui.label(RichText::new(message).color(theme::DANGER_TEXT));
        }
        ui.separator();
        let reading_row = self.reading.as_ref().map(|(r, _)| *r);
        let mut read_row = None;
        for index in 0..self.rows.len() {
            let row = &mut self.rows[index];
            ui.horizontal(|ui| {
                let texture = row.pokemon.and_then(|p| sprites.texture(ui.ctx(), p));
                sprite(ui, texture.as_ref(), 48.0);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let preferred = HashSet::new();
                        let id = ui.scope_id().with(("member", index));
                        if let Some(p) = search_field(ui, id, &mut row.search, &self.pokemon_options, tr("Pokémon…"), 150.0, &preferred, true) {
                            row.pokemon = Some(p);
                        }
                        if row.search.trim().is_empty() {
                            row.pokemon = None;
                        }
                        if let Some(form) = row.pokemon.and_then(|p| ruleset.form(p.species, p.form)) {
                            theme::badges(ui, &form.types, chart, language);
                        }
                        ui.toggle_value(&mut row.show_nickname, tr("Nickname"))
                            .on_hover_text(tr("The name your own name box shows instead of the species"));
                        if row.show_nickname {
                            ui.add(egui::TextEdit::singleline(&mut row.nickname).desired_width(90.0));
                        }
                        let reading = reading_row == Some(index);
                        if ui.add_enabled(reading_row.is_none(), egui::Button::new(if reading { tr("Reading…") } else { tr("Read") })).clicked() {
                            read_row = Some(index);
                        }
                        if ui.button(tr("Clear")).clicked() {
                            *row = Row::default();
                        }
                    });
                    ui.horizontal(|ui| {
                        let learnable: HashSet<u32> = match (pool, row.pokemon) {
                            (Some(pool), Some(p)) => pool.of(p).iter().map(|l| l.move_id).collect(),
                            _ => HashSet::new(),
                        };
                        for slot in 0..4 {
                            let id = ui.scope_id().with(("move", index, slot));
                            if let Some(m) =
                                search_field(ui, id, &mut row.move_texts[slot], &self.move_options, tr("Move…"), 120.0, &learnable, true)
                            {
                                row.moves[slot] = Some(m);
                            }
                            if row.move_texts[slot].trim().is_empty() {
                                row.moves[slot] = None;
                            }
                        }
                    });
                });
            });
            ui.add_space(2.0);
        }
        if let Some(row) = read_row {
            self.start_reading(row, ui.ctx());
        }
        ui.separator();
        if let Some(a) = self.coverage(ui, sprites, pool) {
            action = a;
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.add(theme::primary_button(tr("Save team"))).clicked() {
                action = EditorAction::Save(self.team());
            }
            if ui.button(tr("Cancel")).clicked() {
                action = EditorAction::Cancel;
            }
        });
        action
    }

    /// "TEAM COVERAGE": which types the team hits super effectively, and moves that would cover more.
    fn coverage(&self, ui: &mut Ui, sprites: &mut SpriteLibrary, pool: Option<&MovePool>) -> Option<EditorAction> {
        let mut action = None;
        let ruleset = &self.ruleset;
        let language = self.language;
        let chart = &ruleset.type_chart;
        let team = self.team();
        let coverage = TeamCoverage::of(&team, ruleset, pool);
        let all = chart.types().len();
        theme::section_title(ui, tr("TEAM COVERAGE"));
        ui.label(trf(
            "{hit} / {all} types hit super effectively",
            &[("hit", &(all - coverage.unhit.len()).to_string()), ("all", &all.to_string())],
        ));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for &t in chart.types() {
                let hit = !coverage.unhit.contains(&t);
                let fill = if hit { theme::type_color(t) } else { theme::SURFACE_3 };
                let text = if hit { theme::DARK_TEXT } else { theme::MUTED };
                theme::chip(ui, chart.name(t, language).to_uppercase(), fill, text);
            }
        });
        for suggestion in coverage.suggestions.iter().take(SUGGESTIONS_SHOWN) {
            let type_name = chart.name(suggestion.move_type, language);
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Add a"));
                let badge = theme::type_badge(ui, suggestion.move_type, chart, language);
                if pool.is_some() {
                    let badge = badge.interact(egui::Sense::click()).on_hover_text(trf("All {type} moves your team learns", &[("type", &type_name)]));
                    if badge.clicked() {
                        action = Some(EditorAction::OpenLearnable(type_name.clone()));
                    }
                }
                ui.label(tr("move: hits"));
                for &t in &suggestion.hits {
                    theme::type_badge(ui, t, chart, language);
                }
            });
            if !suggestion.placeable() {
                hint(ui, &trf("No Pokémon of your team learns a {type} move", &[("type", &type_name)]));
                continue;
            }
            if !suggestion.empty_slots.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    hint(ui, tr("Empty move slot"));
                    for slot in &suggestion.empty_slots {
                        member_chip(ui, slot.member, ruleset, language, sprites);
                        if let Some(learn) = &slot.learn {
                            learned(ui, learn, language, ruleset, pool);
                        }
                    }
                });
            }
            let replacements: Vec<_> = suggestion.replacements.iter().take(REPLACEMENTS_SHOWN).collect();
            if let Some(first) = replacements.first() {
                ui.horizontal_wrapped(|ui| {
                    hint(ui, if first.lost.is_empty() { tr("Or replace (keeps all coverage)") } else { tr("Or replace (loses the least)") });
                    for replacement in &replacements {
                        let Some(m) = ruleset.find_move(replacement.move_id) else {
                            continue;
                        };
                        member_chip(ui, replacement.member, ruleset, language, sprites);
                        theme::chip(ui, m.name(language), theme::type_color(m.move_type), theme::DARK_TEXT);
                        if let Some(learn) = &replacement.learn {
                            ui.label(RichText::new("→").color(theme::MUTED));
                            learned(ui, learn, language, ruleset, pool);
                        }
                        if !replacement.lost.is_empty() {
                            ui.label(RichText::new(tr("loses")).color(theme::DANGER_TEXT));
                            for &t in &replacement.lost {
                                theme::type_badge(ui, t, chart, language);
                            }
                        }
                        ui.add_space(8.0);
                    }
                });
            }
        }
        action
    }
}

fn member_chip(ui: &mut Ui, member: PokemonId, ruleset: &Ruleset, language: Language, sprites: &mut SpriteLibrary) {
    let texture = sprites.texture(ui.ctx(), member);
    sprite(ui, texture.as_ref(), 24.0);
    ui.label(pokemon_name(ruleset, member, language));
}

/// The move a member would learn: its category, its name in its type colour and the easiest way ("TM26").
fn learned(ui: &mut Ui, learn: &Learnable, language: Language, ruleset: &Ruleset, pool: Option<&MovePool>) {
    let _ = ruleset;
    theme::category_icon(ui, learn.learned_move.category, 14.0);
    theme::chip(ui, learn.learned_move.name(language), theme::type_color(learn.learned_move.move_type), theme::DARK_TEXT);
    if let Some(pool) = pool {
        ui.label(RichText::new(easiest(learn, pool)).color(theme::MUTED)).on_hover_text(how(learn, pool));
    }
}
