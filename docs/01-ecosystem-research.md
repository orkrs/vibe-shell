# 01. Экосистема Vibe: что проверено и что из этого брать

Собрано из четырёх волн скаут-исследований (субагенты читали настоящие архивы репозиториев, не описания) плюс проверки через GitHub API. Всего проверено **37+ объектов**.

Пометки: `[с]` — из отчёта скаута, не перепроверял; `[п]` — проверено мной лично.

---

## 1. Пять репозиториев из первого запроса

| Репо | Что это | ★ | Вердикт |
|---|---|---|---|
| `deessee0/vibe-dynamic-workflows` | плагин оркестрации: worker/verifier/adversary, 2 скилла, 3 хука, чекпоинты в scratchpad | 0 | **4/5** — источник приёмов, не продукт |
| `brainfucknow/Kevin-operator` | мульти-агентный пайплайн: routes/roles/tiers, конституция, lore-трейлеры в коммитах, CLI на Babashka | 2 | **4/5** — эталон ролевой декомпозиции |
| `ddaanet/autodrive-handoff` | сохранение «рамки задачи» через `/clear`/`/compact`, payload-протокол, 68 тестов, 30+ релизов | 2 | **4/5** — самая зрелая инженерия из пяти |
| `kesslernity/awesome-mistral-vibe-skills` | 137 скиллов + `verify.py`/`selftest.py`, правила загрузчика | 3 | **4/5** — ценен чекер, не тексты |
| `kesslernity/awesome-mistral-vibe-agents` | 17 TOML-профилей + чекер на реальном загрузчике, `OVERRIDE-REFERENCE.md` | 1 | **4/5** — единственная документация поведения allowlist/denylist |

Что забрать в проект:

- **Триада ролей** (worker «делай только мандат», verifier «не доверяй, перепроверь сам» → `CONFIRMED/REFUTED/UNCERTAIN`, adversary «атакуй, не балансируй» → `BREAKER/RISK/NIT`).
- **Мандат с доказательствами**: `finding + evidence (path:line, command, output)`, метки `FACT` vs `HYPOTHESIS`.
- **Диффы вместо пересказа**: воркер правит файл, отдаёт `git diff`.
- **Хук-бюджет спавнов** (deny после N) и audit-log в `~/.vibe/workflows-hooks/`.
- **Ловушка allowlist**: `["drafts/*"]` не матчится, нужно `["*/drafts/*"]`; денилист проверяется раньше allowlist; `"git diff"` без границы слова пропускает `git difftool`.
- **Конфиг-валидатор как практика**: статическая проверка + self-test, доказывающий, что чекер ловит поломки.

---

## 2. Крупные инструменты (проверены по коду)

| Репо | ★ | Vibe-поддержка | Вердикт |
|---|---|---|---|
| `rtk-ai/rtk` | 88 516 | `rtk init -g --agent vibe` ставит `pre_tool` в `~/.vibe/hooks.toml`; Rust, 76 тестов, 532 релиза | **ставить** (OSS-редакция: Apache-2.0, не BUSL) |
| `headroomlabs-ai/headroom` | 81 335 | `headroom wrap vibe` → `VIBE_PROVIDERS` на локальный прокси сжатия контекста; свой модуль провайдера + тест | **ставить** |
| `pbakaus/impeccable` | 120 680 | провайдер `vibe` с `configDir: '.vibe'`, готовый `.vibe/skills/impeccable` | **ставить**, если UI |
| `affaan-m/ECC` | 314 935 | `npx ecc-universal install --target mistral-vibe`, гайд + тест; но 2 928 md против 26 ts | выборочно 1–2 скилла |
| `alirezarezvani/claude-skills` | 30 802 | `.vibe/skills/claude-skills/` + `sync-vibe-skills.py`; 2 420 md на 6 тестов | выборочно, с отбором |
| `msitarzewski/agency-agents` | 172 683 | `./scripts/convert.sh --tool vibe` → `~/.vibe/agents/*.toml`; 0 релизов, 0 кода | нет |
| `stablyai/orca` | 150 816 | 45 харнессов, Vibe как «запускатель» (без resume/hooks/ACP) | нет как продукт, да как источник идей |
| `agent-of-empires/agent-of-empires` | 5 284 | alias `mistral-vibe`, `src/tmux/detect/manifests/vibe.toml`, resume | опционально |

**О звёздах `[с]`:** у ECC 314 935★ и 46 178 форков за ~10 месяцев, у agency-agents 172 683★ при 864 коммитах — признаки накрутки. У orca/rtk/headroom/impeccable звёзды подкреплены тысячами коммитов, сотнями релизов и тестами.

---

## 3. Нишевые Vibe-репозитории

