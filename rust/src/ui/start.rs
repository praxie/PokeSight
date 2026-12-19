//! The start screen: pick the game, its language and options, and the screen areas to read.

use crate::i18n::{tr, trf};
use egui::{RichText, Ui};

use super::theme;
use super::widgets::hint;
use crate::capture::CaptureRegion;
use crate::game::{GameCategory, GameDefinition};
use crate::ocr::glyphs::GlyphFont;
use crate::ruleset::Language;
use crate::settings::{GameSettings, SettingsStore};
use crate::update::Release;

/// The screen areas saved per game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaKind {
    Single,
    Double,
    Own,
    OwnDouble,
    Moves,
    Name,
}

impl AreaKind {
    pub fn instruction(self) -> &'static str {
        match self {
            AreaKind::Single => tr("Drag a rectangle around the opponent's name box in a single battle"),
            AreaKind::Double => tr("Drag a rectangle around both opponents' name boxes in a double battle"),
            AreaKind::Own => tr("Drag a rectangle around your own Pokémon's name box in a single battle"),
            AreaKind::OwnDouble => tr("Drag a rectangle around both of your own Pokémon's name boxes in a double battle"),
            AreaKind::Moves => tr("Drag a rectangle around the move list (fight menu or summary page)"),
            AreaKind::Name => tr("Drag a rectangle around the Pokémon's name next to its moves"),
        }
    }

    pub fn get(self, settings: &GameSettings) -> Option<CaptureRegion> {
        match self {
            AreaKind::Single => settings.single_area,
            AreaKind::Double => settings.double_area,
            AreaKind::Own => settings.own_area,
            AreaKind::OwnDouble => settings.own_double_area,
            AreaKind::Moves => settings.moves_area,
            AreaKind::Name => settings.name_area,
        }
    }

    pub fn set(self, settings: &mut GameSettings, region: Option<CaptureRegion>) {
        let slot = match self {
            AreaKind::Single => &mut settings.single_area,
            AreaKind::Double => &mut settings.double_area,
            AreaKind::Own => &mut settings.own_area,
            AreaKind::OwnDouble => &mut settings.own_double_area,
            AreaKind::Moves => &mut settings.moves_area,
            AreaKind::Name => &mut settings.name_area,
        };
        *slot = region;
    }
}

/// What the start screen hands to the battle session.
#[derive(Debug, Clone)]
pub struct SessionSettings {
    pub game: GameDefinition,
    pub language: Language,
    /// The opponents' areas; the whole primary screen if none is selected.
    pub regions: Vec<CaptureRegion>,
    pub own_regions: Vec<CaptureRegion>,
    pub options: std::collections::BTreeMap<String, bool>,
    /// No area was selected: the whole primary screen is read.
    pub whole_screen: bool,
}

pub enum StartAction {
    None,
    SelectArea(AreaKind),
    Start(SessionSettings),
    OpenUrl(String),
}

pub struct StartView {
    games: Vec<GameDefinition>,
    selected: usize,
    language: Language,
    settings: GameSettings,
    has_glyphs: bool,
    error: Option<String>,
}

impl StartView {
    pub fn new(games: Vec<GameDefinition>, store: &SettingsStore) -> StartView {
        let app = store.app();
        let selected = app.game.as_ref().and_then(|id| games.iter().position(|g| &g.id == id)).unwrap_or(0);
        let mut view = StartView {
            games,
            selected,
            language: app.language.unwrap_or(Language::En),
            settings: GameSettings::default(),
            has_glyphs: false,
            error: None,
        };
        view.game_changed(store, app.language);
        view
    }

    fn game(&self) -> Option<&GameDefinition> {
        self.games.get(self.selected)
    }

    fn game_changed(&mut self, store: &SettingsStore, saved_language: Option<Language>) {
        let Some(game) = self.game() else {
            return;
        };
        let mut available = game.languages.clone();
        available.sort();
        let language = saved_language.filter(|l| available.contains(l)).or(available.first().copied()).unwrap_or(Language::En);
        let id = game.id.clone();
        self.language = language;
        self.settings = store.game(&id);
        self.has_glyphs = GlyphFont::default_file(&id).exists();
    }

