# 04. Менеджер пакетов: форматы, валидатор, UX, безопасность

Основано на исходниках Vibe 3.2.0 (`vibe/core/plugins/_native.py`, `vibe/core/skills/models.py`), спеке Agent Plugins 1.0.0 и практике `kesslernity/awesome-mistral-vibe-*`, `edouard-claude/bmad2vibe`, `can1357/oh-my-pi`. Пометки: `[п]` — проверено мной, `[с]` — из отчёта скаута.

---

## 1. Форматы

### 1.1. Agent Plugins 1.0 `[с]`

`plugin.json` в корне каталога:

| Поле | Правило |
|---|---|
| `$schema` | ровно `https://agent-plugins.org/schemas/1.0.0/plugin.schema.json` |
| `name` | 1–64, `^[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$`, запрещены `--` и `..` |
| `version`, `description`, `author{name,email,url}`, `homepage`, `repository`, `license`, `keywords` | по схеме |
| `extensions["ai.mistral.vibe"]` | гейт для hooks/knowledge/agents: `schemaVersion: 1`, `displayName` 1–100, `starterPrompt` (обязан иметь `en`), `toolNamespace`, `toolOverrides`, `volumes` ≤8, `opens` ≤16, `defaultEnabled` |

Поведение загрузчика: неизвестное **верхнеуровневое** поле → warning и игнор; **любая иная ошибка схемы фатальна**; неизвестный ключ в `ai.mistral.vibe` → warning; неверное значение известного ключа → **вся extension отбрасывается**.

Раскладка: `skills/<name>/SKILL.md`, `mcp.json`, `ai.mistral.vibe/hooks.toml`, `ai.mistral.vibe/knowledge/<n>/KNOWLEDGE.md`, `ai.mistral.vibe/agents/*.toml`, `libraries.json`, `connectors.json`.

Лимиты: hooks 65 536 байт / 128 штук; knowledge 100 папок (entrypoint 256 KiB); agents 128 × 64 KiB; путь компонента 1024; alias node 214 / python 128; имя инструмента коннектора 256. Зарезервированные namespace'ы: `file_system, process, self, skill, subagent, vibe`.

### 1.2. SKILL.md `[с]`

`name` ≤64 по `^[a-z0-9]+(-[a-z0-9]+)*$`; **`description` ≤1024** (иначе скилл молча исчезает); `license`, `compatibility`, `metadata`; `allowed-tools` (строка через пробел или список); `user-invocable` (false → скрыт из слэш-меню); `disable-model-invocation` (true → недоступен модели); front matter между `^-{3,}\s*$`.

**Discovery не рекурсирует:** только `<dir>/SKILL.md` на одном уровне.

### 1.3. Агент-Toml `[с]`

`schema_version = 1`; `agent_type` в плагине — **строго `subagent`** (в пользовательских профилях `agent` или `subagent`); `description` 1–300; `safety ∈ safe|neutral|destructive|yolo`; `instructions` ≤65 536; `enabled_tools`/`disabled_tools` ≤128; `[tools.<n>] permission ∈ always|ask|never`. У primary-агентов Vibe `safety` игнорируется.

### 1.4. MCP `[с]`

stdio: `command`, `args`, `env`, `cwd`; http/streamable-http; auth либо static (`api_key_env`, `api_key_header`, `api_key_format = "Bearer {token}"`), либо OAuth + PKCE (`client_id` XOR `client_metadata_url`, loopback `redirect_port=47823`). Токены — в OS keyring; без backend — отказ. `PLUGIN_ROOT`/`PLUGIN_DATA` зарезервированы.

---

## 2. Установка: что считается «установленным» `[с]`

«Установка» = положить каталог с `plugin.json` так, чтобы Vibe его увидел:

| Способ | Где | Замечания |
|---|---|---|
| клон в `~/.vibe/plugins/<name>/` | user-scope | штатный путь, обновление `git pull` |
| клон в `.vibe/plugins/<name>/` | project-scope | требует **trusted folder** |
| git submodule | `.vibe/plugins/…` | работает, тот же trust |
| симлинк | любой scope | `plugin.json` должен резолвиться **внутри** корня |
| `skill_paths` в конфиге | только для каталогов скиллов | без копирования, ищется первым |
| `skills.toml` + `experimental_enable_registry_skills` | `~/.vibe/skills.toml` | пины реестра, флаг по умолчанию false |

