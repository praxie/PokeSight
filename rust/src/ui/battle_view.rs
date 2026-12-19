//! Live view: one card per opposing Pokémon. The user can force a scan, correct a misread Pokémon, add one by hand,
//! set their team, pick which team members are out (read from their own name boxes if those areas are selected) and
//! check what the scan captured. In borderless mode only the cards remain and fill the window.

use crate::i18n::{tr, trf};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{RichText, Ui, ViewportCommand};

use super::board::BattleBoard;
use super::card::{self, CardAction, CardContext, CardState, pokemon_name};
use super::learnable::LearnableMoves;
use super::sprites::SpriteLibrary;
use super::start::{AreaKind, SessionSettings};
use super::team::{EditorAction, TeamEditor};
use super::theme;
use super::widgets::{SearchOption, pokemon_options, search_field};
use crate::battle::{
    BattleMonitor, BattleScanner, MonitorCore, NameMatcher, PokemonId, Preferred, ScannerOptions, State, Update,
};
use crate::capture::{CaptureRegion, DesktopScreen, MaskedScreen, Masks};
use crate::catching::{CatchAdvice, Pokedex};
use crate::game::GameDefinition;
use crate::matchup::{Evolution, MatchupCalculator, MovePool, Team};
use crate::ocr::RgbImage;
use crate::ocr::glyphs::GlyphFont;
use crate::ruleset::{Language, Ruleset};
use crate::settings::SettingsStore;

const SCAN_INTERVAL: Duration = Duration::from_millis(700);

pub enum BattleAction {
    None,
    Back,
    SelectArea(AreaKind),
    OpenSettings,
}

pub struct BattleView {
    game: GameDefinition,
    language: Language,
    ruleset: Arc<Ruleset>,
    calculator: MatchupCalculator,
    sprites: SpriteLibrary,
    pokemon_options: Vec<SearchOption<PokemonId>>,
    catching: CatchAdvice,
    board: BattleBoard,
    status: String,
    state: State,
    monitor: Option<BattleMonitor>,
    updates: Arc<Mutex<VecDeque<Update>>>,
    team: Team,
    declined: Vec<Evolution>,
    move_pool: Option<Arc<MovePool>>,
    move_pool_loading: Option<Receiver<Option<MovePool>>>,
    active: Option<PokemonId>,
    partner: Option<PokemonId>,
    last_read_active: Vec<PokemonId>,
    borderless: bool,
    always_on_top: bool,
    cards: HashMap<(bool, usize), CardState>,
    add_text: String,
    editor: Option<TeamEditor>,
    learnable: Option<LearnableMoves>,
    preview: Option<Vec<egui::TextureHandle>>,
    preview_message: Option<String>,
    preview_captures: Vec<RgbImage>,
    editor_requested: bool,
    /// PokeSight's own window on the desktop, blacked out in every capture.
    masks: Masks,
    /// No area was selected, so the whole screen is read (slower, and other text can look like a name).
    whole_screen: bool,
    /// One caption per captured image, in the monitor's order: the opponents' areas, then the player's own.
    capture_captions: Vec<String>,
}