| Репо | ★ | Что даёт | Вердикт |
|---|---|---|---|
| `clovnrian/mistral-vibe-superpowers` | 31 | 5 TOML-субагентов + 15 `SKILL.md` из Superpowers | ставить |
| `edouard-claude/bmad2vibe` | 5 | Go-конвертер BMAD → Vibe с `-validate` | если нужен BMAD |
| `tzuV/SKILLS4VIBE` | 3 | 30+ скиллов, включая `plan/` (закрывает отсутствие план-режима) | выборочно |
| `PVLPM/opencode-vibe-agent` | 10 | честный мост OpenCode ↔ официальный `vibe-acp` по ACP | лучший мост |
| `xhluca/session-migrate` | 192 | миграция сессий 18 харнессов, Vibe — нативный target | ставить |
| `Atoll92/agent-standup` | 463 | стендап по сессиям, читает `~/.vibe/logs/session`, 0 токенов | ставить |
| `Classic298/mistral-gateway` | 20 | OpenAI-совместимый шлюз на ключе Vibe | ⚠️ ToS-риск |
| `morawskidotmy/mistral-vibe-proxy` | 4 | прокси со спуфингом fingerprint (`call_source: "vibe_code"`) | 🔴 риск блокировки |
| `thorstenkramm/opencode-mistral-vibe` | 4 | плагин OpenCode с ключом Vibe из keyring | ⚠️ |
| `tractorjuice/arckit-vibe` | 3 | ArcKit: 198 скиллов, 14 агентов, hooks не подключены | ниша |
| `using-system/otelyssey` | 154 | OTel-плагины; для Vibe только `cp` в `~/.vibe/plugins/` | упомянут |
| `kesslernity/agent-desks` | 5 | 9 «столов», пусто | нет |

---

## 4. Портативные наборы из чужой экосистемы

| Репо | ★ | Переносится в Vibe | Теряется |
|---|---|---|---|
| `obra/superpowers` (MIT) | 331k | 15 скиллов | `index.js`, hooks (импорт не исполняется), AGENTS.md плагина |
| `anthropics/skills` (**без SPDX**) | 203k | все 19 скиллов | — |
| `wshobson/agents` (MIT) | 43k | 185 скиллов + commands | **199 субагентов**, 2 hooks |
| `obra/superpowers-skills` (архив) | 765 | 31 скилл | — |
| `disler/claude-code-hooks-mastery` | 4k | ничего | всё (и лицензии нет) |

Правило Vibe, которое ломает половину наборов `[с]`: **поиск скиллов не рекурсирует** (`for skill_dir in base.iterdir()` → `<dir>/SKILL.md`), поэтому `skills/python/testing/SKILL.md` молча невидим, а `wshobson` целиком не встанет — только через `plugins/<p>` как корень плагина.

Второе правило: каждый скилл постоянно занимает контекст «имя + description» (≤1024 симв.). У wshobson медиана 346 симв. → 185 скиллов ≈ **~20k токенов постоянно**.

---

## 5. Десктоп-клиенты и аналоги оболочки

| Продукт | Стек | Статус | Вывод |
|---|---|---|---|
| **Официальный Vibe Desktop** | `[п]` сторонний бинарь | выпущен 17.11.2026, macOS + Windows | занимает Win/macOS; Linux свободен |
| `lecomputeur/vibez` | `[п]` Python, MIT, репо 268 МБ, 15★ | сворачивается на Win/macOS, живёт на Linux (VibeZ 4.0.1) | подтверждает спрос на Linux-клиент |
| `stablyai/orca` | `[с]` Electron, 4,46 млн строк TS, 39 005 файлов | активен, 6 094 открытых issues | идеи: PTY-адаптеры, кредитные окна, resume-таблица |
| `agent-of-empires` | `[с]` Rust + tmux | активен, 5 284★ | готовые regex-правила статуса Vibe |
| `the-snowpear/omp-studio` | `[с]` Electron + tmux `-u -C` | активен | tmux control mode как фолбэк |
| `nornzach/oh-my-pi-gui` | `[с]` Electron + xterm.js | активен | `state: busy|input|starting` по RPC |
| `sesori-ai/sesori_apps_monorepo` | `[п]` Dart, 145★ | активен | пуш в телефон, когда агент ждёт |
| `Kitslap/lmclibot` | `[п]` 2★ | активен | «водит» чужие CLI, включая Vibe |

---

## 6. Рычаги качества самого Vibe (не UI, но влияет на результат)

| Рычаг | Эффект | Как применить |
|---|---|---|
| Spec-first | спец-агент 54.9–58.3% против 31.2–51.3% | `planner.toml` read-only + `pre_agent`-хук |
| Независимый верификатор | CoVe: выдуманных сущностей 2.95 → 0.68 | `reviewer.toml` + `post_agent` с `match` |
| Короткий AGENTS.md | −28.64% времени, −16.58% токенов | 20–40 строк правил, без пересказа кода |
| Гейт «сделано» | ложные «готово» 17% → 0 | `post_tool` (читать `returncode`) + `post_agent` deny |
| Thinking | высший effort до 42× дороже, часто хуже | `thinking = "medium"`, эскалация после провала |
| `system_prompt_id = "lean"` | **ничего не даёт** — это профиль Lean 4 | не трогать |

Текущее состояние окружения (2026-12-02) `[п]`: `vibe 3.2.0`, основная модель `deepseek-v4-1-flash-1017`, план `EDU` (`has_paid_vibe_entitlement: false`), хуков нет, плагинов нет, скиллов 2, субагенты `coder`/`planner`/`scout`. В `[tools.bash] allowlist_extra` есть `"rm"` — требует проверки.

---

## 7. Что из этого попадает в проект

- **В код оболочки:** правила валидации (kesslernity), UX статусов (agent-of-empires regex + OSC), идеи PTY-адаптеров (Orca).
- **В каталог пакетов:** `clovnrian/mistral-vibe-superpowers`, `tzuV/SKILLS4VIBE`, `anthropics/skills`, `obra/superpowers`, точечно `ECC`/`wshobson`.
- **Как «поставить рядом»:** `rtk`, `headroom`, `impeccable`, `session-migrate`, `agent-standup`.
- **Не берём вообще:** `agency-agents` (промпты без кода), `agent-desks`, `hooks-mastery`, шлюзы со спуфингом ключа.
