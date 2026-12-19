#!/usr/bin/env bash
# End-to-end: codex -> mix-llm-proxy -> fake upstream, in a temp CODEX_HOME.
# Nothing outside the temp directories is read or written.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/mix-e2e.XXXXXX")"
HOME_DIR="$WORK/home"
CFG_DIR="$WORK/gateway"
UNIQUE=$((20000 + RANDOM % 20000))
GATEWAY_PORT=$UNIQUE
UPSTREAM_GOOD=$((UNIQUE + 1))
UPSTREAM_BAD=$((UNIQUE + 2))
mkdir -p "$CFG_DIR" "$HOME_DIR/.codex"

cleanup() {
  kill "${GATEWAY_PID:-}" "${GOOD_PID:-}" "${BAD_PID:-}" 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT

cargo build -q -p mix-llm-proxy
BIN="$ROOT/target/debug/mix-llm-proxy"

python3 "$ROOT/scripts/fake_upstream.py" "$UPSTREAM_GOOD" 200 >"$WORK/good.log" 2>&1 &
GOOD_PID=$!
python3 "$ROOT/scripts/fake_upstream.py" "$UPSTREAM_BAD" 500 >"$WORK/bad.log" 2>&1 &
BAD_PID=$!
sleep 0.3

MODE="${1:-success}"
if [[ "$MODE" == "failover" ]]; then
  CHAIN="first = { provider = \"bad\", model = \"remote\" }
second = { provider = \"good\", model = \"remote\" }"
  TARGETS="[[mapped_models.\"m\".responses]]
provider = \"bad\"
model = \"remote\"
[[mapped_models.\"m\".responses]]
provider = \"good\"
model = \"remote\""
elif [[ "$MODE" == "all-fail" ]]; then
  TARGETS="[[mapped_models.\"m\".responses]]
provider = \"bad\"
model = \"remote\"
[[mapped_models.\"m\".responses]]
provider = \"good\"
model = \"remote\""
else
  TARGETS="[[mapped_models.\"m\".responses]]
provider = \"good\"
model = \"remote\""
fi

cat >"$CFG_DIR/config.toml" <<TOML
[server]
listen = "127.0.0.1:$GATEWAY_PORT"

[providers.good]
base_url = "http://127.0.0.1:$UPSTREAM_GOOD"
api_key = "sk-good"

[providers.bad]
base_url = "http://127.0.0.1:$UPSTREAM_BAD"
api_key = "sk-bad"

[mapped_models."m"]
display_name = "m"

$TARGETS

[agents.codex]
[[agents.codex.configs]]
name = "default"
status = "takeover"
mapped_models = ["m"]
[agents.codex.configs.roles]
default = "m"
TOML

if [[ "$MODE" == "all-fail" ]]; then
  # Point the "good" provider at the failing upstream too.
  sed -i '' "s|http://127.0.0.1:$UPSTREAM_GOOD|http://127.0.0.1:$UPSTREAM_BAD|" "$CFG_DIR/config.toml"
fi

# The gateway reads everything from its SQLite database; seed it with the
# generated TOML through the same schema the app uses.
mkdir -p "$WORK/state"
python3 - "$WORK/state" "$CFG_DIR/config.toml" <<'SEED'
import sqlite3, sys
home, config = sys.argv[1], sys.argv[2]
db = sqlite3.connect(home + "/mix-llm-proxy.db")
db.execute("CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL)")
db.execute(
    "INSERT INTO settings (key, value, updated_at) VALUES ('config', ?, 0) "
    "ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    (open(config).read(),),
)
db.commit()
SEED

MIX_LLM_PROXY_HOME="$WORK/state" "$BIN" serve >"$WORK/gateway.log" 2>&1 &
GATEWAY_PID=$!
for _ in $(seq 1 50); do
  if curl -s -o /dev/null "http://127.0.0.1:$GATEWAY_PORT/codex/default/v1/models"; then break; fi
  sleep 0.1
done

cat >"$HOME_DIR/.codex/config.toml" <<TOML
model_provider = "mix"
model = "m"

[model_providers.mix]
name = "mix"
base_url = "http://127.0.0.1:$GATEWAY_PORT/codex/default/v1"
wire_api = "responses"
requires_openai_auth = false
TOML

set +e
CODEX_HOME="$HOME_DIR/.codex" timeout 90 codex exec --skip-git-repo-check --config 'approval_policy="never"' "say pong" </dev/null >"$WORK/codex.out" 2>&1
CODEX_STATUS=$?
set -e

echo "--- codex exit: $CODEX_STATUS"
tail -5 "$WORK/codex.out"

if [[ "$MODE" == "all-fail" ]]; then
  if [[ "$CODEX_STATUS" -eq 0 ]]; then
    echo "FAIL: codex succeeded although every provider failed"
    exit 1
  fi
  echo "PASS: all-fail produced a client error"
  exit 0
fi

if [[ "$CODEX_STATUS" -ne 0 ]]; then
  echo "FAIL: codex exited $CODEX_STATUS"
  exit 1
fi

python3 - "$WORK/state/mix-llm-proxy.db" "$MODE" <<'PY'
import sqlite3, sys
db, mode = sys.argv[1], sys.argv[2]
rows = sqlite3.connect(db).execute(
    "SELECT status_code, final_provider, attempts, failover, protocol FROM requests ORDER BY started_at_ms DESC LIMIT 1"
).fetchall()
status, provider, attempts, failover, protocol = rows[0]
print(f"log: status={status} provider={provider} attempts={attempts} failover={failover} protocol={protocol}")
assert status == 200, status
assert protocol == "responses", protocol
if mode == "failover":
    assert provider == "good", provider
    assert attempts >= 2 and failover == 1, (attempts, failover)
PY
echo "PASS: $MODE"