impl BattleView {
    /// Loads the game's rules, starts the OCR engine and the battle monitor.
    pub fn start(settings: SessionSettings, store: &SettingsStore, ctx: &egui::Context) -> Result<BattleView, String> {
        let game = settings.game.clone();
        let language = settings.language;
        let ruleset = Arc::new(game.load_ruleset(&settings.options)?);
        let recognizer = crate::ocr::open_recognizer(language)?;
        let glyph_file = GlyphFont::default_file(&game.id);
        let glyphs = Arc::new(GlyphFont::load(&glyph_file));
        let matcher = Arc::new(NameMatcher::new(&ruleset, language, game.region.as_deref()));
        let scanner = BattleScanner::new(recognizer, matcher, ScannerOptions::for_game(&game), Some(glyphs.clone()));
        let updates: Arc<Mutex<VecDeque<Update>>> = Arc::default();
        let sink = updates.clone();
        let repaint = ctx.clone();
        let masks: Masks = Arc::default();
        let mut core = MonitorCore::new(
            Box::new(MaskedScreen::new(Box::new(DesktopScreen), masks.clone())),
            settings.regions.clone(),
            settings.own_regions.clone(),
            scanner,
            Box::new(move |update: &Update| {
                sink.lock().unwrap_or_else(|e| e.into_inner()).push_back(update.clone());
                repaint.request_repaint();
            }),
        );
        let game_settings = store.game(&game.id);
        let team = game_settings.to_team();
        core.set_team(own_names(&team));
        let monitor = BattleMonitor::start(core, SCAN_INTERVAL, Some((glyphs, glyph_file)));

        // Up to a few hundred KB of YAML per game: read before the team editor needs it.
        let (sender, receiver) = channel();
        let pool_game = game.clone();
        let pool_ruleset = ruleset.clone();
        let options = settings.options.clone();
        let _ = std::thread::Builder::new().name("learnsets".into()).spawn(move || {
            let pool = pool_game.load_move_pool(&options, &pool_ruleset).unwrap_or_else(|e| {
                log::warn!("Learnsets of {} not loaded: {e}", pool_game.id);
                None
            });
            let _ = sender.send(pool);
        });

        let sprites = SpriteLibrary::new(crate::sprite::SpriteCache::for_game(&game), ruleset.clone());
        sprites.download_missing(ctx); // first start: the cards get their sprites once the download is done
        let catching = CatchAdvice::for_game(&game, &ruleset, language);
        Ok(BattleView {
            pokemon_options: pokemon_options(&ruleset, language),
            calculator: MatchupCalculator::new(ruleset.clone()),
            catching,
            sprites,
            board: BattleBoard::default(),
            status: tr("Starting…").into(),
            state: State::Waiting,
            monitor: Some(monitor),
            updates,
            declined: game_settings.declined(),
            team,
            move_pool: None,
            move_pool_loading: Some(receiver),
            active: None,
            partner: None,
            last_read_active: Vec::new(),
            borderless: false,
            always_on_top: false,
            cards: HashMap::new(),
            add_text: String::new(),
            editor: None,
            learnable: None,
            preview: None,
            preview_message: None,
            preview_captures: Vec::new(),
            editor_requested: false,
            masks,
            whole_screen: settings.whole_screen,
            capture_captions: capture_captions(&settings),
            game,
            language,
            ruleset,
        })
    }

    /// Stops the monitor (it saves the learned letters a last time).
    pub fn stop(&mut self) {
        self.monitor = None;
    }

    pub fn borderless(&self) -> bool {
        self.borderless
    }

    fn move_pool(&mut self) -> Option<Arc<MovePool>> {
        if let Some(receiver) = &self.move_pool_loading
            && let Ok(pool) = receiver.try_recv() {
                self.move_pool = pool.map(Arc::new);
                self.move_pool_loading = None;
            }
        self.move_pool.clone()
    }

    fn take_updates(&mut self, store: &SettingsStore) {
        let updates: Vec<Update> = self.updates.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
        for update in updates {
            self.status = crate::i18n::tr_message(&update.message);
            self.state = update.state;
            // Newly read own Pokémon replace the choices; the user's choices stay until the scan reads others.
            if !update.active.is_empty() && update.active != self.last_read_active {
                if update.active.len() == 1 {
                    self.adopt_evolution(update.active[0], store);
                }
                self.select_active(&update.active);
            } else if update.state == State::Waiting && !self.last_read_active.is_empty() {
                self.select_active(&[]); // the battle is over
            }
            self.last_read_active = update.active.clone();
            self.board.update(update.state, &update.foes);
        }
    }

    /// A team member read under the name of a later stage has evolved: the saved team follows, keeping its moves;
    /// unless the player undid that evolution before.
    fn adopt_evolution(&mut self, read: PokemonId, store: &SettingsStore) {
        let Some(evolved) = self.team.with_evolution(read, Pokedex::shared(), &self.declined) else {
            return;
        };
        let before = self
            .team
            .members
            .iter()
            .find(|m| !evolved.members.contains(m))
            .map(|m| pokemon_name(&self.ruleset, m.pokemon, self.language))
            .unwrap_or_else(|| "?".into());
        let mut settings = store.game(&self.game.id);
        settings.set_team(&evolved);
        if let Err(e) = store.save_game(&self.game.id, &settings) {
            log::warn!("{e}");
        }
        self.use_team(evolved);
        self.status = trf(
            "{before} evolved into {after}: team updated",
            &[("before", &before), ("after", &pokemon_name(&self.ruleset, read, self.language))],
        );
    }