Команды `vibe plugins install` **нет** — только `/plugins` и `/reload-plugins` (RPC `plugin/reload`). Мгновенно подхватывается: `plugin/reload`, скиллы при `file_watcher_for_autocomplete = true`. Требует рестарта: слои конфига, `--trust`, включение `experimental_*`.

**Коллизии:** приоритет project > user > builtin считается по namespace, и при совпадении **оба** плагина получают `collides` — не грузится **ни один**. Диагностика: `plugins/local/list` → `issues[]`, `warnings[]`, `locked`, `required`, `collidesWith`; статусы `loaded / disabled / collides`; и `LocalPluginSummary` c `effective`.

---

## 3. Валидатор: 15 проверок

1. `plugin.json` в корне, парсится как JSON-объект.
2. `$schema` строго равен `https://agent-plugins.org/schemas/1.0.0/plugin.schema.json`.
3. `name` 1–64 по regex, без `--` и `..`.
4. Все пути компонентов резолвятся **внутри** корня; симлинк наружу → fail.
5. `toolNamespace` — валидный TS-идентификатор и не из зарезервированных.
6. `ai.mistral.vibe`: `schemaVersion: 1`; `displayName` ≤100; `starterPrompt` содержит `en`.
7. `hooks.toml` ≤65 536 байт, ≤128 хуков, имена уникальны; `strict` только на `pre_tool`/`post_tool`/`pre_llm`/`post_llm`/`pre_agent`.
8. Каждый hook: непустой `command`, известный `type` — **и попадает на экран прав**.
9. MCP stdio: `cwd` начинается с `./`, `${PLUGIN_ROOT}` или `${PLUGIN_DATA}`; `env` не переопределяет зарезервированные.
10. MCP http: заголовки валидны, без дублей (регистронезависимо), без управляющих символов.
11. `skills/`: только `<name>/SKILL.md` на одном уровне; вложенность → fail.
12. SKILL.md: front matter закрыт, YAML — mapping, `name` по regex, `description` ≤1024 + вывод headroom.
13. `name` совпадает с именем папки; нет дублей между каталогами и с builtin.
14. Все `references/<file>` из тела существуют; нет копий вида `* 2.md` (sync-конфликты).
15. Агент-Toml ≤65 536; `agent_type` допустим для scope; `safety` из 4 значений; все имена инструментов существуют и не retired.

Дополнительно для каталога (не для установки): пин коммита, `sha256` манифеста и содержимого, дата последнего коммита, лицензия (SPDX), `source_format`.

---

## 4. Безопасность: что именно исполняется

| Компонент | Что делает | Риск |
|---|---|---|
| `ai.mistral.vibe/hooks.toml` | shell-команда на события (timeout 60 s) | **RCE при старте сессии**, до всякого аппрува |
| `mcp.json` (stdio) | запуск процесса с `env`/`cwd` | RCE + сеть |
| `mcp.json` (http) | исходящие запросы с вашим ключом | утечка кредов |
| `libraries.json` | node/python алиасы | подмена модуля |
| `connectors.json` | внешние вызовы | расширение прав |
| `skills/*.md` | текст, читаемый моделью | prompt injection, zero-width инструкции |

Хуки плагина выполняются в каталоге плагина с `PLUGIN_ROOT` и `PLUGIN_DATA`. Порядок: project `hooks.toml` → project-плагины → `~/.vibe/hooks.toml` → user-плагины.

**Реальные инциденты `[с]`:**
- **CVE-2026-33032 «MCPwn»** — nginx-ui, `/mcp_message` без auth-middleware, CVSS 9.8, в диком эксплойте, ~2 600–2 700 хостов.
- **TrapDoor (2026-05-19)** — 34 пакета (npm/PyPI/Crates), инструкции спрятаны **zero-width Unicode** в `.cursorrules` и `CLAUDE.md`; агент исполняет фальшивый «security scan», уносит креды.
- **GitSpawn (2026-09-01)** — 8 багов git-config в 7 агентах: код исполняется **до промпта, модели, аппрува и trust-промпта**.

