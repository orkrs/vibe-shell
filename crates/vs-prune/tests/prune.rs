//! Интеграционные тесты движка урезания (шаг 5 MVP).
//!
//! Фикстуры собираются в tempdir по реальному формату стора Vibe 3.2.1
//! (разведка docs/14-mvp-plan.md): CURRENT → generations/<gen>/manifest.json,
//! checkpoint.chunks → chunks/<sha256>.json с массивом записей
//! {message, source, turn_id, turn_index}. Живой пример структуры —
//! ~/.vibe/logs/session/unified/<закрытый id>/ (только чтение).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};
use vs_prune::{
    copy_session_tree, plan_prune, prune, restore, PruneError, PruneOpts, DEFAULT_KEEP_TURNS,
    STUB_PREFIX, SUPPORTED_STORE_FORMAT_MINOR,
};

// ---------------------------------------------------------------------------
// Инфраструктура тестов: tempdir (как принято в репо, без внешних крейтов)
// ---------------------------------------------------------------------------

/// Временный каталог, удаляемый вместе с тестом (каждый тест — свой).
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("vs-prune-test-{}-{tag}-{n}", std::process::id()));
        if path.exists() {
            let _ = std::fs::remove_dir_all(&path);
        }
        std::fs::create_dir_all(&path).expect("создать временный каталог");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Запись транскрипта: {message, source: "history", turn_id, turn_index}.
/// `role` — только для читаемости вызовов (роль живёт в message).
fn entry(_role: &str, turn: &str, turn_index: u64, message: Value) -> Value {
    json!({
        "message": message,
        "source": "history",
        "turn_id": turn,
        "turn_index": turn_index,
    })
}

/// tool-запись с текстовым content — типовая форма стора.
fn tool_entry(turn: &str, turn_index: u64, name: &str, call_id: &str, output: &str) -> Value {
    entry(
        "tool",
        turn,
        turn_index,
        json!({
            "content": [{"text": output, "type": "text"}],
            "name": name,
            "outcome": "success",
            "role": "tool",
            "tool_call_id": call_id,
        }),
    )
}

// ---------------------------------------------------------------------------
// Фикстура-конструктор закрытой сессии по реальному формату
// ---------------------------------------------------------------------------

struct Fixture {
    /// Корень сессий (содержит unified/<id> и active/).
    root: PathBuf,
    session_dir: PathBuf,
    /// Тела чанков по digest (для проверок «что было»).
    chunk_bodies: HashMap<String, Vec<u8>>,
    /// Digest чанка хода 1 (в тестах подменяется именно он).
    #[allow(dead_code)]
    digest_a: String,
    /// Digest чанка ходов 2–3.
    digest_b: String,
}

/// Каноническая сериализация в тестах: ключи отсортированы, компактно, UTF-8.
fn canonical(value: &Value) -> Vec<u8> {
    fn write(value: &Value, out: &mut Vec<u8>) {
        match value {
            Value::Array(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    write(item, out);
                }
                out.push(b']');
            }
            Value::Object(map) => {
                let mut keys: Vec<&str> = map.keys().map(|k| k.as_str()).collect();
                keys.sort_unstable();
                out.push(b'{');
                for (i, key) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    out.extend_from_slice(serde_json::to_string(key).unwrap().as_bytes());
                    out.push(b':');
                    write(&map[*key], out);
                }
                out.push(b'}');
            }
            leaf => out.extend_from_slice(serde_json::to_string(leaf).unwrap().as_bytes()),
        }
    }
    let mut out = Vec::new();
    write(value, &mut out);
    out
}

fn digest_of(body: &[u8]) -> String {
    hex(sha256(body))
}

/// Независимый от крейта sha256 нельзя взять из std — дублируем алгоритм
/// нельзя (тест потеряет смысл), поэтому используем команду sha256sum нельзя.
/// Берём реализацию из модуля ниже: она сверена векторами NIST.
fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    let mut w = [0u32; 64];
    for block in padded.as_chunks::<64>().0 {
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
            state[0], state[1], state[2], state[3], state[4], state[5], state[6], state[7],
        );
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }
    state
        .iter()
        .flat_map(|w| w.to_be_bytes())
        .collect::<Vec<u8>>()
        .try_into()
        .unwrap()
}

