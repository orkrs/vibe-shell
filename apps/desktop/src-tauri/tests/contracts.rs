//! T23: контрактные проверки **конфигурации** APP — то, что нельзя проверить
//! вызовом функции, но что проверяет приёмку (ADR-0003, §4.9):
//!
//! * `tauri.conf.json` парсится, `frontendDist` существует, CSP закрывает внешние origin'ы;
//! * в capabilities нет ни одного разрешения `shell`/`fs`/`process`/`http`;
//! * в исходниках и `Cargo.toml` нет `tauri-plugin-{shell,fs,process,http}`
//!   и `shell:allow-execute`;
//! * набор команд в исходнике совпадает с §4.9 и с `invoke_handler`;
//! * имена событий — ровно пять из §4.9 и допустимы для Tauri 2.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use vs_app::commands::COMMAND_NAMES;
use vs_app::events::EventName;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("не читается {}: {err}", path.display()))
}

fn conf() -> Value {
    let raw = read(&root().join("tauri.conf.json"));
    serde_json::from_str(&raw).expect("tauri.conf.json — валидный JSON")
}

/// Все `.json` в capabilities/ + сам `tauri.conf.json` + `Cargo.toml` + `src/**`.
fn app_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in ["tauri.conf.json", "Cargo.toml"] {
        files.push(root().join(entry));
    }
    let caps = root().join("capabilities");
    for entry in fs::read_dir(&caps).expect("capabilities/") {
        let entry = entry.expect("dir entry");
        if entry.path().extension().and_then(|e| e.to_str()) == Some("json") {
            files.push(entry.path());
        }
    }
    let src = root().join("src");
    for entry in fs::read_dir(&src).expect("src/") {
        let entry = entry.expect("dir entry");
        if entry.path().extension().and_then(|e| e.to_str()) == Some("rs") {
            files.push(entry.path());
        }
    }
    files
}

#[test]
fn tauri_config_is_minimal_and_buildable() {
    let conf = conf();
    assert_eq!(conf["identifier"], "dev.vibe-shell.desktop");
    assert_eq!(conf["productName"], "vibe-shell");

    // frontendDist обязан существовать: иначе tauri-codegen не соберёт крейт.
    let dist = conf["build"]["frontendDist"]
        .as_str()
        .expect("build.frontendDist");
    assert!(
        root().join(dist).is_dir(),
        "frontendDist {dist} не существует относительно src-tauri"
    );
    assert!(
        root().join(dist).join("index.html").is_file(),
        "в frontendDist нет index.html"
    );

    // devUrl — только для dev-сборки (внутри build), не в app.
    assert!(conf["build"]["devUrl"].is_string(), "нет build.devUrl");
    assert!(
        conf["app"].get("devUrl").is_none(),
        "devUrl не должен жить в app"
    );

    // Ровно одно окно с меткой main — на неё ссылается capability.
    let windows = conf["app"]["windows"]
        .as_array()
        .expect("app.windows — массив");
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["label"], "main");
}

#[test]
fn csp_closes_external_origins() {
    let csp = conf()["app"]["security"]["csp"]
        .as_str()
        .expect("app.security.csp — строка")
        .to_string();
    for required in [
        "default-src 'self'",
        "script-src 'self'",
        "object-src 'none'",
        "base-uri 'none'",
        "form-action 'none'",
        "frame-ancestors 'none'",
    ] {
        assert!(
            csp.contains(required),
            "CSP без директивы `{required}`: {csp}"
        );
    }
    assert!(
        !csp.contains("unsafe-eval"),
        "CSP не должен разрешать eval: {csp}"
    );
    assert!(
        !csp.contains("https://"),
        "CSP не должен ссылаться наружу: {csp}"
    );
    // Единственные http-источники, которые нужны Tauri, — его собственные хосты.
    assert!(
        csp.contains("http://ipc.localhost"),
        "CSP не разрешает IPC Tauri: {csp}"
    );
    for token in csp.split_whitespace() {
        if let Some((scheme, host)) = token.split_once("://") {
            let host = host.trim_end_matches(';');
            match scheme {
                "http" => assert!(
                    host == "ipc.localhost" || host == "asset.localhost",
                    "CSP разрешает посторонний http-источник: {token}"
                ),
                "https" => panic!("CSP разрешает https-источник: {token}"),
                _ => {}
            }
        }
    }
    // `*` как источник запрещён: ни `default-src *`, ни `connect-src *`.
    for directive in csp.split(';') {
        for token in directive.split_whitespace().skip(1) {
            assert_ne!(token, "*", "CSP разрешает любой origin: {csp}");
        }
    }
}

