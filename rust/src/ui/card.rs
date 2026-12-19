//! One opposing Pokémon: its types, what hits it, your best moves and switch-ins, and its base stats.

use crate::i18n::{tr, trf};
use std::collections::HashSet;

use egui::{Color32, RichText, Ui};

use super::board::Entry;
use super::sprites::{SpriteLibrary, sprite};
use super::theme::{self, MUTED};
use super::widgets::{SearchOption, search_field};
use crate::battle::PokemonId;
use crate::catching::CatchAdvice;
use crate::matchup::{EnemyAnalysis, MoveOption, ONE_HIT, SwitchIn};
use crate::ruleset::{Language, PokemonType, Ruleset, Stat};

const BEST_MOVES_SHOWN: usize = 3;
const SWITCH_INS_SHOWN: usize = 3;
/// A stat bar is full at this base stat.
const STAT_BAR_SCALE: f32 = 180.0;

pub struct CardContext<'a> {
    pub ruleset: &'a Ruleset,
    pub language: Language,
    pub pokemon_options: &'a [SearchOption<PokemonId>],
    pub has_team: bool,
    pub terastal: bool,
    /// The team members on the field.
    pub active: &'a [PokemonId],
    pub catching: &'a CatchAdvice,
    pub display: &'a crate::settings::DisplaySettings,
}

pub enum CardAction {
    Change(PokemonId),
    Tera(Option<PokemonType>),
    Remove,
}

/// Per-card UI state: the "Change" search field.
#[derive(Default)]
pub struct CardState {
    pub changing: bool,
    pub text: String,
}

pub fn pokemon_name(ruleset: &Ruleset, pokemon: PokemonId, language: Language) -> String {
    ruleset.form(pokemon.species, pokemon.form).map(|f| f.name(language).to_string()).unwrap_or_else(|| "?".into())
}

