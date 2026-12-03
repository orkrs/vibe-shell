//! Сборочный скрипт APP: `tauri-build` проверяет `tauri.conf.json` (CSP, capabilities)
//! и генерирует контекст приложения. Своей логики здесь нет.
fn main() {
    tauri_build::build();
}
