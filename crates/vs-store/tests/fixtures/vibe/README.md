# Фикстуры vs-store

Сняты **чтением** из `~/.vibe/logs/session` этой машины (2026-12-02) и анонимизированы:

* пути → `/home/u`, `/home/u/murmur`, `/home/u/vibe-shell`, `/tmp`;
* имена приватных проектов и упоминания репозиториев в `preview` заменены на нейтральные;
* токены уменьшены (÷1000), хеши журналов/дайджесты заменены фиктивными;
* длинные HTML-тела ошибок обрезаны, `username` → `u`.

| Файл | Что проверяет |
|---|---|
| `listing-summary.root.json` | корень с `title`, `tokenUsage`, `status: running`, `identity.depth = 0` |
| `listing-summary.child.json` | ребёнок: `title: null`, `active_model: null`, `status: idle`, `depth = 1` |
| `listing-summary.failed.json` | `status: {type: failed, message}` |
| `listing-summary.v2.json` | `summary_version = 2` → `StoreError::UnsupportedSummaryVersion` |
| `listing-summary.broken.json` | битый JSON → `StoreError::Json` |
| `meta.root.json` | `meta.json` корня, `child_sessions: []` (факт §1) |
| `meta.with-ghost-children.json` | тот же `meta.json` с непустым `child_sessions` — доказывает, что поле не источник детей |
| `subagents-closed.jsonl` | 16 записей `tombstone` закрытых детей |
| `harvested/logs/session/**` | снимок целиком: 10 корней, 108 детей, 4 папки, 3 `active/*.lock.json` (мёртвые pid) |

Живые pid в фикстурах не хранятся: тесты `lease::` создают `active/<id>.lock.json`
во временном каталоге и поднимают там процесс с `argv[0] = "vibe-app-server"`.
