//! The game's learnsets as a searchable table: which damaging moves a Pokémon learns and how (level, TM, tutor, egg).

use crate::i18n::{tr, trf};
use std::collections::HashSet;
use std::sync::Arc;

use egui::{RichText, Ui};
use unicode_normalization::UnicodeNormalization;

use super::theme;
use crate::battle::PokemonId;
use crate::matchup::{Learnable, MovePool};
use crate::ruleset::{Language, Method, Ruleset, Way};

/// "Lv 36", "TM26", "Tutor": one way; a machine the game has no number for is "TM".
pub fn way_text(way: &Way, move_id: u32, pool: &MovePool) -> String {
    match way.method {
        Method::Level if way.level == 0 => tr("Evolve").into(),
        Method::Level => trf("Lv {level}", &[("level", &way.level.to_string())]),
        Method::Machine => pool.machine(move_id).unwrap_or("TM").to_string(),
        Method::Tutor => tr("Tutor").into(),
        Method::Reminder => tr("Reminder").into(),
        Method::Egg => tr("Egg").into(),
    }
}

/// "Lv 36 · TM26": every way to learn it, easiest first.
pub fn how(learnable: &Learnable, pool: &MovePool) -> String {
    learnable.ways.iter().map(|w| way_text(w, learnable.move_id, pool)).collect::<Vec<_>>().join(" · ")
}

/// The easiest way to learn it.
pub fn easiest(learnable: &Learnable, pool: &MovePool) -> String {
    learnable.ways.first().map(|w| way_text(w, learnable.move_id, pool)).unwrap_or_default()
}

/// Lower case without accents, for searching.
pub fn searchable(text: &str) -> String {
    text.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

struct Row {
    pokemon: PokemonId,
    pokemon_name: String,
    learnable: Learnable,
    how: String,
    key: String,
}

pub struct LearnableMoves {
    rows: Vec<Row>,
    pub query: String,
    pub team_only: bool,
    team: HashSet<PokemonId>,
}

impl LearnableMoves {
    pub fn new(pool: &MovePool, ruleset: &Arc<Ruleset>, language: Language, team: HashSet<PokemonId>, query: &str) -> LearnableMoves {
        let chart = &ruleset.type_chart;
        let rows = pool
            .all()
            .into_iter()
            .map(|learnable| {
                let pokemon_name = super::card::pokemon_name(ruleset, learnable.pokemon, language);
                let how = how(&learnable, pool);
                let m = &learnable.learned_move;
                let key = searchable(&format!(
                    "{pokemon_name} {} {} {} {how}",
                    m.name(language),
                    chart.name(m.move_type, language),
                    theme::category_name(m.category)
                ));
                Row { pokemon: learnable.pokemon, pokemon_name, learnable, how, key }
            })
            .collect();
        let team_only = !team.is_empty();
        LearnableMoves { rows, query: query.to_string(), team_only, team }
    }

    /// Returns false once closed.
    pub fn show(&mut self, ctx: &egui::Context, ruleset: &Ruleset, language: Language) -> bool {
        let mut open = true;
        egui::Window::new(tr("Learnable moves")).open(&mut open).default_size([620.0, 480.0]).show(ctx, |ui| self.ui(ui, ruleset, language));
        open
    }

    fn ui(&mut self, ui: &mut Ui, ruleset: &Ruleset, language: Language) {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(tr("Move, type, Pokémon or TM…")).desired_width(260.0));
            if !self.team.is_empty() {
                ui.toggle_value(&mut self.team_only, tr("Your team"));
            }
        });
        let words: Vec<String> = searchable(&self.query).split_whitespace().map(str::to_string).collect();
        let rows: Vec<&Row> = self
            .rows
            .iter()
            .filter(|r| !self.team_only || self.team.contains(&r.pokemon))
            .filter(|r| words.iter().all(|w| r.key.contains(w.as_str())))
            .collect();
        ui.label(RichText::new(trf("{count} moves", &[("count", &rows.len().to_string())])).color(theme::MUTED).size(12.0));
        let chart = &ruleset.type_chart;
        egui_extras::TableBuilder::new(ui)
            .striped(true)
            .column(egui_extras::Column::initial(140.0).resizable(true))
            .column(egui_extras::Column::initial(150.0).resizable(true))
            .column(egui_extras::Column::initial(90.0))
            .column(egui_extras::Column::initial(50.0))
            .column(egui_extras::Column::remainder())
            .header(22.0, |mut header| {
                for title in [tr("Pokémon"), tr("Move"), tr("Type"), tr("Power"), tr("Learned")] {
                    header.col(|ui| {
                        ui.label(RichText::new(title).color(theme::MUTED).size(12.0));
                    });
                }
            })
            .body(|body| {
                body.rows(24.0, rows.len(), |mut row| {
                    let r = rows[row.index()];
                    let m = &r.learnable.learned_move;
                    row.col(|ui| {
                        ui.label(&r.pokemon_name);
                    });
                    row.col(|ui| {
                        ui.horizontal(|ui| {
                            theme::category_icon(ui, m.category, 14.0);
                            ui.label(RichText::new(m.name(language)).color(theme::type_text_on_dark(m.move_type)));
                        });
                    });
                    row.col(|ui| {
                        theme::type_badge(ui, m.move_type, chart, language);
                    });
                    row.col(|ui| {
                        ui.label(m.power.to_string());
                    });
                    row.col(|ui| {
                        ui.label(&r.how);
                    });
                });
            });
    }
}
