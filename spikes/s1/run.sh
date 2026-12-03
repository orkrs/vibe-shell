#!/usr/bin/env bash
# SP-1 (docs/09-engineering-plan.md §5.1): лизинг PTY `vibe --resume X` ↔ `vibe-app-server`.
# Всё на КОПИИ Vibe home. Модели промпты не отправляются: PTY только поднимается,
# RPC — initialize/initialized/list/lease/states/resume. У каждого шага timeout.
#
#   SRC=~/.vibe COPY=/tmp/sp1-vibe ./run.sh            # все пять сценариев
#   ./run.sh A|B|C|D|E                                 # один сценарий
#
# Сценарии: A — PTY на свободной сессии; B — PTY держит лиз, RPC resume (отказ);
# C — RPC держит лиз, затем PTY --resume (обратный порядок); D — уведомления
# session/lease/updated; E — после выхода PTY тот же resume проходит.
set -uo pipefail
SRC=${SRC:-$HOME/.vibe}
COPY=${COPY:-/tmp/sp1-vibe}
HERE=$(cd "$(dirname "$0")" && pwd)
LOGS=$HERE/logs
TUI_TIMEOUT=${TUI_TIMEOUT:-75}
MARKER=$(printf '\033]7501;state=')
mkdir -p "$LOGS"
export VIBE_HOME=$COPY

say() { printf '\n=== %s\n' "$*"; }
# Процессы, поднятые этим скриптом (все с VIBE_HOME=$COPY), убиваются в конце.
cleanup() {
  mine() { # pid'ы, у которых VIBE_HOME=$COPY (чужие копии и чужие агенты не трогаем)
    for p in $(pgrep -f 'vibe-app-server|pty_probe\.py|rpc_probe\.py|vibe --resume' 2>/dev/null); do
      tr '\0' '\n' < "/proc/$p/environ" 2>/dev/null | grep -qxF "VIBE_HOME=$COPY" && echo "$p"
    done
  }
  local p
  for p in $(mine); do kill -TERM "$p" 2>/dev/null && echo "TERM pid=$p"; done
  sleep 2
  for p in $(mine); do kill -KILL "$p" 2>/dev/null && echo "KILL pid=$p"; done
}
trap cleanup EXIT

[ -d "$COPY" ] || rsync -a "$SRC/" "$COPY/"
# В копии flock не наследуется: лизы-файлы исходного home здесь «мертвы» и первый
# же старт vibe их вычищает (это и есть Ф1 ниже). Поэтому ждём пустой active/.
say "0. копия $COPY, лизы в копии: $(ls "$COPY/logs/session/active"/*.lock 2>/dev/null | wc -l)"

pick_root() { # $1 = сколько, печатает id корневых idle-сессий без lock.json
  python3 - "$COPY" "$1" <<'PY'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1]) / "logs" / "session"
want = int(sys.argv[2]); out = []
for d in sorted((root / "unified").iterdir()):
    p = d / "listing-summary.json"
    if not p.is_file():
        continue
    try:
        e = json.loads(p.read_text())["entry"]
    except Exception:
        continue
    ident, sess = e.get("identity", {}), e.get("session", {})
    if ident.get("depth") != 0 or sess.get("status", {}).get("type") != "idle":
        continue
    if (root / "active" / f"{ident['session_id']}.lock.json").exists():
        continue
    out.append(ident["session_id"])
    if len(out) == want:
        break
print("\n".join(out))
PY
}

mapfile -t ROOTS < <(pick_root 3)
SID_A=${ROOTS[0]:-}; SID_B=${ROOTS[0]:-}; SID_C=${ROOTS[1]:-}; SID_D=${ROOTS[2]:-}
say "0. сессии для опытов: A/B=$SID_A C=$SID_C D=$SID_D"

pty() { # $1 log-name $2 timeout $3 keep-alive $4 session-id
  timeout $(( $2 + 30 )) python3 "$HERE/pty_probe.py" --log "$LOGS/$1.log" \
    --timeout "$2" --keep-alive "$3" --marker "$MARKER" \
    -- vibe --resume "$4" > "$LOGS/$1.json" 2> "$LOGS/$1.err"
  python3 -c "import json;d=json.load(open('$LOGS/$1.json'));print({k:d[k] for k in ('pid','marker_seen','marker_at_s','rc')})"
}

gen() { # $1 файл, $2 sid, $3 доп. шаги списком (python-литерал)
  python3 - "$HERE/$1" "$2" <<'PY'
import json, sys
target, sid, extra = sys.argv[1], sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else ""
init = {"send": {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
    "clientInfo": {"name": "vs-sp1-probe", "version": "0.1.0", "entrypoint": "unknown"},
    "capabilities": {"session_states": True}}}}
ready = {"notify": {"jsonrpc": "2.0", "method": "initialized", "params": {}}}
steps = [init, ready] + (eval(extra) if extra else [])
json.dump(steps, open(target, "w"))
PY
}

rpc() { # $1 log-name $2 сценарий
  timeout 120 python3 "$HERE/rpc_probe.py" --scenario "$HERE/$2" \
    --transcript "$LOGS/$1.jsonl" --stderr "$LOGS/$1.err" --timeout 30 \
    > "$LOGS/$1.json" 2> "$LOGS/$1.trace"
}