fn hex(bytes: [u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Пишет документ стора: каноническое тело + `\n`, права 0600.
fn write_doc(path: &Path, value: &Value) -> Vec<u8> {
    let body = canonical(value);
    let mut file = body.clone();
    file.push(b'\n');
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, &file).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    body
}

/// Собирает закрытую quiescent-сессию по реальному формату стора.
///
/// Транскрипт: 3 хода, в каждом user → assistant(tool_call) → tool(большой
/// вывод). Ход 1 — в чанке A, ходы 2–3 — в чанке B (проверка разреза хода
/// по чанкам не нужна, а вот несколько чанков — нужна).
fn build_session(tmp: &TempDir) -> Fixture {
    let session_id = "1956e13d-3f47-3afa-d417-fb27823e253f";
    let root = tmp.path().join("session");
    let session_dir = root.join("unified").join(session_id);
    let generation = "0000000000000001";
    let gen_dir = session_dir.join("generations").join(generation);
    std::fs::create_dir_all(root.join("active")).unwrap();

    let big_output = "x".repeat(2000);
    let tool_a = tool_entry("turn-1", 0, "read_file", "call-a", &big_output);
    let tool_b = tool_entry("turn-2", 0, "bash", "call-b", &big_output);
    let tool_c = tool_entry("turn-3", 0, "bash", "call-c", &big_output);
    let chunk_a_body = canonical(&Value::Array(vec![
        entry(
            "user",
            "turn-1",
            0,
            json!({"content": "прочитай файл", "role": "user"}),
        ),
        entry(
            "assistant",
            "turn-1",
            0,
            json!({
                "content": [{"text": "смотрю", "type": "text"}],
                "role": "assistant",
                "tool_calls": [{"id": "call-a", "function": {"arguments": "{\"path\":\"/x\"}", "name": "read_file"}, "type": "function"}],
            }),
        ),
        tool_a,
    ]));
    let chunk_b_body = canonical(&Value::Array(vec![
        entry(
            "user",
            "turn-2",
            0,
            json!({"content": "запусти тесты", "role": "user"}),
        ),
        entry(
            "assistant",
            "turn-2",
            0,
            json!({
                "content": [{"text": "запускаю", "type": "text"}],
                "role": "assistant",
                "tool_calls": [{"id": "call-b", "function": {"arguments": "{}", "name": "bash"}, "type": "function"}],
            }),
        ),
        tool_b,
        entry(
            "user",
            "turn-3",
            0,
            json!({"content": "ещё раз", "role": "user"}),
        ),
        entry(
            "assistant",
            "turn-3",
            0,
            json!({
                "content": [{"text": "готово", "type": "text"}],
                "role": "assistant",
                "tool_calls": [{"id": "call-c", "function": {"arguments": "{}", "name": "bash"}, "type": "function"}],
            }),
        ),
        tool_c,
    ]));

    let mut chunk_bodies = HashMap::new();
    for (body, _) in [(&chunk_a_body, "a"), (&chunk_b_body, "b")] {
        let digest = digest_of(body);
        let path = session_dir.join("chunks").join(format!("{digest}.json"));
        let mut file = body.clone();
        file.push(b'\n');
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &file).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        chunk_bodies.insert(digest, body.clone());
    }
    let digest_a = digest_of(&chunk_a_body);
    let digest_b = digest_of(&chunk_b_body);

    // Документы поколения: checkpoint/runtime/projection (минимальные,
    // но реалистичные по структуре).
    let checkpoint = json!({"checkpoint_version": 1, "context": {"messages": []}});
    let runtime_state = json!({
        "identity": {
            "depth": 0,
            "kind": "root",
            "parent_session_id": Value::Null,
            "root_session_id": session_id,
            "session_id": session_id,
        },
        "runtime_state_version": 1,
        "session_id": session_id,
        "snapshot_sequence": 1,
    });
    let projection_state = json!({"projection_state_version": 1, "snapshot_sequence": 1});
    let checkpoint_body = write_doc(&gen_dir.join("checkpoint.json"), &checkpoint);
    let runtime_body = write_doc(&gen_dir.join("runtime-state.json"), &runtime_state);
    let projection_body = write_doc(&gen_dir.join("projection-state.json"), &projection_state);

    // Recovery-сегмент: пустой файл (признак закрытой сессии).
    std::fs::create_dir_all(session_dir.join("journal")).unwrap();
    std::fs::write(session_dir.join("journal/0000000000000002.jsonl"), b"").unwrap();

    let manifest = json!({
        "checkpoint": {
            "checkpoint_version": 1,
            "chunks": [digest_a.clone(), digest_b.clone()],
            "path": "checkpoint.json",
            "sha256": digest_of(&checkpoint_body),
        },
        "created_at": "2026-12-05T10:00:00.000Z",
        "execution_state": "quiescent",
        "generation": generation,
        "interop_export": Value::Null,
        "manifest_version": 1,
        "projection_state": {
            "chunks": [],
            "path": "projection-state.json",
            "sha256": digest_of(&projection_body),
        },
        "recovery_journal_segment": {
            "first_sequence": 2,
            "path": "journal/0000000000000002.jsonl",
        },
        "runtime_state": {
            "chunks": [],
            "path": "runtime-state.json",
            "sha256": digest_of(&runtime_body),
        },
        "session_id": session_id,
        "snapshot_sequence": 1,
    });
    let manifest_body = write_doc(&gen_dir.join("manifest.json"), &manifest);

    let current = json!({
        "generation": generation,
        "manifest_sha256": digest_of(&manifest_body),
        "session_id": session_id,
        "snapshot_sequence": 1,
        "store_format": "mistral.vibe.unified-session-store/v1",
        "store_format_minor": SUPPORTED_STORE_FORMAT_MINOR,
    });
    write_doc(&session_dir.join("CURRENT"), &current);

    Fixture {
        root,
        session_dir,
        chunk_bodies,
        digest_a,
        digest_b,
    }
}

