//! The settings window (interface language, what the cards show, updates) and the update bar at the bottom.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use egui::{RichText, Ui};

use super::theme;
use crate::i18n::{UiLanguage, tr, trf};
use crate::settings::{DisplaySettings, SettingsStore};
use crate::update::{self, Release};

/// Where the update stands; shared with the threads that check and download.
#[derive(Debug, Clone, Default)]
pub enum UpdateState {
    #[default]
    None,
    /// A newer version exists; not downloaded (automatic updates off, or this build cannot replace itself).
    Available(Release),
    Downloading(Release, Arc<AtomicU64>),
    /// The new exe is in place: a restart starts it.
    Installed(Release),
    Failed(Release, String),
}

pub type SharedUpdate = Arc<Mutex<UpdateState>>;

fn set(state: &SharedUpdate, value: UpdateState, ctx: &egui::Context) {
    *state.lock().unwrap_or_else(|e| e.into_inner()) = value;
    ctx.request_repaint();
}

/// Checks for a newer version in the background and, if `install` is set, installs it right away.
pub fn check(state: SharedUpdate, ctx: egui::Context, install: bool) {
    update::remove_leftovers();
    let _ = std::thread::Builder::new().name("update-check".into()).spawn(move || {
        if let Some(release) = update::newer_than(update::current_version()) {
            if install && update::can_install() {
                download(&state, &ctx, release);
            } else {
                set(&state, UpdateState::Available(release), &ctx);
            }
        }
    });
}

/// Downloads and installs `release`; blocks.
fn download(state: &SharedUpdate, ctx: &egui::Context, release: Release) {
    let received = Arc::new(AtomicU64::new(0));
    set(state, UpdateState::Downloading(release.clone(), received.clone()), ctx);
    // Repaint now and then so the progress moves.
    let ticker = {
        let (state, ctx) = (state.clone(), ctx.clone());
        move || {
            while matches!(*state.lock().unwrap_or_else(|e| e.into_inner()), UpdateState::Downloading(..)) {
                ctx.request_repaint();
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
    };
    let _ = std::thread::Builder::new().name("update-progress".into()).spawn(ticker);
    let outcome = match update::download_and_install(&release, &received) {
        Ok(()) => UpdateState::Installed(release),
        Err(e) => {
            log::warn!("Update failed: {e}");
            UpdateState::Failed(release, e)
        }
    };
    set(state, outcome, ctx);
}

fn start_download(state: &SharedUpdate, ctx: &egui::Context, release: Release) {
    let (state, ctx) = (state.clone(), ctx.clone());
    let _ = std::thread::Builder::new().name("update-download".into()).spawn(move || download(&state, &ctx, release));
}

/// Asks once per start whether to update, as soon as a newer version is found (`asked` is then set). "Not now" leaves
/// the offer in the bar at the bottom.
pub fn update_prompt(ctx: &egui::Context, state: &SharedUpdate, asked: &mut bool) {
    if *asked {
        return;
    }
    let UpdateState::Available(release) = state.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return;
    };
    egui::Modal::new(egui::Id::unique("update-prompt")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        ui.label(RichText::new(tr("New version")).size(20.0).strong());
        ui.label(trf(
            "PokeSight {version} is available (you have {current}). Do you want to update?",
            &[("version", &release.version), ("current", update::current_version())],
        ));
        if !release.notes.is_empty() {
            ui.add_space(4.0);
            theme::section_title(ui, tr("WHAT'S NEW"));
            ui.label(&release.notes);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let label = if update::can_install() { tr("Update") } else { tr("Download") };
            if ui.add(theme::accent_button(label)).clicked() {
                *asked = true;
                if update::can_install() {
                    start_download(state, ctx, release.clone());
                } else {
                    let _ = open::that(update::page_url());
                }
            }
            if ui.button(tr("Not now")).clicked() {
                *asked = true;
            }
        });
    });
}

