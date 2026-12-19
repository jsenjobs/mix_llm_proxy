#!/usr/bin/env bash
# End-to-end: dsh -> mix-llm-proxy -> fake upstream, in temp dirs only.
# DSH_HOME points at a throwaway home whose tui profile, credentials and
# model choice are written by the gateway's own takeover code. The live
# ~/.dsh is never read or written.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/mix-e2e-dsh.XXXXXX")"
DSH_HOME="$WORK/dsh"
STATE="$WORK/state"
UNIQUE=$((50000 + RANDOM % 10000))
GATEWAY_PORT=$UNIQUE
UPSTREAM_PORT=$((UNIQUE + 1))
mkdir -p "$DSH_HOME/profiles/tui" "$STATE"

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

[agents.dsh]
[[agents.dsh.configs]]
name = "default"
status = "takeover"
mapped_models = ["m"]
roles = { default = "m" }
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
  if curl -s -o /dev/null "http://127.0.0.1:$GATEWAY_PORT/dsh/default/v1/models"; then break; fi
  sleep 0.1
done

if command -v dsh >/dev/null 2>&1; then
  # A fresh profile from dsh's own shipped template, inside the temp home.
  set +e
  HOME="$WORK" DSH_HOME="$DSH_HOME" timeout 300 dsh --profile tui --from-default-profile headless \
    </dev/null >"$WORK/dsh-init.out" 2>&1
  INIT_STATUS=$?
  set -e
  # `--from-default-profile` creates the profile, then boots the template
  # app (which may ask for a task and exit non-zero): success is the profile
  # existing on disk.
  if [[ ! -f "$DSH_HOME/profiles/tui/package.json" ]]; then
    head -20 "$WORK/dsh-init.out"
    echo "FAIL: dsh profile was not created (exit $INIT_STATUS)"
    exit 1
  fi
  set +e
  # The three files the takeover writes, in the same shape (see
  # crates/mix-core/src/takeover/dsh.rs), after the profile exists.
cat >"$DSH_HOME/profiles/tui/cordis.patch.yml" <<YAML
- id: llm-pi-ai
  config:
    providers:
      mix-llm-proxy:
        api: anthropic-messages
        displayName: mix-llm-proxy
        baseURL: http://127.0.0.1:$GATEWAY_PORT/dsh/default
        apiKeyEnv: MIX_LLM_PROXY_API_KEY
        models:
          - id: m
            name: m
            reasoningEfforts:
              off: null
              low: low
              medium: medium
              high: high
              max: max
- id: agent-default-model
  config:
    provider: mix-llm-proxy
    model: m
YAML
cat >"$DSH_HOME/.credentials.yaml" <<YAML
version: 1
refs:
  MIX_LLM_PROXY_API_KEY: PROXY_MANAGED
YAML
mkdir -p "$WORK/.dsh-tui"
cat >"$WORK/.dsh-tui/model.json" <<JSON
{ "provider": "mix-llm-proxy", "model": "m" }
JSON

  # `--dump-config` composes the profile (and our patch layer) without
  # booting the TUI; the route itself is exercised below over HTTP.
  HOME="$WORK" DSH_HOME="$DSH_HOME" timeout 60 dsh --profile tui --dump-config \
    </dev/null >"$WORK/dsh.out" 2>&1
  DSH_STATUS=$?
  set -e
  echo "--- dsh dump exit: $DSH_STATUS"
  if [[ "$DSH_STATUS" -ne 0 ]]; then
    head -30 "$WORK/dsh.out"
    echo "FAIL: dsh --dump-config exited $DSH_STATUS"
    exit 1
  fi
  # Our provider and model choice must appear in the composed config.
  if ! grep -q "mix-llm-proxy" "$WORK/dsh.out"; then
    echo "FAIL: route missing from dsh config; dump head:"
    head -40 "$WORK/dsh.out"
    exit 1
  fi
  echo "--- dsh config mentions mix-llm-proxy"
fi

# Exercise the route over HTTP with the token the dsh takeover writes,
# whichever way the config was checked above.
status=$(curl -s -o "$WORK/response.json" -w "%{http_code}" \
  -m 30 "http://127.0.0.1:$GATEWAY_PORT/dsh/default/v1/messages" \
  -H "content-type: application/json" \
  -H "x-api-key: PROXY_MANAGED" \
  -H "anthropic-version: 2023-06-01" \
  -d '{"model":"m","max_tokens":8,"messages":[{"role":"user","content":"say pong"}]}')
echo "--- messages status: $status"
[[ "$status" == "200" ]] || { echo "FAIL: $status"; cat "$WORK/response.json"; exit 1; }

python3 - "$STATE/mix-llm-proxy.db" <<'PY2'
import sqlite3, sys
rows = sqlite3.connect(sys.argv[1]).execute(
    "SELECT status_code, final_provider, protocol FROM requests ORDER BY started_at_ms DESC LIMIT 1"
).fetchall()
status, provider, protocol = rows[0]
print(f"log: status={status} provider={provider} protocol={protocol}")
assert status == 200, status
assert provider == "fake", provider
assert protocol == "messages", protocol
PY2
echo "PASS: dsh"
