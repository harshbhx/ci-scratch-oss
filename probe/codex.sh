set -u
FAKE="$RUNNER_TEMP/fake"; mkdir -p "$FAKE"; cp probe/fake.js "$FAKE/"
printf '#!/bin/sh\nexec node "%s/fake.js" "$@"\n' "$FAKE" > "$FAKE/tabularis"; chmod +x "$FAKE/tabularis"
git clone -q --depth 1 -b pr2216-src https://github.com/harshbhx/ci-scratch-oss.git "$RUNNER_TEMP/src"
mkdir -p "$RUNNER_TEMP/elsewhere"; cd "$RUNNER_TEMP/elsewhere"
export DUMMY_KEY=dummy
run() {
  label="$1"; export CODEX_HOME="$RUNNER_TEMP/codex-$2"; mkdir -p "$CODEX_HOME"; rm -f "$FAKE/started.log"
  echo "################ $label"
  codex plugin marketplace add "$RUNNER_TEMP/src" 2>&1 | tail -3
  codex plugin add tabularis@tabularis 2>&1 | tail -3
  echo "--- mcp list"; codex mcp list 2>&1 | head
  timeout 60 codex exec --skip-git-repo-check -c model_provider=dummy -c 'model_providers.dummy={name="dummy",base_url="http://127.0.0.1:9/v1",env_key="DUMMY_KEY",request_max_retries=1,stream_max_retries=1}' "hi" > exec.log 2>&1
  echo "exit $?"; grep -i -E "mcp|tabularis|launcher" exec.log | head
  echo "--- fake server started:"; cat "$FAKE/started.log" 2>/dev/null || echo "NO"
}
codex --version
TABULARIS_EXECUTABLE="$FAKE/tabularis" run "PR as is, TABULARIS_EXECUTABLE set" a
PATH="$FAKE:$PATH" run "control: fake on PATH, no override" b
node -e 'const f=process.argv[1],j=require(f);j.mcpServers.tabularis.env_vars=["TABULARIS_EXECUTABLE","TABULARIS_BIN"];require("fs").writeFileSync(f,JSON.stringify(j))' "$RUNNER_TEMP/src/agent-plugins/codex/.mcp.json"
TABULARIS_EXECUTABLE="$FAKE/tabularis" run "control: env_vars added to .mcp.json, TABULARIS_EXECUTABLE set" c