pub fn show(
    ui: &mut Ui,
    entry: &Entry,
    analysis: Option<&EnemyAnalysis>,
    context: &CardContext<'_>,
    sprites: &mut SpriteLibrary,
    state: &mut CardState,
    compact: bool,
) -> Option<CardAction> {
    let mut action = None;
    let ruleset = context.ruleset;
    let language = context.language;
    let chart = &ruleset.type_chart;
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let texture = sprites.texture(ui.ctx(), entry.pokemon);
            sprite(ui, texture.as_ref(), if compact { 64.0 } else { 80.0 });
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    let name = analysis.map(|a| a.name.as_str()).unwrap_or(tr("Unknown Pokémon"));
                    ui.label(RichText::new(name).size(22.0).strong());
                    if let Some(reason) = context.catching.reason(entry.pokemon.species) {
                        theme::star(ui, 20.0, theme::YELLOW)
                            .on_hover_text(trf("Worth catching\n{reason}", &[("reason", reason)]));
                    }
                });
                if let Some(a) = analysis {
                    ui.horizontal_wrapped(|ui| {
                        for &t in &a.types {
                            theme::type_badge(ui, t, chart, language);
                        }
                        if a.tera {
                            theme::chip(ui, "TERA", Color32::from_rgb(0xb0, 0xb2, 0xe6), theme::DARK_TEXT)
                                .on_hover_text(tr("Terastallized: it has this type alone now"));
                        }
                    });
                }
                if !compact {
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button(tr("Change")).clicked() {
                            state.changing = !state.changing;
                            state.text.clear();
                        }
                        if context.terastal {
                            ui.menu_button(tr("Tera…"), |ui| {
                                if ui.button(tr("No Tera")).clicked() {
                                    action = Some(CardAction::Tera(None));
                                    ui.close();
                                }
                                for &t in chart.types() {
                                    if ui.button(chart.name(t, language)).clicked() {
                                        action = Some(CardAction::Tera(Some(t)));
                                        ui.close();
                                    }
                                }
                            })
                            .response
                            .on_hover_text(tr("It terastallized: pick its Tera type"));
                        }
                        if entry.added && ui.small_button(tr("Remove")).clicked() {
                            action = Some(CardAction::Remove);
                        }
                    });
                }
            });
        });
        if state.changing {
            let id = ui.scope_id().with(("change", entry.added, entry.index));
            if let Some(chosen) = search_field(
                ui,
                id,
                &mut state.text,
                context.pokemon_options,
                tr("Type the correct Pokémon…"),
                220.0,
                &HashSet::new(),
                false,
            ) {
                state.changing = false;
                action = Some(CardAction::Change(chosen));
            }
        }
        if !entry.added && !compact {
            let template = if entry.corrected {
                "Read: \"{text}\" (corrected)"
            } else {
                "Read: \"{text}\" - use Change to pick the right Pokémon"
            };
            ui.label(RichText::new(trf(template, &[("text", &entry.read_text)])).color(MUTED).size(12.0));
        }
        let Some(a) = analysis else {
            return;
        };
        let display = context.display;
        for warning in if display.warnings { danger_hints(a, context) } else { Vec::new() } {
            let (fill, text) = warning;
            egui::Frame::new()
                .fill(fill)
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.label(RichText::new(text).color(theme::DANGER_TEXT));
                });
        }
        if context.has_team {
            if display.best_moves {
                best_moves(ui, a, context);
            }
            if display.switch_ins {
                best_switch_ins(ui, a, context);
            }
        } else if !compact && (display.best_moves || display.switch_ins) {
            ui.label(RichText::new(tr("Set your team to see which of your moves hits hardest.")).color(MUTED).size(12.0));
        }
        for (title, shown, include) in [
            (tr("SUPER EFFECTIVE"), display.weaknesses, (|m: f64| m > 1.0) as fn(f64) -> bool),
            (tr("NOT VERY EFFECTIVE"), display.resistances, |m: f64| m > 0.0 && m < 1.0),
            (tr("NO EFFECT"), display.resistances, |m: f64| m == 0.0),
        ] {
            let rows: Vec<&(f64, Vec<PokemonType>)> = a.matchup.by_multiplier.iter().filter(|(m, _)| include(*m)).collect();
            if !shown || rows.is_empty() {
                continue;
            }
            ui.add_space(4.0);
            theme::section_title(ui, title);
            for (multiplier, types) in rows {
                ui.horizontal(|ui| {
                    theme::multiplier_chip(ui, *multiplier);
                    ui.add_space(4.0);
                    theme::badges(ui, types, chart, language);
                });
            }
        }
        if !compact && display.base_stats {
            base_stats(ui, a);
        }
    });
    action
}

/// A warning per Pokémon on the field that takes 2× or more from the opponent's own types: "⚠ Kirlia takes 2× from
/// GHOST". From 4× on (likely knocked out in one hit) it stands out more.
fn danger_hints(analysis: &EnemyAnalysis, context: &CardContext<'_>) -> Vec<(Color32, String)> {
    let mut warnings = Vec::new();
    for &active in context.active {
        let Some(switch_in) = analysis.switch_in(active) else {
            continue;
        };
        let types = switch_in.danger_types();
        if types.is_empty() {
            continue;
        }
        let names: Vec<String> =
            types.iter().map(|&t| context.ruleset.type_chart.name(t, context.language).to_uppercase()).collect();
        let one_hit = switch_in.worst >= ONE_HIT;
        let fill = if one_hit { Color32::from_rgba_unmultiplied(227, 53, 13, 90) } else { Color32::from_rgba_unmultiplied(227, 53, 13, 46) };
        warnings.push((
            fill,
            trf(
                "⚠ {pokemon} takes {multiplier} from {types}",
                &[
                    ("pokemon", &pokemon_name(context.ruleset, active, context.language)),
                    ("multiplier", &theme::format_multiplier(switch_in.worst)),
                    ("types", &names.join(tr(" and "))),
                ],
            ),
        ));
    }
    warnings
}

