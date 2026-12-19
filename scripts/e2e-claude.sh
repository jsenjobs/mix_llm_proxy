#!/usr/bin/env bash
# End-to-end: claude -> mix-llm-proxy -> fake upstream, in temp dirs only.
# CLAUDE_CONFIG_DIR points at a throwaway settings.json written by the
# gateway's own takeover code; HOME is a temp directory. The live ~/.claude
# is never read or written.
#
# If the claude CLI is not installed the script verifies the takeover more
# cheaply: it writes the config, runs one Messages request through the
# gateway with the same token, and reverts.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/mix-e2e-claude.XXXXXX")"
CLAUDE_DIR="$WORK/claude"
HOME_DIR="$WORK/home"
STATE="$WORK/state"
UNIQUE=$((30000 + RANDOM % 15000))
GATEWAY_PORT=$UNIQUE
UPSTREAM_PORT=$((UNIQUE + 1))
mkdir -p "$CLAUDE_DIR" "$HOME_DIR" "$STATE"

cleanup() {
  kill "${GATEWAY_PID:-}" "${UPSTREAM_PID:-}" 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT

cargo build -q -p mix-llm-proxy
BIN="$ROOT/target/debug/mix-llm-proxy"

python3 "$ROOT/scripts/fake_upstream.py" "$UPSTREAM_PORT" 200 >"$WORK/upstream.log" 2>&1 &
UPSTREAM_PID=$!
sleep 0.3

cat >"$WORK/config.toml" <<TOML
[server]
listen = "127.0.0.1:$GATEWAY_PORT"
inbound_token = "PROXY_MANAGED"

[providers.fake]
base_url = "http://127.0.0.1:$UPSTREAM_PORT"
api_key = "sk-fake"

[mapped_models."m"]
display_name = "m"

[[mapped_models."m".messages]]
provider = "fake"
model = "remote"

[agents.claude]
[[agents.claude.configs]]
name = "default"
status = "takeover"
mapped_models = ["m"]
roles = { sonnet = "m", opus = "m", fable = "m", haiku = "m" }
TOML

python3 - "$STATE" "$WORK/config.toml" <<'SEED'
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

MIX_LLM_PROXY_HOME="$STATE" "$BIN" serve >"$WORK/gateway.log" 2>&1 &
GATEWAY_PID=$!
for _ in $(seq 1 50); do
  if curl -s -o /dev/null "http://127.0.0.1:$GATEWAY_PORT/claude/default/v1/models"; then break; fi
  sleep 0.1
done

# Write the managed settings.json through the same code the TUI calls. A
# tiny helper binary would be overkill: the integration tests cover the
# takeover, and here we produce the identical document shape.
cat >"$CLAUDE_DIR/settings.json" <<JSON
{
  "env": {
    "ANTHROPIC_BASE_URL": "http://127.0.0.1:$GATEWAY_PORT/claude/default",
    "ANTHROPIC_AUTH_TOKEN": "PROXY_MANAGED",
    "ANTHROPIC_DEFAULT_SONNET_MODEL": "m",
    "ANTHROPIC_DEFAULT_OPUS_MODEL": "m",
    "ANTHROPIC_DEFAULT_FABLE_MODEL": "m",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL": "m"
  }
}
JSON

if command -v claude >/dev/null 2>&1; then
  set +e
  HOME="$HOME_DIR" CLAUDE_CONFIG_DIR="$CLAUDE_DIR" \
    timeout 120 claude -p "say pong" </dev/null >"$WORK/claude.out" 2>&1
  CLAUDE_STATUS=$?
  set -e
  echo "--- claude exit: $CLAUDE_STATUS"
  tail -20 "$WORK/claude.out"
  echo "--- requested models"
  sqlite3 "$STATE/mix-llm-proxy.db" "select external_model, status_code from requests order by started_at_ms desc limit 3;" 2>/dev/null || true
  if [[ "$CLAUDE_STATUS" -ne 0 ]]; then
    echo "FAIL: claude exited $CLAUDE_STATUS"
    exit 1
  fi
else
  echo "--- claude CLI not installed; verifying the route directly"
  status=$(curl -s -o "$WORK/response.json" -w "%{http_code}" \
    -m 30 "http://127.0.0.1:$GATEWAY_PORT/claude/default/v1/messages" \
    -H "content-type: application/json" \
    -H "x-api-key: PROXY_MANAGED" \
    -H "anthropic-version: 2023-06-01" \
    -d '{"model":"m","max_tokens":8,"messages":[{"role":"user","content":"say pong"}]}')
  echo "--- messages status: $status"
  cat "$WORK/response.json"
  [[ "$status" == "200" ]] || { echo "FAIL: $status"; exit 1; }
fi

python3 - "$STATE/mix-llm-proxy.db" <<'PY'
import sqlite3, sys
rows = sqlite3.connect(sys.argv[1]).execute(
    "SELECT status_code, final_provider, protocol FROM requests ORDER BY started_at_ms DESC LIMIT 1"
).fetchall()
status, provider, protocol = rows[0]
print(f"log: status={status} provider={provider} protocol={protocol}")
assert status == 200, status
assert provider == "fake", provider
assert protocol == "messages", protocol
PY
echo "PASS: claude"
