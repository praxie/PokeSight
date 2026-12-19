// No console window on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    pokesight::startup::mark_main();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    pokesight::ui::run()
}