#[test]
fn capabilities_grant_only_core_permissions() {
    let caps_dir = root().join("capabilities");
    let mut seen = 0;
    for entry in fs::read_dir(&caps_dir).expect("capabilities/") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        seen += 1;
        let raw = read(&path);
        let json: Value = serde_json::from_str(&raw).expect("capability — валидный JSON");
        assert_eq!(json["identifier"], "default");
        assert_eq!(json["windows"][0], "main");
        let permissions = json["permissions"]
            .as_array()
            .expect("permissions — массив");
        assert!(!permissions.is_empty(), "пустой набор разрешений");
        for permission in permissions {
            let name = permission
                .as_str()
                .or_else(|| permission["identifier"].as_str())
                .expect("permission — строка или объект с identifier");
            assert!(
                name.starts_with("core:"),
                "разрешено вне core-набора: {name} (ADR-0003)"
            );
            for forbidden in ["shell", "fs", "process", "http"] {
                assert!(
                    !name.split(':').next().unwrap_or_default().eq(forbidden),
                    "запрещённое разрешение {name}"
                );
            }
        }
    }
    assert_eq!(seen, 1, "ожидался ровно один файл capabilities");
}

#[test]
fn no_shell_plugin_and_no_execute_permission_anywhere() {
    let banned = [
        ["tauri-plugin-", "shell"].concat(),
        ["tauri-plugin-", "fs"].concat(),
        ["tauri-plugin-", "process"].concat(),
        ["tauri-plugin-", "http"].concat(),
        ["shell:", "allow-execute"].concat(),
        ["shell:", "default"].concat(),
        ["fs:", "default"].concat(),
    ];
    for path in app_files() {
        let is_rs = path.extension().and_then(|e| e.to_str()) == Some("rs");
        let is_toml = path.extension().and_then(|e| e.to_str()) == Some("toml");
        for line in read(&path).lines() {
            let code = line.trim_start();
            // Комментарии объясняют запрет — это не подключение плагина.
            if (is_rs || is_toml) && (code.starts_with("//") || code.starts_with('#')) {
                continue;
            }
            for needle in &banned {
                assert!(
                    !line.contains(needle.as_str()),
                    "в {} найдено запрещённое `{needle}` (ADR-0003): {line}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn cargo_manifest_declares_contract_dependencies_only() {
    let manifest = read(&root().join("Cargo.toml"));
    for required in [
        "vs-core.workspace = true",
        "vs-model.workspace = true",
        // Версия tauri централизована в корневом [workspace.dependencies] (docs/13 E3).
        "tauri.workspace = true",
    ] {
        assert!(manifest.contains(required), "в Cargo.toml нет `{required}`");
    }
    assert!(manifest.contains("name = \"vs-app\""));
}

#[test]
fn command_set_matches_contract_section_4_9() {
    let source = read(&root().join("src/commands.rs"));
    let attr = ["#[tauri", "::command(rename_all"].concat();
    let annotated = source
        .lines()
        .filter(|line| line.trim_start().starts_with(&attr))
        .count();
    assert_eq!(
        annotated,
        COMMAND_NAMES.len(),
        "число #[tauri::command] ({annotated}) != списку §4.9 ({})",
        COMMAND_NAMES.len()
    );
    for name in COMMAND_NAMES {
        assert!(
            source.contains(&format!("pub async fn {name}(")),
            "нет команды {name}"
        );
    }
    // Аргументы на проводе — camelCase (решение ARCH §11 п.5: `sessionId`, `tabId`),
    // у каждой команды атрибут с этим правилом, doc-комментарии не в счёт.
    let camel = source
        .lines()
        .filter(|line| line.trim_start().starts_with(&attr) && line.contains("camelCase"))
        .count();
    assert_eq!(camel, COMMAND_NAMES.len(), "часть команд без camelCase");

    let lib = read(&root().join("src/lib.rs"));
    for name in COMMAND_NAMES {
        assert!(
            lib.contains(&format!("commands::{name},")),
            "команда {name} не подключена в invoke_handler"
        );
    }
}

#[test]
fn event_names_match_contract_section_4_9() {
    // Пять имён из §4.9 + `vs://problem`: `AppEvent::Problem` есть в §4.8, а имени
    // для него в §4.9 нет — молча терять проблему нельзя (NEED-CHANGE в отчёте T23).
    let expected = [
        "vs://board",
        "vs://status",
        "vs://health",
        "vs://exit",
        "vs://subagents",
        "vs://problem",
    ];
    assert_eq!(EventName::ALL.len(), expected.len());
    for (actual, want) in EventName::ALL.iter().zip(expected) {
        assert_eq!(actual.as_str(), want);
        assert!(vs_app::events::is_valid_event_name(actual.as_str()));
    }
}

#[test]
fn no_todo_or_unimplemented_in_app_sources() {
    // Иглы собираются из частей: иначе тест находит собственное перечисление
    // запретов в документации модуля.
    let banned = [
        ["todo", "!("].concat(),
        ["unimplemented", "!("].concat(),
        ["dbg", "!("].concat(),
    ];
    for path in app_files() {
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        for line in read(&path).lines() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue; // документация перечислять запреты может
            }
            for needle in &banned {
                assert!(
                    !line.contains(needle.as_str()),
                    "в {} остался `{needle}` (§10.6): {line}",
                    path.display()
                );
            }
        }
    }
}
