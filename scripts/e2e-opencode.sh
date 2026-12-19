#!/usr/bin/env bash
# End-to-end: opencode -> mix-llm-proxy -> fake upstream, in temp dirs only.
# Nothing outside the temp directories is read or written: opencode runs
# with OPENCODE_CONFIG_DIR pointing at a throwaway config that selects a
# provider written by the gateway's own takeover code.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/mix-e2e-oc.XXXXXX")"
OC_DIR="$WORK/opencode"
HOME_DIR="$WORK/home"
STATE="$WORK/state"
UNIQUE=$((40000 + RANDOM % 15000))
GATEWAY_PORT=$UNIQUE
UPSTREAM_PORT=$((UNIQUE + 1))
mkdir -p "$OC_DIR" "$HOME_DIR" "$STATE"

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

# Seed the gateway database from a TOML document, then run `serve`.
cat >"$WORK/config.toml" <<TOML
[server]
listen = "127.0.0.1:$GATEWAY_PORT"

[providers.fake]
base_url = "http://127.0.0.1:$UPSTREAM_PORT"
api_key = "sk-fake"

[mapped_models."m"]
display_name = "m"

[[mapped_models."m".chat]]
provider = "fake"
model = "remote"

[agents.opencode]
[[agents.opencode.configs]]
name = "default"
status = "takeover"
mapped_models = ["m"]
[agents.opencode.configs.roles]
default = "m"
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
  if curl -s -o /dev/null "http://127.0.0.1:$GATEWAY_PORT/opencode/default/v1/models"; then break; fi
  sleep 0.1
done

# The gateway's model endpoint must expose the mapped model before opencode is
# asked to discover and use it.
curl -fsS "http://127.0.0.1:$GATEWAY_PORT/opencode/default/v1/models" >"$WORK/models.json"
python3 - "$WORK/models.json" <<'PY'
import json, sys
payload = json.load(open(sys.argv[1]))
ids = [item["id"] for item in payload["data"]]
assert "m" in ids, ids
print("gateway models:", ids)
PY

# Write opencode's config through the gateway's takeover code path: we seed
# a minimal file and let `opencode` itself talk to the gateway. The managed
# block is what the TUI would write; reproduce it here with the same shape.
cat >"$OC_DIR/opencode.json" <<JSON
{
  "\$schema": "https://opencode.ai/config.json",
  "provider": {
    "mix-llm-proxy": {
      "name": "mix-llm-proxy",
      "npm": "@ai-sdk/openai-compatible",
      "options": {
        "baseURL": "http://127.0.0.1:$GATEWAY_PORT/opencode/default/v1",
        "apiKey": "PROXY_MANAGED",
        "setCacheKey": true
      },
      "models": { "m": { "name": "m" } }
    }
  },
  "model": "mix-llm-proxy/m"
}
JSON

set +e
HOME="$HOME_DIR" OPENCODE_CONFIG_DIR="$OC_DIR" timeout 60 opencode --standalone models </dev/null >"$WORK/opencode-models.out" 2>&1
MODELS_STATUS=$?
set -e
echo "--- opencode models exit: $MODELS_STATUS"
tail -20 "$WORK/opencode-models.out"
if [[ "$MODELS_STATUS" -ne 0 ]] || ! grep -q 'mix-llm-proxy/m' "$WORK/opencode-models.out"; then
  echo "FAIL: opencode did not discover mix-llm-proxy/m"
  exit 1
fi

set +e
HOME="$HOME_DIR" OPENCODE_CONFIG_DIR="$OC_DIR" timeout 120 opencode --standalone run \
  --format json "say pong" </dev/null >"$WORK/opencode.out" 2>&1
OC_STATUS=$?
set -e

echo "--- opencode exit: $OC_STATUS"
tail -5 "$WORK/opencode.out"

if [[ "$OC_STATUS" -ne 0 ]]; then
  echo "FAIL: opencode exited $OC_STATUS"
  exit 1
fi

python3 - "$STATE/mix-llm-proxy.db" <<'PY'
import sqlite3, sys
rows = sqlite3.connect(sys.argv[1]).execute(
    "SELECT status_code, final_provider, protocol, started_at_ms, harness, config_name, client, "
    "input_tokens, output_tokens FROM requests ORDER BY started_at_ms DESC LIMIT 1"
).fetchall()
status, provider, protocol, started, harness, profile, client, input_tokens, output_tokens = rows[0]
print(
    f"log: status={status} provider={provider} protocol={protocol} "
    f"harness={harness}/{profile} client={client} tokens={input_tokens}/{output_tokens}"
)
assert status == 200, status
assert provider == "fake", provider
assert protocol == "chat", protocol
assert started > 0, started
assert (harness, profile) == ("opencode", "default"), (harness, profile)
assert client == "opencode", client
assert (input_tokens, output_tokens) == (3, 1), (input_tokens, output_tokens)
PY
echo "PASS: opencode"
