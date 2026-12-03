//! Точка входа бинаря `vibe-shell`. Вся сборка приложения — в библиотеке `vs_app`.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

fn main() {
    if let Err(err) = vs_app::run() {
        eprintln!("vibe-shell: {err}");
        std::process::exit(1);
    }
}