/// The bar at the bottom while there is something to say about an update.
pub fn update_bar(ui: &mut Ui, state: &SharedUpdate) {
    let current = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if matches!(current, UpdateState::None) {
        return;
    }
    let ctx = ui.ctx().clone();
    egui::Panel::bottom("update-bar").frame(egui::Frame::new().fill(theme::TITLE_BAR).inner_margin(8)).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| match &current {
            UpdateState::None => {}
            UpdateState::Available(release) => {
                ui.label(trf("PokeSight {version} is available", &[("version", &release.version)]));
                notes(ui, release);
                if update::can_install() {
                    if ui.add(theme::accent_button(tr("Update now"))).clicked() {
                        start_download(state, &ctx, release.clone());
                    }
                } else if ui.add(theme::accent_button(tr("Download"))).clicked() {
                    let _ = open::that(update::page_url());
                }
            }
            UpdateState::Downloading(release, received) => {
                let fraction = received.load(Ordering::Relaxed) as f32 / release.size.max(1) as f32;
                ui.label(trf("Downloading PokeSight {version}…", &[("version", &release.version)]));
                ui.add(egui::ProgressBar::new(fraction.min(1.0)).desired_width(160.0).show_percentage());
            }
            UpdateState::Installed(release) => {
                ui.label(
                    RichText::new(trf("PokeSight {version} is installed: restart to use it", &[("version", &release.version)]))
                        .color(theme::GOOD),
                );
                notes(ui, release);
                if ui.add(theme::accent_button(tr("Restart now"))).clicked() {
                    match update::restart() {
                        Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                        Err(e) => set(state, UpdateState::Failed(release.clone(), e), &ctx),
                    }
                }
            }
            UpdateState::Failed(release, error) => {
                ui.label(
                    RichText::new(trf("The update to {version} failed: {error}", &[("version", &release.version), ("error", &crate::i18n::tr_message(error))]))
                        .color(theme::DANGER_TEXT),
                );
                if update::can_install() && ui.button(tr("Try again")).clicked() {
                    start_download(state, &ctx, release.clone());
                }
                if ui.button(tr("Download by hand")).clicked() {
                    let _ = open::that(update::page_url());
                }
            }
        });
    });
}

fn notes(ui: &mut Ui, release: &Release) {
    if !release.notes.is_empty() {
        ui.label(RichText::new(tr("What's new")).color(theme::MUTED).underline()).on_hover_text(&release.notes);
    }
}

/// The settings window; changes are saved right away. `display` is the app's copy of the card settings.
pub fn window(ctx: &egui::Context, open: &mut bool, store: &SettingsStore, display: &mut DisplaySettings, error: &mut Option<String>) {
    let mut app = store.app();
    let before = app.clone();
    egui::Window::new(tr("Settings")).open(open).collapsible(false).resizable(false).default_width(340.0).pivot(egui::Align2::CENTER_TOP).default_pos(ctx.content_rect().center_top() + egui::vec2(0.0, 60.0)).show(ctx, |ui| {
        theme::section_title(ui, tr("INTERFACE"));
        let mut interface = crate::i18n::language();
        egui::ComboBox::from_id_salt("interface-language").width(200.0).selected_text(interface.display_name()).show_ui(ui, |ui| {
            for l in UiLanguage::ALL {
                ui.selectable_value(&mut interface, l, l.display_name());
            }
        });
        if interface != crate::i18n::language() {
            crate::i18n::set_language(interface);
            app.interface_language = Some(interface);
        }
        ui.add_space(8.0);
        theme::section_title(ui, tr("OPPONENT CARDS"));
        let d = &mut app.display;
        ui.checkbox(&mut d.warnings, tr("Warnings about your Pokémon on the field"));
        ui.checkbox(&mut d.best_moves, tr("Your best moves"));
        ui.checkbox(&mut d.switch_ins, tr("Best switch-ins"));
        ui.checkbox(&mut d.weaknesses, tr("Weaknesses (super effective)"));
        ui.checkbox(&mut d.resistances, tr("Resistances and immunities"));
        ui.checkbox(&mut d.base_stats, tr("Base stats"));
        ui.add_space(8.0);
        theme::section_title(ui, tr("UPDATES"));
        let mut check = app.checks_for_updates();
        if ui.checkbox(&mut check, tr("Look for a new version on start")).changed() {
            app.update_check = Some(check);
        }
        let mut install = app.installs_updates();
        let response = ui.add_enabled(check && update::can_install(), egui::Checkbox::new(&mut install, tr("Install it by itself")));
        if response.on_hover_text(tr("Downloads the new version in the background without asking; it starts with the next restart")).changed() {
            app.auto_update = Some(install);
        }
        ui.label(
            RichText::new(trf("Version {version}", &[("version", update::current_version())])).color(theme::MUTED).size(12.0),
        );
        if let Some(times) = crate::startup::times() {
            let seconds = |d: std::time::Duration| format!("{:.2}", d.as_secs_f64());
            let text = match times.before_main {
                Some(before) => trf(
                    "Started in {total} s: Windows {windows} s, PokeSight {app} s",
                    &[("total", &seconds(before + times.app)), ("windows", &seconds(before)), ("app", &seconds(times.app))],
                ),
                None => trf("Started in {app} s", &[("app", &seconds(times.app))]),
            };
            ui.label(RichText::new(text).color(theme::MUTED).size(12.0)).on_hover_text(tr(
                "Windows: loading the program, which its virus scanner checks first; slow the first time after an \
                 update. PokeSight: from then on until the window is shown. Time the virus scanner spends before the \
                 program is created is not counted.",
            ));
        }
    });
    if app != before {
        *display = app.display;
        if let Err(e) = store.save_app(&app) {
            *error = Some(e);
        }
    }
}