    fn use_team(&mut self, team: Team) {
        self.team = team;
        if let Some(monitor) = &self.monitor {
            monitor.set_team(own_names(&self.team));
        }
        let members: Vec<PokemonId> = self.team.members.iter().map(|m| m.pokemon).collect();
        if self.active.is_some_and(|p| !members.contains(&p)) {
            self.active = None;
        }
        if self.partner.is_some_and(|p| !members.contains(&p)) {
            self.partner = None;
        }
    }

    /// Selects the team member that is this Pokémon. The battle name box shows only the species name, so without an
    /// exact match the only team member of that species is taken.
    fn member_for(&self, pokemon: Option<PokemonId>) -> Option<PokemonId> {
        let pokemon = pokemon?;
        let members: Vec<PokemonId> = self.team.members.iter().map(|m| m.pokemon).collect();
        if members.contains(&pokemon) {
            return Some(pokemon);
        }
        let same: Vec<PokemonId> = members.into_iter().filter(|m| m.species == pokemon.species).collect();
        if same.len() == 1 { Some(same[0]) } else { None }
    }

    fn select_active(&mut self, pokemon: &[PokemonId]) {
        self.active = self.member_for(pokemon.first().copied());
        self.partner = self.member_for(pokemon.get(1).copied());
    }

    /// The team members on the field, chosen or read; at most two, without repeats.
    fn active_pokemon(&self) -> Vec<PokemonId> {
        let mut active = Vec::new();
        for p in [self.active, self.partner].into_iter().flatten() {
            if !active.contains(&p) {
                active.push(p);
            }
        }
        active
    }

    /// The declined evolutions after the player saved `saved`: a member changed back to an earlier stage is declined;
    /// one the player evolved by hand no longer is.
    fn declined_after_edit(&self, saved: &Team) -> Vec<Evolution> {
        let species = saved.species();
        let mut declined: Vec<Evolution> = self.declined.iter().filter(|e| !species.contains(&e.to_species)).copied().collect();
        for evolution in self.team.undone_evolutions(saved, Pokedex::shared()) {
            if !declined.contains(&evolution) {
                declined.push(evolution);
            }
        }
        declined
    }

    fn clear(&mut self) {
        self.board.clear();
        if let Some(monitor) = &self.monitor {
            monitor.reset();
        }
    }

    fn scan_now(&self) {
        if let Some(monitor) = &self.monitor {
            monitor.scan_now();
        }
    }

