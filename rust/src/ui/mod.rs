//! The desktop app (egui): the start screen, the battle view and their windows.

mod area;
mod battle_view;
mod board;
mod card;
mod learnable;
mod preferences;
mod sprites;
mod start;
mod team;
pub mod theme;
mod widgets;

use crate::i18n::trf;

use area::{AreaSelector, Outcome};
use battle_view::{BattleAction, BattleView};
use start::{AreaKind, StartAction, StartView};

use crate::settings::{DisplaySettings, SettingsStore, WindowBounds};
use preferences::SharedUpdate;

enum Screen {
    Start(StartView),
    Battle(Box<BattleView>),
}

struct PokeSightApp {
    store: SettingsStore,
    screen: Screen,
    /// The area being selected and the screen it is for.
    selecting: Option<(AreaKind, AreaSelector)>,
    update: SharedUpdate,
    settings_open: bool,
    /// The user answered the update question this run.
    update_asked: bool,
    display: DisplaySettings,
    error: Option<String>,
    /// The window's last normal bounds, saved on exit.
    window: Option<WindowBounds>,
}

impl PokeSightApp {
    fn new(cc: &eframe::CreationContext<'_>, store: SettingsStore) -> PokeSightApp {
        theme::install(&cc.egui_ctx);
        crate::i18n::set_language(store.app().interface_language.unwrap_or_else(crate::i18n::UiLanguage::of_system));
        let update = SharedUpdate::default();
        let app = store.app();
        if app.checks_for_updates() {
            preferences::check(update.clone(), cc.egui_ctx.clone(), app.installs_updates());
        }
        let (screen, error) = match crate::game::load_catalog() {
            Ok(games) => (Screen::Start(StartView::new(games, &store)), None),
            Err(e) => (Screen::Start(StartView::new(Vec::new(), &store)), Some(trf("Cannot load the game list: {error}", &[("error", &e)]))),
        };
        PokeSightApp { window: app.window, display: app.display, store, screen, selecting: None, update, settings_open: false, update_asked: false, error }
    }

    fn show_start(&mut self, ctx: &egui::Context) {
        if let Screen::Battle(view) = &mut self.screen {
            if view.borderless() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(theme::MIN_WIDTH, theme::MIN_HEIGHT)));
        }
        match crate::game::load_catalog() {
            Ok(games) => self.screen = Screen::Start(StartView::new(games, &self.store)),
            Err(e) => self.error = Some(trf("Cannot load the game list: {error}", &[("error", &e)])),
        }
    }

    fn remember_window(&mut self, ctx: &egui::Context) {
        let (outer, maximized) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().maximized.unwrap_or(false)));
        let borderless = matches!(&self.screen, Screen::Battle(v) if v.borderless());
        if let Some(rect) = outer.filter(|_| !maximized && !borderless) {
            self.window = Some(WindowBounds {
                x: rect.min.x as f64,
                y: rect.min.y as f64,
                width: rect.width() as f64,
                height: rect.height() as f64,
                maximized: false,
            });
        } else if maximized
            && let Some(w) = &mut self.window {
                w.maximized = true;
            }
    }
}

impl eframe::App for PokeSightApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        crate::startup::mark_shown();
        self.remember_window(&ctx);
        if let Some((kind, selector)) = &mut self.selecting {
            let kind = *kind;
            match selector.show(&ctx) {
                Outcome::Open => {}
                Outcome::Cancelled => self.selecting = None,
                Outcome::Selected(region) => {
                    self.selecting = None;
                    match &mut self.screen {
                        Screen::Start(view) => view.set_area(&self.store, kind, Some(region)),
                        Screen::Battle(view) => view.set_area(&self.store, kind, region),
                    }
                }
            }
        }
        if !matches!(&self.screen, Screen::Battle(v) if v.borderless()) {
            preferences::update_bar(ui, &self.update);
        }
        let mut select = None;
        match &mut self.screen {
            Screen::Start(view) => match view.ui(ui, &self.store) {
                StartAction::None => {}
                StartAction::SelectArea(kind) => select = Some(kind),
                StartAction::OpenSettings => self.settings_open = true,
                StartAction::Start(settings) => {
                    let name = settings.game.name.clone();
                    match BattleView::start(settings, &self.store, &ctx) {
                        Ok(view) => self.screen = Screen::Battle(Box::new(view)),
                        Err(e) => self.error = Some(trf("Cannot start {game}: {error}", &[("game", &name), ("error", &e)])),
                    }
                }
            },
            Screen::Battle(view) => match view.ui(ui, &self.store, &self.display) {
                BattleAction::None => {}
                BattleAction::OpenSettings => self.settings_open = true,
                BattleAction::SelectArea(kind) => select = Some(kind),
                BattleAction::Back => self.show_start(&ctx),
            },
        }
        if let Some(kind) = select {
            self.selecting = Some((kind, AreaSelector::new(kind.instruction(), ctx.pixels_per_point())));
        }
        preferences::update_prompt(&ctx, &self.update, &mut self.update_asked);
        if self.settings_open {
            preferences::window(&ctx, &mut self.settings_open, &self.store, &mut self.display, &mut self.error);
        }
        if let Some(error) = self.error.clone() {
            let mut open = true;
            egui::Window::new("PokeSight").collapsible(false).resizable(false).open(&mut open).show(&ctx, |ui| {
                ui.label(error);
            });
            if !open {
                self.error = None;
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Screen::Battle(view) = &mut self.screen {
            view.stop(); // saves the learned letters a last time
        }
        if let Some(window) = self.window {
            let mut app = self.store.app();
            app.window = Some(window);
            if let Err(e) = self.store.save_app(&app) {
                log::warn!("Could not save the window position: {e}");
            }
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::SURFACE_0.to_normalized_gamma_f32()
    }
}

/// A saved window position counts if enough of the window would be on some screen.
fn restore_window(builder: egui::ViewportBuilder, saved: Option<WindowBounds>) -> egui::ViewportBuilder {
    let Some(w) = saved else {
        return builder;
    };
    if w.width < theme::MIN_WIDTH as f64 || w.height < theme::MIN_HEIGHT as f64 {
        return builder;
    }
    let visible = xcap::Monitor::all().ok().is_some_and(|monitors| {
        monitors.iter().any(|m| {
            let (Ok(x), Ok(y), Ok(mw), Ok(mh)) = (m.x(), m.y(), m.width(), m.height()) else {
                return false;
            };
            let overlap_x = (w.x + w.width).min((x + mw as i32) as f64) - w.x.max(x as f64);
            let overlap_y = (w.y + w.height).min((y + mh as i32) as f64) - w.y.max(y as f64);
            overlap_x >= 120.0 && overlap_y >= 60.0
        })
    });
    let builder = builder.with_inner_size([w.width as f32, w.height as f32]).with_maximized(w.maximized);
    if visible { builder.with_position([w.x as f32, w.y as f32]) } else { builder }
}

pub fn run() -> eframe::Result {
    let store = SettingsStore::open_default();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("PokeSight")
        .with_app_id("pokesight")
        .with_inner_size([theme::DEFAULT_WIDTH, theme::DEFAULT_HEIGHT])
        .with_min_inner_size([theme::MIN_WIDTH, theme::MIN_HEIGHT]);
    if let Some(icon) = crate::resources::bytes("ui/icons/pokesight-256.png").and_then(|b| eframe::icon_data::from_png_bytes(b).ok()) {
        viewport = viewport.with_icon(icon);
    }
    viewport = restore_window(viewport, store.app().window);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("PokeSight", options, Box::new(|cc| Ok(Box::new(PokeSightApp::new(cc, store)))))
}