/// The best move of a Pokémon on the field, so it is always listed: one that does not hit (score 0) if it has nothing
/// better, an attack the opponent is immune to before a status move.
fn out_best(options: &[MoveOption], active: PokemonId, ruleset: &Ruleset) -> Option<MoveOption> {
    let key = |o: &MoveOption| (o.score, ruleset.find_move(o.move_id).is_some_and(|m| m.power > 0));
    let mut best: Option<MoveOption> = None;
    for option in options.iter().filter(|o| o.user == active) {
        let better = match &best {
            None => true,
            Some(b) => key(option).partial_cmp(&key(b)).is_some_and(|o| o.is_gt()), // the first on a tie
        };
        if better {
            best = Some(*option);
        }
    }
    best
}

/// "YOUR BEST MOVES": the strongest moves of the team that deal damage at all. With the active Pokémon known, the
/// moves of each are marked and its best move is always listed, in bold.
fn best_moves(ui: &mut Ui, analysis: &EnemyAnalysis, context: &CardContext<'_>) {
    let ruleset = context.ruleset;
    let language = context.language;
    let mut shown: Vec<MoveOption> =
        analysis.best_moves.iter().filter(|o| o.score > 0.0).take(BEST_MOVES_SHOWN).copied().collect();
    let out_bests: Vec<MoveOption> =
        context.active.iter().filter_map(|&a| out_best(&analysis.best_moves, a, ruleset)).collect();
    for o in &out_bests {
        if !shown.contains(o) {
            shown.push(*o);
        }
    }
    if shown.is_empty() {
        return;
    }
    ui.add_space(4.0);
    theme::section_title(ui, tr("YOUR BEST MOVES"));
    egui::Grid::new(ui.scope_id().with("best-moves")).num_columns(5).spacing([10.0, 4.0]).show(ui, |ui| {
        header(ui, tr("EFFECT"), tr("Type effectiveness of the move against this Pokémon"));
        header(ui, tr("MOVE"), tr("Your team's move"));
        header(ui, tr("TYPE"), tr("The move's type"));
        header(ui, tr("POKÉMON"), tr("Your Pokémon that knows the move; STAB = the move has its type (1.5× damage)"));
        header(
            ui,
            tr("SCORE"),
            tr("Power × effectiveness × 1.5 with STAB × your Pokémon's Attack (Sp. Atk for special moves) / its Defense \
             (Sp. Def), base stats. Ranks the moves; not the real damage"),
        );
        ui.end_row();
        for option in &shown {
            let Some(m) = ruleset.find_move(option.move_id) else {
                continue;
            };
            let on_field = context.active.contains(&option.user);
            let bold = out_bests.contains(option);
            theme::multiplier_chip(ui, option.effectiveness);
            let mut name = RichText::new(m.name(language)).color(theme::type_text_on_dark(m.move_type));
            if bold {
                name = name.strong().size(15.0);
            }
            ui.label(name).on_hover_text(trf(
                "{type} · {category} · power {power}",
                &[
                    ("type", &ruleset.type_chart.name(m.move_type, language)),
                    ("category", theme::category_name(m.category)),
                    ("power", &m.power.to_string()),
                ],
            ));
            theme::type_badge(ui, m.move_type, &ruleset.type_chart, language);
            let user = pokemon_name(ruleset, option.user, language) + if option.stab { "  ·  STAB" } else { "" };
            ui.label(RichText::new(user).color(if on_field { theme::GOOD } else { theme::TEXT }));
            ui.label(RichText::new(format!("{}", option.score.round() as i64)).color(MUTED));
            ui.end_row();
        }
    });
}

