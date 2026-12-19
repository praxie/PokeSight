//! A text field with suggestions (the Java version's SearchField) and the option lists it searches.

use std::collections::HashSet;
use std::hash::Hash;

use egui::{RichText, Ui};

use crate::battle::{PokemonId, normalize};
use crate::ruleset::{Language, PokemonType, Ruleset};

/// One suggestion: `key` is the normalized label used for searching.
#[derive(Debug, Clone)]
pub struct SearchOption<T> {
    pub label: String,
    pub detail: String,
    pub value: T,
    pub key: String,
    /// The move's type, shown as its colour.
    pub color: Option<PokemonType>,
}

impl<T> SearchOption<T> {
    pub fn new(label: &str, detail: &str, value: T, color: Option<PokemonType>) -> SearchOption<T> {
        SearchOption { label: label.to_string(), detail: detail.to_string(), value, key: normalize(label), color }
    }
}

pub const MAX_SUGGESTIONS: usize = 10;

/// Names starting with the text first, then names containing it; within each, the preferred options first, each part
/// in the options' order (alphabetical). At most [`MAX_SUGGESTIONS`]; none for empty text.
pub fn matching<'a, T>(options: &'a [SearchOption<T>], text: &str, preferred: impl Fn(&T) -> bool) -> Vec<&'a SearchOption<T>> {
    let key = normalize(text);
    if key.is_empty() {
        return Vec::new();
    }
    let starting: Vec<&SearchOption<T>> = options.iter().filter(|o| o.key.starts_with(&key)).collect();
    let containing: Vec<&SearchOption<T>> =
        options.iter().filter(|o| !o.key.starts_with(&key) && o.key.contains(&key)).collect();
    let mut result = Vec::new();
    for group in [starting, containing] {
        result.extend(group.iter().filter(|o| preferred(&o.value)).copied());
        result.extend(group.iter().filter(|o| !preferred(&o.value)).copied());
    }
    result.truncate(MAX_SUGGESTIONS);
    result
}

/// All species and alternate forms of the ruleset, named in the given language.
pub fn pokemon_options(ruleset: &Ruleset, language: Language) -> Vec<SearchOption<PokemonId>> {
    let mut options = Vec::new();
    for (&id, species) in &ruleset.species {
        options.push(SearchOption::new(species.name(language), "", PokemonId::new(id, 0), None));
        for (&form, details) in &species.forms {
            options.push(SearchOption::new(details.name(language), "", PokemonId::new(id, form), None));
        }
    }
    options.sort_by(|a, b| a.label.cmp(&b.label));
    options
}

/// All damaging moves of the ruleset; the suggestions show type, kind (physical or special) and power.
pub fn move_options(ruleset: &Ruleset, language: Language) -> Vec<SearchOption<u32>> {
    let chart = &ruleset.type_chart;
    let mut options: Vec<SearchOption<u32>> = ruleset
        .moves
        .iter()
        .map(|(&id, m)| {
            let detail = format!(
                "{} · {} · {}",
                chart.name(m.move_type, language),
                super::theme::category_name(m.category),
                m.power
            );
            SearchOption::new(m.name(language), &detail, id, Some(m.move_type))
        })
        .collect();
    options.sort_by(|a, b| a.label.cmp(&b.label));
    options
}

/// A text field that suggests options while typing; returns the picked value once.
///
/// `text` holds what is typed. A picked option clears the field (`keep` false) or stays as its text (`keep` true).
pub fn search_field<T: Clone + PartialEq + Eq + Hash>(
    ui: &mut Ui,
    id: egui::Id,
    text: &mut String,
    options: &[SearchOption<T>],
    hint: &str,
    width: f32,
    preferred: &HashSet<T>,
    keep: bool,
) -> Option<T> {
    let response = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width).id(id));
    let matches = matching(options, text, |v| preferred.contains(v));
    let popup_id = id.with("suggestions");
    // Open while the field has focus, and while the pointer is on the list: pressing on it takes the focus away
    // from the field before the click on an option completes. The list's last rectangle is kept for that check, so
    // a press that arrives without a hover frame before it (touch, fast clicks) still reaches the list.
    let last_rect: Option<egui::Rect> = ui.data(|d| d.get_temp(popup_id));
    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
    let on_list = matches!((last_rect, pointer), (Some(r), Some(p)) if r.contains(p));
    let open = (response.has_focus() || on_list) && !matches.is_empty();
    let mut picked = None;
    // A single-line field gives up its focus in the frame Enter is pressed.
    if (response.has_focus() || response.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        picked = matches.first().map(|o| (*o).clone());
    }
    let mut rect = None;
    if open && picked.is_none() {
        let area = egui::Area::new(popup_id)
            .order(egui::Order::Foreground)
            .fixed_pos(response.rect.left_bottom() + egui::vec2(0.0, 2.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(width.max(180.0));
                    for option in &matches {
                        let label = match option.color {
                            Some(t) => RichText::new(&option.label).color(super::theme::type_text_on_dark(t)),
                            None => RichText::new(&option.label),
                        };
                        let row = ui.horizontal(|ui| {
                            let r = ui.selectable_label(false, label);
                            if !option.detail.is_empty() {
                                ui.label(RichText::new(&option.detail).color(super::theme::MUTED).size(12.0));
                            }
                            r
                        });
                        if row.inner.clicked() {
                            picked = Some((*option).clone());
                        }
                    }
                });
            });
        if picked.is_none() {
            rect = Some(area.response.rect);
        }
    }
    ui.data_mut(|d| match rect {
        Some(r) => {
            d.insert_temp(popup_id, r);
        }
        None => d.remove::<egui::Rect>(popup_id),
    });
    let picked = picked?;
    *text = if keep { picked.label.clone() } else { String::new() };
    response.surrender_focus();
    Some(picked.value)
}

/// Grey text for hints.
pub fn hint(ui: &mut Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text).color(super::theme::MUTED).size(13.0))
}


#[cfg(test)]
mod tests {
    use super::*;

    fn options(names: &[&str]) -> Vec<SearchOption<usize>> {
        names.iter().enumerate().map(|(i, n)| SearchOption::new(n, "", i, None)).collect()
    }

    #[test]
    fn names_starting_with_the_text_come_first() {
        let all = options(&["Abra", "Kadabra", "Alakazam", "Arbok"]);
        let found: Vec<&str> = matching(&all, "ab", |_| false).iter().map(|o| o.label.as_str()).collect();
        assert_eq!(found, ["Abra", "Kadabra"]);
        let preferred: Vec<&str> = matching(&all, "a", |&v| v == 3).iter().map(|o| o.label.as_str()).collect();
        assert_eq!(preferred, ["Arbok", "Abra", "Alakazam", "Kadabra"]);
        assert!(matching(&all, " ", |_| false).is_empty());
    }
}