report() { # $1 log-name
  python3 - "$LOGS/$1.json" <<'PY'
import json, sys
rep = json.load(open(sys.argv[1]))
for i, s in enumerate(rep["steps"]):
    if "sent" in s:
        r = s["response"]; body = None if r is None else r.get("error", r.get("result"))
        print(f"{i} {s['sent']['method']} -> {json.dumps(body, ensure_ascii=False)[:300] if body else '<нет ответа>'}")
    elif "note" in s:
        print(i, "NOTE", s["note"])
    else:
        print(f"{i} notifs={len(s['notifications'])}", [n.get("method") for n in s["notifications"]])
PY
}

only=${1:-all}

if [ "$only" = all ] || [ "$only" = A ]; then
  say "A. PTY --resume $SID_A, модели ничего не шлём"
  pty A_pty "$TUI_TIMEOUT" 2 "$SID_A"
  say "A. активные лизы после выхода PTY:"; ls "$COPY/logs/session/active"/*.lock.json 2>/dev/null || echo "(нет)"
fi

if [ "$only" = all ] || [ "$only" = B ]; then
  say "B. PTY держит лиз $SID_B, затем отдельный vibe-app-server: resume той же сессии"
  ( pty B_pty 210 170 "$SID_B" > "$LOGS/B_pty.out" 2>&1 & echo $! > "$LOGS/B_pty.pid" )
  sleep 12
  say "B. лиз во время живой панели:"; cat "$COPY/logs/session/active/$SID_B.lock.json" 2>/dev/null; echo
  TOP=$(python3 -c "import os;print(os.getppid())")
  gen scenario_b.json "$SID_B" \
    '[{"send":{"jsonrpc":"2.0","id":2,"method":"session/lease/subscribe","params":{}}},{"sleep":800},
      {"send":{"jsonrpc":"2.0","id":3,"method":"session/resume","params":{"sessionId":"'$SID_B'","historyLimit":1}}},
      {"sleep":1200},{"send":{"jsonrpc":"2.0","id":4,"method":"session/states/subscribe","params":{"enabled":true}}},
      {"sleep":1500},{"send":{"jsonrpc":"2.0","id":5,"method":"session/list","params":{"limit":3}}}]'
  rpc B_rpc scenario_b.json; report B_rpc
fi

if [ "$only" = all ] || [ "$only" = C ]; then
  say "C. обратный порядок: RPC-resume $SID_C, затем PTY --resume того же id"
  gen scenario_c.json "$SID_C" \
    '[{"send":{"jsonrpc":"2.0","id":2,"method":"session/resume","params":{"sessionId":"'$SID_C'","historyLimit":1}}},
      {"sleep":60000},{"send":{"jsonrpc":"2.0","id":3,"method":"session/lease/subscribe","params":{}}},{"sleep":500}]'
  ( timeout 110 python3 "$HERE/rpc_probe.py" --scenario "$HERE/scenario_c.json" \
      --transcript "$LOGS/C_rpc.jsonl" --stderr "$LOGS/C_rpc.err" --timeout 40 > "$LOGS/C_rpc.json" 2>&1 & )
  sleep 20
  say "C. лиз держит наш app-server:"; cat "$COPY/logs/session/active/$SID_C.lock.json" 2>/dev/null; echo
  pty C_pty 45 3 "$SID_C"
  say "C. лиз после PTY — не перехвачен, если process_id тот же:"; cat "$COPY/logs/session/active/$SID_C.lock.json" 2>/dev/null; echo
fi

if [ "$only" = all ] || [ "$only" = D ]; then
  say "D. уведомления session/lease/updated при старте PTY на $SID_D"
  gen scenario_d.json "$SID_D" \
    '[{"send":{"jsonrpc":"2.0","id":2,"method":"session/lease/subscribe","params":{}}},
      {"send":{"jsonrpc":"2.0","id":3,"method":"session/states/subscribe","params":{"enabled":true}}},
      {"note":"PTY стартует сейчас"},{"sleep":40000},
      {"send":{"jsonrpc":"2.0","id":4,"method":"session/lease/subscribe","params":{}}},{"sleep":1000}]'
  ( timeout 100 python3 "$HERE/rpc_probe.py" --scenario "$HERE/scenario_d.json" \
      --transcript "$LOGS/D_rpc.jsonl" --stderr "$LOGS/D_rpc.err" --timeout 30 > "$LOGS/D_rpc.json" 2>&1 & )
  sleep 14
  pty D_pty 45 12 "$SID_D"
  sleep 6; report D_rpc
fi

if [ "$only" = all ] || [ "$only" = E ]; then
  say "E. после выхода PTY тот же $SID_D резюмируется через RPC"
  gen scenario_e.json "$SID_D" \
    '[{"send":{"jsonrpc":"2.0","id":2,"method":"session/resume","params":{"sessionId":"'$SID_D'","historyLimit":1}}},
      {"sleep":1500},{"send":{"jsonrpc":"2.0","id":3,"method":"session/lease/subscribe","params":{}}},{"sleep":800}]'
  rpc E_rpc scenario_e.json; report E_rpc
fi

say "итог: лизы в копии после всех опытов:"; ls "$COPY/logs/session/active"/*.lock.json 2>/dev/null || echo "(нет)"