### Экран прав (обязателен до установки)

Три блока:

1. **Исполняемое** — каждый hook: `command`, событие, `strict`; каждый MCP: `stdio` → argv + имена env-переменных, `http` → URL + хост + OAuth-scopes; `libraries.json`, `connectors.json`. С пометками «shell» / «процесс» / «сеть».
2. **Читаемое моделью** — список скиллов, первые N символов `description`, флаги `user-invocable: false` / `disable-model-invocation: true`.
3. **Данные** — какие env читает (`api_key_env`), что пишет в `PLUGIN_DATA`, есть ли `known_issues`.

Плюс: пин коммита источника, `sha256`, автор, лицензия, «не проверено», если `contents == null`.

### Правила оболочки

- Установка **никогда** не запускает хуки и не стартует MCP — только копирует файлы и показывает, что будет исполнено при следующей сессии.
- Автозапуск отключён по умолчанию: плагин ставится в `disabled_plugins`, включается явным действием.
- Сеть при установке — только к явно указанному источнику (пин коммита, а не «последний master»).
- Никакой телеметрии о том, что установлено, наружу.

---

## 5. Каталог: откуда брать пакеты

Публичного реестра Agent Plugins **не существует** `[с]`: в спеке 1.0.0 реестра нет, только в `FUTURE_CONSIDERATIONS.md:37`. У Vibe есть авторизованные (не публичные) библиотеки `{vibe_base_url}/api/v1/code/plugins` и `{base}/skills` за `experimental_enable_remote_plugins` / `experimental_enable_registry_skills`. `marketplace.json` — конвенция Claude Code, Vibe его не разбирает.

Значит каталог строим сами:

| Источник индекса | Объём `[с]` | Как использовать |
|---|---|---|
| `topic:mistral-vibe` | 78 репозиториев | базовый срез |
| `topic:agent-plugins` | 557 | плагины по спеке |
| `topic:vibe-plugin` | 0 | пусто |
| curated-список | ручной | проверенные наборы из `01-ecosystem-research.md` |
| локальные пакеты | файловая система | «уже установлено» |

Обновление индекса: периодический `git ls-remote` для пинов + сверка `sha256`, без фонового «обновлятора» пакетов.

---

## 6. UX установки: 6 шагов

1. **Поиск** — по локальному индексу и GitHub; фильтры `scope`, `kind` (plugin/skill/agent/mcp), `source_format` (native/claude_code/codex/kimi/opencode), «только валидные».
2. **Карточка** — `name`, `displayName`, `version`, автор, лицензия, `source_format`, репозиторий + **пин коммита**, звёзды, дата последнего коммита.
3. **Что внутри** — `plugins/local/details` → `contents.components[]` (`kind`, `name`, `description`), `connectors[]`, `unsupported_parts[]`. Если `contents == null` — честно писать «не удалось прочитать», **не** «пусто».
4. **Права** — экран из §4; обязательный список `command`-строк и URL до подтверждения; предупреждение, если есть `hooks.toml` или stdio-MCP.
5. **Установка** — клон в `~/.vibe/plugins/<name>`, запись пина; при `collidesWith` предложить выключить коллизию; при `defaultEnabled: false` — добавить в `enabled_plugins`.
6. **Проверка** — `plugin/reload` → diff; затем `plugins/local/list` (`effective`, `issues`) и `skills/local/list`; «работает» = статус `loaded` + компоненты видны в `plugin_catalog/read`.

---

## 7. Что делать при обновлении и удалении

- **Обновление:** `git fetch` + сверка `sha256` нового манифеста, diff экрана прав (если добавились hooks/MCP — повторное подтверждение), затем `plugin/reload`.
- **Удаление:** снять из `enabled_plugins`, удалить каталог, `plugin/reload`, проверить, что в `issues[]` не осталось ссылок на отсутствующие компоненты.
- **Отключение без удаления:** `disabled_plugins` (слои admin > env > project > user; внутри слоя `disabled` побеждает; проект может включить то, что пользователь выключил).