    /// An area was selected (or cleared) for the current game: saved right away.
    pub fn set_area(&mut self, store: &SettingsStore, kind: AreaKind, region: Option<CaptureRegion>) {
        let Some(game) = self.game() else {
            return;
        };
        let id = game.id.clone();
        let mut settings = store.game(&id);
        kind.set(&mut settings, region);
        kind.set(&mut self.settings, region);
        if let Err(e) = store.save_game(&id, &settings) {
            self.error = Some(e);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, store: &SettingsStore, update: Option<&Release>) -> StartAction {
        let mut action = StartAction::None;
        egui::Panel::top("start-title").frame(egui::Frame::new().fill(theme::TITLE_BAR).inner_margin(8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("PokeSight").strong().size(16.0));
                if let Some(release) = update {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(theme::accent_button(tr("Download"))).clicked() {
                            action = StartAction::OpenUrl(release.page.clone());
                        }
                        ui.label(trf("PokeSight {version} is available", &[("version", &release.version)]));
                    });
                }
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    ui.set_max_width(640.0);
                    theme::card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some(a) = self.form(ui, store) {
                            action = a;
                        }
                    });
                });
            });
        });
        action
    }

    fn form(&mut self, ui: &mut Ui, store: &SettingsStore) -> Option<StartAction> {
        let mut action = None;
        ui.horizontal(|ui| {
            theme::poke_ball(ui, 56.0, 1.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("PokeSight").size(30.0).strong());
                ui.label(RichText::new(tr("Live weaknesses of your opponents, right next to your game.")).color(theme::MUTED));
            });
        });
        ui.add_space(10.0);
        if self.games.is_empty() {
            ui.label(tr("No games found."));
            return None;
        }
        egui::Grid::new("start-form").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
            ui.label(tr("Interface"));
            let mut interface = crate::i18n::language();
            egui::ComboBox::from_id_salt("interface-language").width(300.0).selected_text(interface.display_name()).show_ui(
                ui,
                |ui| {
                    for l in crate::i18n::UiLanguage::ALL {
                        ui.selectable_value(&mut interface, l, l.display_name());
                    }
                },
            );
            if interface != crate::i18n::language() {
                crate::i18n::set_language(interface);
                let mut app = store.app();
                app.interface_language = Some(interface);
                if let Err(e) = store.save_app(&app) {
                    self.error = Some(e);
                }
            }
            ui.end_row();
            ui.label(tr("Game"));
            let mut picked = None;
            let current = self.games[self.selected].name.clone();
            egui::ComboBox::from_id_salt("game").width(300.0).selected_text(current).height(420.0).show_ui(ui, |ui| {
                let mut last_category: Option<GameCategory> = None;
                for (i, game) in self.games.iter().enumerate() {
                    if last_category != Some(game.category) {
                        if last_category.is_some() {
                            ui.separator();
                        }
                        ui.label(RichText::new(game.category.section_title()).color(theme::MUTED).size(12.0));
                        last_category = Some(game.category);
                    }
                    let text = if game.category.badge().is_empty() {
                        game.name.clone()
                    } else {
                        format!("{}   [{}]", game.name, game.category.badge())
                    };
                    if ui.selectable_label(i == self.selected, text).clicked() {
                        picked = Some(i);
                    }
                }
            });
            ui.end_row();
            if let Some(i) = picked
                && i != self.selected {
                    self.selected = i;
                    self.game_changed(store, Some(self.language));
                }
            let game = self.games[self.selected].clone();
            if game.languages.len() > 1 {
                ui.label(tr("Game language"));
                let mut languages = game.languages.clone();
                languages.sort();
                egui::ComboBox::from_id_salt("language").width(300.0).selected_text(self.language.display_name()).show_ui(ui, |ui| {
                    for l in languages {
                        ui.selectable_value(&mut self.language, l, l.display_name());
                    }
                });
                ui.end_row();
            }
            if !game.options.is_empty() {
                ui.label(tr("Rules"));
                ui.vertical(|ui| {
                    let values = store.app().options(&game.id);
                    for option in &game.options {
                        let mut on = option.is_on(&values);
                        let response = ui.checkbox(&mut on, &option.label).on_hover_text(&option.description);
                        if response.changed() {
                            let mut app = store.app();
                            app.set_option(&game.id, &option.id, on);
                            if let Err(e) = store.save_app(&app) {
                                self.error = Some(e);
                            }
                        }
                    }
                });
                ui.end_row();
            }
            for (kind, label) in [
                (AreaKind::Single, tr("Single battle area")),
                (AreaKind::Double, tr("Double battle area")),
                (AreaKind::Own, tr("Your single battle")),
                (AreaKind::OwnDouble, tr("Your double battle")),
            ] {
                ui.label(label);
                ui.horizontal(|ui| {
                    match kind.get(&self.settings) {
                        Some(region) => ui.label(RichText::new(region.to_string()).color(theme::GOOD)),
                        None => ui.label(RichText::new(tr("Not selected")).color(theme::MUTED)),
                    };
                    if ui.small_button(tr("Select…")).clicked() {
                        action = Some(StartAction::SelectArea(kind));
                    }
                    if ui.small_button(tr("Clear")).clicked() {
                        self.set_area(store, kind, None);
                    }
                });
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            hint(
                ui,
                tr("Areas are optional: drag a rectangle around the opponents' name boxes (without one the whole screen is \
                 read, slower) and around your own name boxes. Never let PokeSight cover a selected area."),
            );
        });
        let forget = ui
            .horizontal(|ui| {
                ui.add_enabled(self.has_glyphs, egui::Button::new(tr("Forget learned letters")).small())
            })
            .inner
            .on_hover_text(
                tr("PokeSight learns the letters of the game's font while you play. Forget them if names are read wrongly \
                 after you changed the emulator's size or screen filter."),
            );
        if forget.clicked() {
            let file = GlyphFont::default_file(&self.games[self.selected].id);
            match std::fs::remove_file(&file) {
                Ok(()) => self.has_glyphs = false,
                Err(e) => self.error = Some(trf("Cannot forget the learned letters: {error}", &[("error", &e.to_string())])),
            }
        }
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(theme::DANGER_TEXT));
        }
        ui.add_space(10.0);
        let start = ui.add_sized([ui.available_width(), 40.0], theme::primary_button(tr("Start")));
        if start.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) && action.is_none() {
            action = Some(StartAction::Start(self.submit(store)));
        }
        action
    }

    fn submit(&mut self, store: &SettingsStore) -> SessionSettings {
        let game = self.games[self.selected].clone();
        let mut app = store.app();
        app.game = Some(game.id.clone());
        app.language = Some(self.language);
        if let Err(e) = store.save_app(&app) {
            self.error = Some(e);
        }
        let mut regions: Vec<CaptureRegion> = [self.settings.single_area, self.settings.double_area].into_iter().flatten().collect();
        let whole_screen = regions.is_empty();
        if whole_screen {
            regions.extend(crate::capture::primary_screen());
        }
        let own_regions = [self.settings.own_area, self.settings.own_double_area].into_iter().flatten().collect();
        SessionSettings { options: app.options(&game.id), game, language: self.language, regions, own_regions, whole_screen }
    }
}