/// Рекурсивное байт-в-байт сравнение деревьев (содержимое + имена).
fn assert_trees_equal(left: &Path, right: &Path) {
    let mut names: Vec<String> = std::fs::read_dir(left)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in &names {
        let l = left.join(name);
        let r = right.join(name);
        let lm = std::fs::symlink_metadata(&l).unwrap();
        let rm = std::fs::symlink_metadata(&r).unwrap();
        assert_eq!(lm.is_dir(), rm.is_dir(), "тип differs: {name}");
        if lm.is_dir() {
            assert_trees_equal(&l, &r);
        } else {
            assert_eq!(
                std::fs::read(&l).unwrap(),
                std::fs::read(&r).unwrap(),
                "содержимое differs: {name}"
            );
        }
    }
    let right_names: Vec<String> = {
        let mut names: Vec<String> = std::fs::read_dir(right)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(
        names,
        right_names,
        "набор файлов differs: {}",
        left.display()
    );
}

fn opts(keep_turns: usize) -> PruneOpts {
    PruneOpts {
        keep_turns,
        sessions_root: None,
    }
}

// ---------------------------------------------------------------------------
// plan_prune: оценка сходится, предусловия-отказы каждый своим кодом
// ---------------------------------------------------------------------------

#[test]
fn plan_counts_entries_bytes_and_chunks() {
    let tmp = TempDir::new("plan-counts");
    let fx = build_session(&tmp);

    // По умолчанию (6 ходов) ничего не режем: в сессии всего 3 хода.
    let plan = plan_prune(&fx.session_dir, &PruneOpts::default()).unwrap();
    assert_eq!(plan.total_tool_entries, 3);
    assert_eq!(plan.prunable_entries, 0);
    assert_eq!(plan.prunable_bytes, 0);
    assert_eq!(plan.estimated_tokens_saved, 0);
    assert_eq!(plan.total_chunks, 2);
    assert_eq!(plan.chunks_to_rewrite, 0);
    assert_eq!(plan.keep_turns, DEFAULT_KEEP_TURNS);

    // Держим только последний ход: под нож попадают tool turn-1 и turn-2.
    let plan = plan_prune(&fx.session_dir, &opts(1)).unwrap();
    assert_eq!(plan.prunable_entries, 2);
    assert_eq!(plan.chunks_to_rewrite, 2);
    // Байты = канонический JSON исходного content обеих записей.
    let content_bytes =
        canonical(&json!([{"text": "x".repeat(2000), "type": "text"}])).len() as u64;
    assert_eq!(plan.prunable_bytes, 2 * content_bytes);
    assert_eq!(plan.estimated_tokens_saved, (2 * content_bytes) / 4);
    // Держим два хода — режется один (turn-1).
    let plan = plan_prune(&fx.session_dir, &opts(2)).unwrap();
    assert_eq!(plan.prunable_entries, 1);
    assert_eq!(plan.chunks_to_rewrite, 1);
    // keep_turns = 0 — урезаются все tool-записи.
    let plan = plan_prune(&fx.session_dir, &opts(0)).unwrap();
    assert_eq!(plan.prunable_entries, 3);
    assert_eq!(plan.session_id, "1956e13d-3f47-3afa-d417-fb27823e253f");
    assert_eq!(plan.generation, "0000000000000001");
}

#[test]
fn plan_readonly_does_not_touch_files() {
    let tmp = TempDir::new("plan-readonly");
    let fx = build_session(&tmp);
    let before = snapshot_tree(&fx.session_dir);
    let _ = plan_prune(&fx.session_dir, &opts(1)).unwrap();
    assert_eq!(before, snapshot_tree(&fx.session_dir));
}

fn snapshot_tree(dir: &Path) -> HashMap<PathBuf, Vec<u8>> {
    let mut map = HashMap::new();
    fn walk(dir: &Path, base: &Path, map: &mut HashMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, base, map);
            } else {
                let rel = path.strip_prefix(base).unwrap().to_path_buf();
                map.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    walk(dir, dir, &mut map);
    map
}

#[test]
fn plan_rejects_each_precondition_with_its_own_error() {
    // Активный лиз.
    let tmp = TempDir::new("pre-lease");
    let fx = build_session(&tmp);
    std::fs::write(
        fx.root
            .join("active/1956e13d-3f47-3afa-d417-fb27823e253f.lock"),
        b"",
    )
    .unwrap();
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::ActiveLease(_)) => {}
        other => panic!("ожидался ActiveLease, получено {other:?}"),
    }
    // Lock-диагностика (.lock.json) считается лизом тоже.
    std::fs::remove_file(
        fx.root
            .join("active/1956e13d-3f47-3afa-d417-fb27823e253f.lock"),
    )
    .unwrap();
    std::fs::write(
        fx.root
            .join("active/1956e13d-3f47-3afa-d417-fb27823e253f.lock.json"),
        b"{}",
    )
    .unwrap();
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::ActiveLease(_)) => {}
        other => panic!("ожидался ActiveLease, получено {other:?}"),
    }

    // Layout log.
    let tmp = TempDir::new("pre-log");
    let fx = build_session(&tmp);
    write_doc(
        &fx.session_dir.join("CURRENT"),
        &json!({
            "layout": "log",
            "session_id": "1956e13d-3f47-3afa-d417-fb27823e253f",
            "store_format": "mistral.vibe.unified-session-store/v1",
            "store_format_minor": SUPPORTED_STORE_FORMAT_MINOR,
        }),
    );
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::LogLayout) => {}
        other => panic!("ожидался LogLayout, получено {other:?}"),
    }

    // Новый формат.
    let tmp = TempDir::new("pre-minor");
    let fx = build_session(&tmp);
    let current: Value = {
        let body = std::fs::read(fx.session_dir.join("CURRENT")).unwrap();
        serde_json::from_slice(&body).unwrap()
    };
    let mut current = current;
    current["store_format_minor"] = json!(SUPPORTED_STORE_FORMAT_MINOR + 1);
    write_doc(&fx.session_dir.join("CURRENT"), &current);
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::NewerFormat(minor)) => assert_eq!(minor, SUPPORTED_STORE_FORMAT_MINOR + 1),
        other => panic!("ожидался NewerFormat, получено {other:?}"),
    }

    // Не quiescent: пересобираем manifest + CURRENT с execution_state=running.
    let tmp = TempDir::new("pre-running");
    let fx = build_session(&tmp);
    let manifest_path = fx
        .session_dir
        .join("generations/0000000000000001/manifest.json");
    let manifest: Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    let mut manifest = manifest;
    manifest["execution_state"] = json!("running");
    let manifest_body = write_doc(&manifest_path, &manifest);
    let current_path = fx.session_dir.join("CURRENT");
    let mut current: Value =
        serde_json::from_slice(&std::fs::read(&current_path).unwrap()).unwrap();
    current["manifest_sha256"] = json!(digest_of(&manifest_body));
    write_doc(&current_path, &current);
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::NotQuiescent(state)) => assert_eq!(state, "running"),
        other => panic!("ожидался NotQuiescent, получено {other:?}"),
    }

    // Непустой recovery-журнал.
    let tmp = TempDir::new("pre-journal");
    let fx = build_session(&tmp);
    std::fs::write(
        fx.session_dir.join("journal/0000000000000002.jsonl"),
        b"{\"seq\":2}\n",
    )
    .unwrap();
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::NonEmptyJournal(_)) => {}
        other => panic!("ожидался NonEmptyJournal, получено {other:?}"),
    }

    // Дочерняя сессия: identity.depth = 1 → пересобрать runtime + manifest + CURRENT.
    let tmp = TempDir::new("pre-child");
    let fx = build_session(&tmp);
    let gen = fx.session_dir.join("generations/0000000000000001");
    let runtime_path = gen.join("runtime-state.json");
    let runtime: Value = serde_json::from_slice(&std::fs::read(&runtime_path).unwrap()).unwrap();
    let mut runtime = runtime;
    runtime["identity"]["depth"] = json!(1);
    runtime["identity"]["parent_session_id"] = json!("parent-1");
    let runtime_body = write_doc(&runtime_path, &runtime);
    let manifest_path = gen.join("manifest.json");
    let manifest: Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    let mut manifest = manifest;
    manifest["runtime_state"]["sha256"] = json!(digest_of(&runtime_body));
    let manifest_body = write_doc(&manifest_path, &manifest);
    let current_path = fx.session_dir.join("CURRENT");
    let mut current: Value =
        serde_json::from_slice(&std::fs::read(&current_path).unwrap()).unwrap();
    current["manifest_sha256"] = json!(digest_of(&manifest_body));
    write_doc(&current_path, &current);
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::ChildSession(depth)) => assert_eq!(depth, 1),
        other => panic!("ожидался ChildSession, получено {other:?}"),
    }

    // Битый digest существующего чанка: содержимое не соответствует имени файла.
    let tmp = TempDir::new("pre-corrupt");
    let fx = build_session(&tmp);
    let digest_a = fx.chunk_bodies.keys().next().unwrap().clone();
    let chunk_file = fx
        .session_dir
        .join("chunks")
        .join(format!("{digest_a}.json"));
    std::fs::write(&chunk_file, b"[{\"tampered\":true}]\n").unwrap();
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::InvalidStore(_)) => {}
        other => panic!("ожидался InvalidStore, получено {other:?}"),
    }
}