/// "BEST SWITCH-INS": the team members that deal the most damage for the damage they take, best first.
fn best_switch_ins(ui: &mut Ui, analysis: &EnemyAnalysis, context: &CardContext<'_>) {
    if analysis.switch_ins.is_empty() {
        return;
    }
    let ruleset = context.ruleset;
    let language = context.language;
    ui.add_space(4.0);
    theme::section_title(ui, tr("BEST SWITCH-INS")).on_hover_text(tr(
        "Your team members that deal the most damage for the damage they take: the score of the best move / (the worst \
         multiplier against the opponent's own types × the opponent's Attack / the Defense or Sp. Atk / Sp. Def, \
         whichever is worse). Base stats: levels are not known",
    ));
    egui::Grid::new(ui.scope_id().with("switch-ins")).num_columns(4).spacing([10.0, 4.0]).show(ui, |ui| {
        header(ui, tr("POKÉMON"), tr("Best switch-in first"));
        header(ui, tr("BEST MOVE"), tr("Its strongest move against this Pokémon and its type effectiveness"));
        ui.label("");
        header(
            ui,
            tr("TAKES"),
            tr("The most it takes from the opponent's attacks of its own types (its STAB moves); hover a value for each type"),
        );
        ui.end_row();
        for (i, switch_in) in analysis.switch_ins.iter().take(SWITCH_INS_SHOWN).enumerate() {
            switch_in_row(ui, i + 1, switch_in, context);
        }
    });
    let _ = (ruleset, language);
}

fn switch_in_row(ui: &mut Ui, rank: usize, switch_in: &SwitchIn, context: &CardContext<'_>) {
    let ruleset = context.ruleset;
    let language = context.language;
    let on_field = context.active.contains(&switch_in.member);
    ui.label(
        RichText::new(format!("{rank}. {}", pokemon_name(ruleset, switch_in.member, language)))
            .color(if on_field { theme::GOOD } else { theme::TEXT }),
    );
    match switch_in.best_move.and_then(|o| ruleset.find_move(o.move_id).map(|m| (o, m))) {
        Some((option, m)) => {
            theme::multiplier_chip(ui, option.effectiveness);
            ui.label(RichText::new(m.name(language)).color(theme::type_text_on_dark(m.move_type)));
        }
        None => {
            ui.label("");
            ui.label(RichText::new(tr("no hitting move")).color(MUTED));
        }
    }
    let details: Vec<String> = switch_in
        .taken
        .iter()
        .map(|(t, m)| format!("{} {}", ruleset.type_chart.name(*t, language), theme::format_multiplier(*m)))
        .collect();
    theme::multiplier_chip(ui, switch_in.worst).on_hover_text(details.join("\n"));
    ui.end_row();
}

fn header(ui: &mut Ui, text: &str, explanation: &str) {
    ui.label(RichText::new(text).color(MUTED).size(11.0)).on_hover_text(explanation);
}

fn base_stats(ui: &mut Ui, analysis: &EnemyAnalysis) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        theme::section_title(ui, tr("BASE STATS"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(trf("BST {total}", &[("total", &analysis.base_stat_total().to_string())])).color(MUTED))
                .on_hover_text(tr("Base Stat Total (sum of all six base stats)"));
        });
    });
    let cells = [
        [(tr("HP"), tr("HP"), Stat::Hp), (tr("SPE"), tr("Speed"), Stat::Speed)],
        [(tr("ATK"), tr("Attack"), Stat::Attack), (tr("SPA"), tr("Sp. Atk"), Stat::SpecialAttack)],
        [(tr("DEF"), tr("Defense"), Stat::Defense), (tr("SPD"), tr("Sp. Def"), Stat::SpecialDefense)],
    ];
    ui.columns(2, |columns| {
        for row in cells {
            for (column, (short, full, stat)) in columns.iter_mut().zip(row) {
                stat_cell(column, short, full, analysis.stat(stat));
            }
        }
    });
}

fn stat_cell(ui: &mut Ui, short: &str, full: &str, value: u32) {
    let color = theme::stat_color(value);
    ui.horizontal(|ui| {
        ui.add_sized([30.0, 18.0], egui::Label::new(RichText::new(short).color(MUTED).size(12.0)));
        ui.add_sized([30.0, 18.0], egui::Label::new(RichText::new(value.to_string()).color(color)));
        let width = (ui.available_width() - 4.0).max(40.0);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 8.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 4.0, theme::SURFACE_3);
        let mut fill = rect;
        fill.set_width(rect.width() * (value as f32 / STAT_BAR_SCALE).min(1.0));
        ui.painter().rect_filled(fill, 4.0, color);
        response.on_hover_text(format!("{full}: {value}"));
    });
}