    /// A screen area was selected for the team editor.
    pub fn set_area(&mut self, store: &SettingsStore, kind: AreaKind, region: crate::capture::CaptureRegion) {
        let mut settings = store.game(&self.game.id);
        kind.set(&mut settings, Some(region));
        if let Err(e) = store.save_game(&self.game.id, &settings) {
            log::warn!("{e}");
        }
        if let Some(editor) = &mut self.editor {
            match kind {
                AreaKind::Moves => editor.moves_area = Some(region),
                AreaKind::Name => editor.name_area = Some(region),
                _ => {}
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, store: &SettingsStore, display: &crate::settings::DisplaySettings) -> BattleAction {
        let ctx = ui.ctx().clone();
        self.update_mask(&ctx);
        self.take_updates(store);
        let mut action = BattleAction::None;
        if self.borderless && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.set_borderless(&ctx, false);
        }
        if !self.borderless
            && let Some(a) = self.header(ui) {
                action = a;
            }
        egui::CentralPanel::default().show(ui, |ui| self.cards(ui, display));
        if let Some(a) = self.windows(&ctx, store) {
            action = a;
        }
        action
    }

    /// Keeps the scanner from reading this window: its outer rectangle on the desktop, in the pixels capture areas
    /// use (points times the scale, as the area selector maps them). Minimized or unknown: nothing is masked.
    fn update_mask(&self, ctx: &egui::Context) {
        let (rect, minimized) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().minimized.unwrap_or(false)));
        let ppp = ctx.pixels_per_point();
        let mask = rect.filter(|_| !minimized).and_then(|r| {
            CaptureRegion::new(
                (r.min.x * ppp).floor() as i32,
                (r.min.y * ppp).floor() as i32,
                (r.width() * ppp).ceil() as i32,
                (r.height() * ppp).ceil() as i32,
            )
            .ok()
        });
        let mut masks = self.masks.lock().unwrap_or_else(|e| e.into_inner());
        masks.clear();
        masks.extend(mask);
    }

    fn header(&mut self, ui: &mut Ui) -> Option<BattleAction> {
        let ctx = ui.ctx().clone();
        let mut action = None;
        egui::Panel::top("battle-title").frame(egui::Frame::new().fill(theme::TITLE_BAR).inner_margin(8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let width = ui.available_width();
                if width >= 600.0 {
                    ui.label(RichText::new("PokeSight").strong().size(16.0));
                }
                if width >= 740.0 {
                    let color = match self.state {
                        State::InBattle => theme::GOOD,
                        State::Error => theme::DANGER_TEXT,
                        State::Waiting => theme::MUTED,
                    };
                    theme::chip(ui, self.status.clone(), theme::SURFACE_2, color);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(tr("Change game")).clicked() {
                        action = Some(BattleAction::Back);
                    }
                    if ui.small_button(tr("Settings")).clicked() {
                        action = Some(BattleAction::OpenSettings);
                    }
                    let mut borderless = self.borderless;
                    if ui.toggle_value(&mut borderless, tr("Borderless")).clicked() {
                        self.set_borderless(&ctx, borderless);
                    }
                    let mut on_top = self.always_on_top;
                    if ui.toggle_value(&mut on_top, tr("Always on top")).clicked() {
                        self.set_always_on_top(&ctx, on_top);
                    }
                });
            });
        });
        egui::Panel::top("battle-actions").frame(egui::Frame::new().fill(theme::SURFACE_0).inner_margin(8)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.add(theme::accent_button(tr("Scan now"))).clicked() {
                    self.scan_now();
                }
                if ui.button(tr("Clear")).clicked() {
                    self.clear();
                }
                if ui.button(tr("Team")).clicked() {
                    self.editor_requested = true;
                }
                if ui.button(tr("Capture preview")).clicked() {
                    self.open_preview(ui.ctx());
                }
                ui.label(tr("Out:"));
                let choices: Vec<(Option<PokemonId>, String)> = std::iter::once((None, "—".to_string()))
                    .chain(self.team.members.iter().map(|m| (Some(m.pokemon), pokemon_name(&self.ruleset, m.pokemon, self.language))))
                    .collect();
                let label = |p: Option<PokemonId>| choices.iter().find(|(c, _)| *c == p).map(|(_, l)| l.clone()).unwrap_or_default();
                ui.add_enabled_ui(!self.team.is_empty(), |ui| {
                    egui::ComboBox::from_id_salt("active").selected_text(label(self.active)).show_ui(ui, |ui| {
                        for (p, l) in &choices {
                            ui.selectable_value(&mut self.active, *p, l);
                        }
                    })
                    .response
                    .on_hover_text(tr(
                        "Your Pokémon on the field: its moves are marked, its best move in bold. Read from your own name \
                         box if its area is selected on the start screen.",
                    ));
                });
                // The second choice only matters with two opponents (double battle) or once it is set.
                if self.board.entries().len() >= 2 || self.partner.is_some() {
                    ui.add_enabled_ui(self.team.members.len() >= 2, |ui| {
                        egui::ComboBox::from_id_salt("partner").selected_text(label(self.partner)).show_ui(ui, |ui| {
                            for (p, l) in &choices {
                                ui.selectable_value(&mut self.partner, *p, l);
                            }
                        })
                        .response
                        .on_hover_text(tr("Your second Pokémon in a double battle."));
                    });
                }
                let id = ui.scope_id().with("add-pokemon");
                if let Some(p) = search_field(ui, id, &mut self.add_text, &self.pokemon_options, tr("Add Pokémon…"), 130.0, &HashSet::new(), false) {
                    self.board.add(p);
                }
            });
        });
        action
    }

    fn set_borderless(&mut self, ctx: &egui::Context, on: bool) {
        self.borderless = on;
        ctx.send_viewport_cmd(ViewportCommand::Decorations(!on));
        let min = if on {
            egui::vec2(theme::BORDERLESS_MIN_WIDTH, theme::BORDERLESS_MIN_HEIGHT)
        } else {
            egui::vec2(theme::MIN_WIDTH, theme::MIN_HEIGHT)
        };
        ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(min));
    }

    fn set_always_on_top(&mut self, ctx: &egui::Context, on: bool) {
        self.always_on_top = on;
        let level = if on { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
    }

    fn open_preview(&mut self, ctx: &egui::Context) {
        let captures = self.monitor.as_ref().map(|m| m.last_captures()).unwrap_or_default();
        self.preview = Some(
            captures
                .iter()
                .enumerate()
                .map(|(i, image)| {
                    let color = egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.to_rgba_bytes());
                    ctx.load_texture(format!("capture-{i}"), color, egui::TextureOptions::NEAREST)
                })
                .collect(),
        );
        self.preview_captures = captures;
        self.preview_message = None;
    }

    fn cards(&mut self, ui: &mut Ui, display: &crate::settings::DisplaySettings) {
        let entries = self.board.entries();
        if self.borderless {
            self.hover_bar(ui);
            // Dragging the cards moves the window.
            let response = ui.interact(ui.max_rect(), ui.scope_id().with("drag-window"), egui::Sense::drag());
            if response.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
        }
        if self.whole_screen && !self.borderless {
            egui::Frame::new()
                .fill(theme::YELLOW.gamma_multiply(0.12))
                .stroke(egui::Stroke::new(1.0, theme::YELLOW.gamma_multiply(0.6)))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(
                            tr("No area selected: the whole screen is read, which is slower and can take other text for \
                             a name. Select the opponent's name box: Change game, then Select…."),
                        )
                        .color(theme::YELLOW),
                    );
                });
            ui.add_space(6.0);
        }
        if entries.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() / 2.0 - 90.0).max(10.0));
                theme::poke_ball(ui, 72.0, 0.35);
                ui.label(RichText::new(tr("Waiting for a battle")).size(22.0).strong());
                ui.label(RichText::new(tr("Start a battle, press Scan now, or add a Pokémon.")).color(theme::MUTED));
            });
            return;
        }
        let active = self.active_pokemon();
        let ruleset = self.ruleset.clone();
        let context = CardContext {
            ruleset: &ruleset,
            language: self.language,
            pokemon_options: &self.pokemon_options,
            has_team: !self.team.is_empty(),
            terastal: self.game.terastal,
            active: &active,
            catching: &self.catching,
            display,
        };
        let analyses: Vec<_> =
            entries.iter().map(|e| self.calculator.analyze(e.pokemon, self.language, &self.team, e.tera)).collect();
        let mut actions = Vec::new();
        let compact = self.borderless;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // Opponents side by side: a double battle shows its two opponents left and right.
            let columns = if ui.available_width() >= 640.0 && entries.len() > 1 { 2 } else { 1 };
            for chunk in entries.chunks(columns).zip(analyses.chunks(columns)) {
                let (entry_chunk, analysis_chunk) = chunk;
                ui.columns(columns, |cols| {
                    for ((col, entry), analysis) in cols.iter_mut().zip(entry_chunk).zip(analysis_chunk) {
                        let state = self.cards.entry((entry.added, entry.index)).or_default();
                        // Each card gets its own id scope: the grids inside would otherwise share ids across columns.
                        let shown = col.push_id(("card", entry.added, entry.index), |ui| {
                            card::show(ui, entry, analysis.as_ref(), &context, &mut self.sprites, state, compact)
                        });
                        if let Some(a) = shown.inner {
                            actions.push((entry.clone(), a));
                        }
                    }
                });
                ui.add_space(8.0);
            }
        });
        for (entry, action) in actions {
            match action {
                CardAction::Change(p) => self.board.change(&entry, p),
                CardAction::Tera(t) => self.board.terastallize(&entry, t),
                CardAction::Remove => {
                    self.board.remove(&entry);
                    self.cards.clear();
                }
            }
        }
    }

    /// Borderless mode: a small button bar in the top right corner while the mouse is over the window.
    fn hover_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !ctx.input(|i| i.pointer.has_pointer()) {
            return;
        }
        egui::Area::new(ui.scope_id().with("hover-bar"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-6.0, 6.0))
            .show(&ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.small_button(tr("Scan now")).clicked() {
                            self.scan_now();
                        }
                        if ui.small_button(tr("Clear")).clicked() {
                            self.clear();
                        }
                        if ui.small_button(tr("Team")).clicked() {
                            self.editor_requested = true;
                        }
                        let mut on_top = self.always_on_top;
                        if ui.toggle_value(&mut on_top, tr("Always on top")).clicked() {
                            self.set_always_on_top(&ctx, on_top);
                        }
                        if ui.small_button(tr("Exit borderless")).clicked() {
                            self.set_borderless(&ctx, false);
                        }
                    });
                });
            });
    }

    fn windows(&mut self, ctx: &egui::Context, store: &SettingsStore) -> Option<BattleAction> {
        let mut action = None;
        if self.editor_requested {
            self.editor_requested = false;
            let settings = store.game(&self.game.id);
            self.editor = Some(TeamEditor::new(
                &self.team,
                &self.game,
                self.ruleset.clone(),
                self.language,
                self.pokemon_options.clone(),
                settings.moves_area,
                settings.name_area,
            ));
        }
        let pool = self.move_pool();
        if let Some(editor) = &mut self.editor {
            match editor.show(ctx, &mut self.sprites, pool.as_deref()) {
                EditorAction::None => {}
                EditorAction::Cancel => self.editor = None,
                EditorAction::SelectArea(kind) => action = Some(BattleAction::SelectArea(kind)),
                EditorAction::OpenLearnable(query) => {
                    if let Some(pool) = &pool {
                        let team: HashSet<PokemonId> = editor.team().members.iter().map(|m| m.pokemon).collect();
                        self.learnable = Some(LearnableMoves::new(pool, &self.ruleset, self.language, team, &query));
                    }
                }
                EditorAction::Save(saved) => {
                    self.declined = self.declined_after_edit(&saved);
                    let mut settings = store.game(&self.game.id);
                    settings.set_team(&saved);
                    settings.set_declined_evolutions(&self.declined);
                    if let Err(e) = store.save_game(&self.game.id, &settings) {
                        self.status = e;
                    }
                    self.use_team(saved);
                    self.editor = None;
                }
            }
        }
        if let Some(learnable) = &mut self.learnable
            && !learnable.show(ctx, &self.ruleset, self.language) {
                self.learnable = None;
            }
        if let Some(textures) = &self.preview {
            let mut open = true;
            let mut save = false;
            egui::Window::new(tr("Capture preview")).open(&mut open).default_size([520.0, 420.0]).vscroll(true).show(ctx, |ui| {
                if textures.is_empty() {
                    ui.label(tr("Nothing captured yet: the first scan has not finished."));
                }
                ui.label(
                    RichText::new(
                        tr("What the last scan captured, one image per area. Black parts are PokeSight's own window, \
                         which is never read: keep it off the game."),
                    )
                    .color(theme::MUTED),
                );
                for (i, texture) in textures.iter().enumerate() {
                    if let Some(caption) = self.capture_captions.get(i) {
                        ui.label(RichText::new(caption).strong());
                    }
                    let size = texture.resolution_vec2();
                    let scale = (ui.available_width() / size.x).min(1.0);
                    ui.image((texture.id(), size * scale));
                }
                if !textures.is_empty() && ui.button(tr("Save images")).clicked() {
                    save = true;
                }
                if let Some(message) = &self.preview_message {
                    ui.label(message);
                }
            });
            if save {
                self.preview_message = Some(save_captures(&self.preview_captures));
            }
            if !open {
                self.preview = None;
            }
        }
        action
    }
}