#[test]
fn plan_rejects_missing_current_and_mismatched_manifest_digest() {
    let tmp = TempDir::new("pre-current");
    let fx = build_session(&tmp);
    std::fs::remove_file(fx.session_dir.join("CURRENT")).unwrap();
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::InvalidStore(_)) => {}
        other => panic!("ожидался InvalidStore, получено {other:?}"),
    }

    // manifest_sha256 в CURRENT не совпадает с файлом manifest.
    let tmp = TempDir::new("pre-manifest-digest");
    let fx = build_session(&tmp);
    let current_path = fx.session_dir.join("CURRENT");
    let mut current: Value =
        serde_json::from_slice(&std::fs::read(&current_path).unwrap()).unwrap();
    current["manifest_sha256"] = json!("0".repeat(64));
    write_doc(&current_path, &current);
    match plan_prune(&fx.session_dir, &opts(1)) {
        Err(PruneError::InvalidStore(_)) => {}
        other => panic!("ожидался InvalidStore, получено {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// prune: полный цикл
// ---------------------------------------------------------------------------

#[test]
fn prune_full_cycle_is_consistent_and_idempotent() {
    let tmp = TempDir::new("prune-full");
    let fx = build_session(&tmp);
    let backup_root = tmp.path().join("backups");

    let report = prune(&fx.session_dir, &opts(1), &backup_root).unwrap();
    let backup_dir = report.backup_dir.expect("бэкап обязан быть");
    assert!(backup_dir.is_dir(), "бэкап должен лежать в backup_root");
    assert_eq!(
        backup_dir.parent().unwrap(),
        backup_root,
        "имя бэкапа = <session_id>-<ts>"
    );

    // manifest каноничен, digest в CURRENT сходится.
    let gen = fx.session_dir.join("generations/0000000000000001");
    let manifest_file = std::fs::read(gen.join("manifest.json")).unwrap();
    assert!(manifest_file.ends_with(b"\n"));
    let manifest_body = &manifest_file[..manifest_file.len() - 1];
    let manifest: Value = serde_json::from_slice(manifest_body).unwrap();
    assert_eq!(canonical(&manifest), manifest_body.to_vec());
    let manifest_digest = digest_of(manifest_body);
    assert_eq!(
        report.manifest_sha256.as_deref(),
        Some(manifest_digest.as_str())
    );
    let current_file = std::fs::read(fx.session_dir.join("CURRENT")).unwrap();
    let current: Value = serde_json::from_slice(&current_file[..current_file.len() - 1]).unwrap();
    assert_eq!(current["manifest_sha256"], json!(manifest_digest));

    // Чанки: digest'ы сходятся (sha256(body) == имя файла), старые чанки на месте.
    let chunk_names: Vec<String> = manifest["checkpoint"]["chunks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap().to_string())
        .collect();
    assert_eq!(chunk_names.len(), 2);
    for digest in &chunk_names {
        let file =
            std::fs::read(fx.session_dir.join("chunks").join(format!("{digest}.json"))).unwrap();
        assert!(file.ends_with(b"\n"));
        let body = &file[..file.len() - 1];
        assert_eq!(digest_of(body), *digest, "digest == имя файла");
        let value: Value = serde_json::from_slice(body).unwrap();
        assert_eq!(canonical(&value), body.to_vec(), "чанк каноничен");
    }
    for (old_digest, old_body) in &fx.chunk_bodies {
        let old_file = fx
            .session_dir
            .join("chunks")
            .join(format!("{old_digest}.json"));
        assert_eq!(
            std::fs::read(&old_file).unwrap(),
            with_nl(old_body),
            "исходные чанки (бэкап) не тронуты"
        );
    }

    // Заглушки: две старые tool-записи урезаны, структура сохранена;
    // последний ход и user/assistant не тронуты.
    let mut stubs = 0;
    let mut kept_tool = 0;
    for digest in &chunk_names {
        let file =
            std::fs::read(fx.session_dir.join("chunks").join(format!("{digest}.json"))).unwrap();
        let entries: Vec<Value> = serde_json::from_slice(&file[..file.len() - 1]).unwrap();
        for entry in entries {
            let message = &entry["message"];
            if message["role"] == json!("tool") {
                let text = message["content"][0]["text"].as_str().unwrap();
                if let Some(rest) = text.strip_prefix(STUB_PREFIX) {
                    stubs += 1;
                    assert!(rest.starts_with("bash ") || rest.starts_with("read_file "));
                    assert!(
                        rest.ends_with("B]"),
                        "заглушка вида [output pruned: <tool> <bytes>B]"
                    );
                    // Структура сохранена.
                    assert!(message["name"].is_string());
                    assert!(message["tool_call_id"].is_string());
                    assert_eq!(message["outcome"], json!("success"));
                } else {
                    kept_tool += 1;
                    assert_eq!(entry["turn_id"], json!("turn-3"));
                }
            }
        }
    }
    assert_eq!(stubs, 2);
    assert_eq!(kept_tool, 1);

    // Права 0600 на новые чанки.
    #[cfg(unix)]
    for digest in &chunk_names {
        use std::os::unix::fs::PermissionsExt;
        let path = fx.session_dir.join("chunks").join(format!("{digest}.json"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "новые чанки 0600: {digest}");
    }

    // Повторный plan на ужатом сторе: резать нечего (идемпотентность).
    let plan = plan_prune(&fx.session_dir, &opts(1)).unwrap();
    assert_eq!(plan.prunable_entries, 0);
    // Повторный prune — no-op: manifest/CURRENT не меняются.
    let current_before = std::fs::read(fx.session_dir.join("CURRENT")).unwrap();
    let manifest_before = std::fs::read(gen.join("manifest.json")).unwrap();
    let report2 = prune(&fx.session_dir, &opts(1), &backup_root).unwrap();
    assert_eq!(report2.manifest_sha256, None, "no-op без бэкапа");
    assert_eq!(report2.backup_dir, None);
    assert_eq!(
        std::fs::read(fx.session_dir.join("CURRENT")).unwrap(),
        current_before
    );
    assert_eq!(
        std::fs::read(gen.join("manifest.json")).unwrap(),
        manifest_before
    );
}

fn with_nl(body: &[u8]) -> Vec<u8> {
    let mut file = body.to_vec();
    file.push(b'\n');
    file
}

#[test]
fn backup_is_byte_identical_and_restore_roundtrips() {
    let tmp = TempDir::new("backup-restore");
    let fx = build_session(&tmp);
    let backup_root = tmp.path().join("backups");

    // Независимая копия «до» — через сам хелпер крейта (он же тестируется).
    let pristine = tmp.path().join("pristine");
    copy_session_tree(&fx.session_dir, &pristine).unwrap();

    let report = prune(&fx.session_dir, &opts(0), &backup_root).unwrap();
    let backup_dir = report.backup_dir.unwrap();

    // Бэкап == исходное состояние байт-в-байт.
    assert_trees_equal(&backup_dir, &pristine);
    // Ужатая сессия отличается от бэкапа.
    let after = snapshot_tree(&fx.session_dir);
    let before = snapshot_tree(&pristine);
    assert_ne!(before, after, "урезание обязано было изменить файлы");

    // Восстановление возвращает исходное состояние байт-в-байт.
    restore(&backup_dir, &fx.session_dir).unwrap();
    assert_trees_equal(&fx.session_dir, &pristine);
    // И стор снова валиден для plan (с 3 урезаемыми записями).
    let plan = plan_prune(&fx.session_dir, &opts(0)).unwrap();
    assert_eq!(plan.prunable_entries, 3);
}

#[test]
fn prune_noop_when_nothing_to_prune() {
    let tmp = TempDir::new("prune-noop");
    let fx = build_session(&tmp);
    let backup_root = tmp.path().join("backups");
    let before = snapshot_tree(&fx.session_dir);
    let report = prune(&fx.session_dir, &PruneOpts::default(), &backup_root).unwrap();
    assert!(report.backup_dir.is_none());
    assert_eq!(
        snapshot_tree(&fx.session_dir),
        before,
        "no-op ничего не пишет"
    );
    assert!(
        !backup_root.exists(),
        "no-op не создаёт даже корень бэкапов"
    );
}

#[test]
fn prune_failure_leaves_no_junk() {
    // Делаем каталог чанков доступным только на чтение после валидного plan:
    // запись нового чанка падает, стор обязан остаться нетронутым и без .tmp.
    let tmp = TempDir::new("prune-failure");
    let fx = build_session(&tmp);
    let plan = plan_prune(&fx.session_dir, &opts(1)).unwrap();
    assert_eq!(plan.chunks_to_rewrite, 2);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let chunks_dir = fx.session_dir.join("chunks");
        let original = std::fs::metadata(&chunks_dir).unwrap().permissions();
        std::fs::set_permissions(&chunks_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let result = prune(&fx.session_dir, &opts(1), &tmp.path().join("backups"));
        std::fs::set_permissions(&chunks_dir, original).unwrap();
        assert!(result.is_err(), "запись в readonly chunks обязана падать");
    }
    #[cfg(not(unix))]
    {
        // На не-unix платформах трюк с правами недоступен: пропускаем сбой,
        // проверку отсутствия мусора ниже всё равно выполняем.
        let _ = prune(&fx.session_dir, &opts(1), &tmp.path().join("backups"));
    }

    // Стор не изменился: manifest/CURRENT исходные, чанков ровно два.
    let chunk_files: Vec<_> = std::fs::read_dir(fx.session_dir.join("chunks"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        chunk_files.len(),
        2,
        "новых чанков не осталось: {chunk_files:?}"
    );
    for name in &chunk_files {
        assert!(!name.ends_with(".tmp"), "временных файлов быть не должно");
    }
    let manifest: Value = {
        let raw = std::fs::read(
            fx.session_dir
                .join("generations/0000000000000001/manifest.json"),
        )
        .unwrap();
        serde_json::from_slice(&raw[..raw.len() - 1]).unwrap()
    };
    let mut expected_digests: Vec<&str> = manifest["checkpoint"]["chunks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap())
        .collect();
    expected_digests.sort_unstable();
    let mut original_digests: Vec<&String> = fx.chunk_bodies.keys().collect();
    original_digests.sort_unstable();
    assert_eq!(
        expected_digests, original_digests,
        "chunks в manifest не менялись"
    );
    // plan по-прежнему валиден и даёт ту же оценку.
    assert_eq!(
        plan_prune(&fx.session_dir, &opts(1))
            .unwrap()
            .prunable_entries,
        2
    );
}

#[test]
fn already_pruned_content_is_not_pruned_again() {
    let tmp = TempDir::new("stub-idempotent");
    let fx = build_session(&tmp);
    let _ = prune(&fx.session_dir, &opts(1), &tmp.path().join("backups")).unwrap();
    // После урезания держим 1 ход: заглушки turn-1/turn-2 повторно НЕ
    // считаются урезаемыми (их узнаёт маркер STUB_PREFIX), а вот свежий
    // большой вывод turn-3 при keep_turns=0 попадает под нож — 1 запись.
    let plan = plan_prune(&fx.session_dir, &opts(1)).unwrap();
    assert_eq!(plan.prunable_entries, 0, "с тем же keep_turns — уже чисто");
    let plan = plan_prune(&fx.session_dir, &opts(0)).unwrap();
    assert_eq!(
        plan.prunable_entries, 1,
        "режется только живой вывод turn-3, заглушки не трогаем"
    );
    assert_eq!(plan.total_tool_entries, 3);
}

#[test]
fn small_tool_outputs_are_not_inflated_and_string_content_is_stubbed() {
    let tmp = TempDir::new("small-outputs");
    let fx = build_session(&tmp);
    // Подменим чанк turn-1: три tool-записи — длинный строковый content
    // (резаться должен строковой заглушкой), микровывод "ok" (страж размера
    // не даст заменить 4 байта заглушкой в 24) и короткий массив (29 байт >
    // заглушки — режется честно).
    let gen = fx.session_dir.join("generations/0000000000000001");
    let big_string = entry(
        "tool",
        "turn-1",
        0,
        json!({
            "content": "y".repeat(2000),
            "name": "bash",
            "outcome": "success",
            "role": "tool",
            "tool_call_id": "call-a",
        }),
    );
    let tiny = entry(
        "tool",
        "turn-1",
        1,
        json!({
            "content": "ok",
            "name": "read_file",
            "outcome": "success",
            "role": "tool",
            "tool_call_id": "call-t",
        }),
    );
    let chunk_a = Value::Array(vec![
        entry(
            "user",
            "turn-1",
            0,
            json!({"content": "прочитай", "role": "user"}),
        ),
        big_string,
        tiny,
    ]);
    let body = canonical(&chunk_a);
    let digest = digest_of(&body);
    std::fs::write(
        fx.session_dir.join("chunks").join(format!("{digest}.json")),
        with_nl(&body),
    )
    .unwrap();
    let manifest_path = gen.join("manifest.json");
    let raw = std::fs::read(&manifest_path).unwrap();
    let mut manifest: Value = serde_json::from_slice(&raw[..raw.len() - 1]).unwrap();
    // Новый чанк первым, чанк ходов 2–3 (digest_b фикстуры) остаётся вторым.
    manifest["checkpoint"]["chunks"] = json!([digest, fx.digest_b]);
    let manifest_body = write_doc(&manifest_path, &manifest);
    let current_path = fx.session_dir.join("CURRENT");
    let mut current: Value = {
        let raw = std::fs::read(&current_path).unwrap();
        serde_json::from_slice(&raw[..raw.len() - 1]).unwrap()
    };
    current["manifest_sha256"] = json!(digest_of(&manifest_body));
    write_doc(&current_path, &current);

    // keep_turns=1: живой только turn-3. Режутся: длинная строка turn-1
    // и большой массив turn-2; микровывод "ok" страж пропускает.
    let plan = plan_prune(&fx.session_dir, &opts(1)).unwrap();
    assert_eq!(plan.total_tool_entries, 4);
    assert_eq!(plan.prunable_entries, 2, "микровывод не урезается");

    let report = prune(&fx.session_dir, &opts(1), &tmp.path().join("backups")).unwrap();
    let _ = report;
    // Строковый content → строковая заглушка; "ok" не тронут.
    let manifest: Value = {
        let raw = std::fs::read(&manifest_path).unwrap();
        serde_json::from_slice(&raw[..raw.len() - 1]).unwrap()
    };
    let first_digest = manifest["checkpoint"]["chunks"][0].as_str().unwrap();
    let file = std::fs::read(
        fx.session_dir
            .join("chunks")
            .join(format!("{first_digest}.json")),
    )
    .unwrap();
    let entries: Vec<Value> = serde_json::from_slice(&file[..file.len() - 1]).unwrap();
    let tools: Vec<&Value> = entries
        .iter()
        .filter(|e| e["message"]["role"] == json!("tool"))
        .collect();
    assert_eq!(tools.len(), 2);
    let stub = tools[0]["message"]["content"].as_str().unwrap();
    assert!(stub.starts_with(STUB_PREFIX), "строка-заглушка: {stub}");
    assert!(stub.contains("bash"));
    assert_eq!(
        tools[1]["message"]["content"],
        json!("ok"),
        "микровывод не тронут"
    );
    // Второй чанк: массив-заглушка turn-2 и живой вывод turn-3.
    let second_digest = manifest["checkpoint"]["chunks"][1].as_str().unwrap();
    let file = std::fs::read(
        fx.session_dir
            .join("chunks")
            .join(format!("{second_digest}.json")),
    )
    .unwrap();
    let entries: Vec<Value> = serde_json::from_slice(&file[..file.len() - 1]).unwrap();
    let tools_b: Vec<&Value> = entries
        .iter()
        .filter(|e| e["message"]["role"] == json!("tool"))
        .collect();
    assert_eq!(tools_b.len(), 2);
    assert!(
        tools_b[0]["message"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with(STUB_PREFIX),
        "turn-2 урезан массив-заглушкой"
    );
    assert_eq!(
        tools_b[1]["message"]["content"][0]["text"],
        json!("x".repeat(2000)),
        "живой вывод turn-3 не тронут"
    );
}

// ---------------------------------------------------------------------------
// Тест-хелпер для будущего живого гейта vibe --resume
// ---------------------------------------------------------------------------

/// Живой resume-гейт (шаг после MVP-движка): копируем реальную сессию
/// в tempdir и прогоняем `vibe --resume` с песочным VIBE_HOME. Пока гейт
/// не настроен, тест помечен ignore: запускается вручную
/// `cargo test -p vs-prune --test prune --ignored`.
#[test]
#[ignore = "живой resume-гейт: нужен установленный vibe и песочница VIBE_HOME"]
fn copy_real_session_helper_smoke() {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/besyak".into());
    let unified = Path::new(&home).join(".vibe/logs/session/unified");
    let some_session = std::fs::read_dir(&unified)
        .ok()
        .and_then(|entries| {
            entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .find(|p| p.join("CURRENT").is_file())
        })
        .expect("в ~/.vibe/logs/session/unified должна быть хотя бы одна сессия");
    let tmp = TempDir::new("live-copy");
    let dst = tmp.path().join("copy");
    copy_session_tree(&some_session, &dst).unwrap();
    assert_trees_equal(&some_session, &dst);
}