/// "Opponent's area: 520 × 150 at (870, 70)", one per area in the order the monitor captures them.
fn capture_captions(settings: &SessionSettings) -> Vec<String> {
    let opponents = settings.regions.iter().map(|r| {
        let area = r.to_string();
        if settings.whole_screen {
            trf("Whole screen (no area selected): {area}", &[("area", &area)])
        } else {
            trf("Opponents' area: {area}", &[("area", &area)])
        }
    });
    let own = settings.own_regions.iter().map(|r| trf("Your area: {area}", &[("area", &r.to_string())]));
    opponents.chain(own).collect()
}

/// Writes the captures as PNG files into the data folder; the message says where.
fn save_captures(captures: &[RgbImage]) -> String {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let dir: PathBuf = crate::settings::local_data_dir().join("captures");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return trf("Cannot save: {error}", &[("error", &e.to_string())]);
    }
    for (i, image) in captures.iter().enumerate() {
        if let Err(e) = image.save_png(&dir.join(format!("capture-{stamp}-{}.png", i + 1))) {
            return trf("Cannot save: {error}", &[("error", &e.to_string())]);
        }
    }
    let _ = open::that(&dir);
    trf("Saved to {folder}", &[("folder", &dir.display().to_string())])
}

/// What the own name boxes may show of the team: its species, or a member's nickname.
fn own_names(team: &Team) -> Preferred {
    Preferred { species: team.species().into_iter().collect(), nicknames: team.nicknames().into_iter().collect() }
}

impl Drop for BattleView {
    fn drop(&mut self) {
        self.stop();
    }
}
