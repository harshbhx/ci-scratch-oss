set -u
FAKE="$RUNNER_TEMP/fake"; mkdir -p "$FAKE"; cp probe/fake.js "$FAKE/"
if [ "$RUNNER_OS" = Windows ]; then
  printf '@node "%%~dp0fake.js" %%*\r\n' > "$FAKE/tabularis.cmd"; export TABULARIS_EXECUTABLE="$(cygpath -w "$FAKE/tabularis.cmd")"
else
  printf '#!/bin/sh\nexec node "%s/fake.js" "$@"\n' "$FAKE" > "$FAKE/tabularis"; chmod +x "$FAKE/tabularis"; export TABULARIS_EXECUTABLE="$FAKE/tabularis"
fi
cd "$RUNNER_TEMP"
for links in false true; do
  echo "################ core.symlinks=$links"
  export CLAUDE_CONFIG_DIR="$RUNNER_TEMP/claude-$links"; mkdir -p "$CLAUDE_CONFIG_DIR"; rm -f "$FAKE/started.log"
  git config --global core.symlinks $links
  claude --version
  claude plugin marketplace add "https://github.com/harshbhx/ci-scratch-oss.git#pr2216-src" 2>&1 | tail -3
  claude plugin install tabularis@tabularis 2>&1 | tail -3
  P=$(dirname "$(find "$CLAUDE_CONFIG_DIR/plugins/cache" -name .mcp.json | head -1)")
  echo "--- installed tree"; find "$P/bin" "$P/skills" -exec ls -ld {} \; | awk '{print $1, $5, $NF}'
  echo "--- head of launcher"; head -c 200 "$P/bin/tabularis-mcp-launcher.mjs"; echo
  echo "--- mcp list"; timeout 60 claude mcp list 2>&1 | tail -5
  echo "--- fake started:"; cat "$FAKE/started.log" 2>/dev/null || echo no
  claude plugin details tabularis@tabularis 2>&1 | head -30
  echo "--- with a user-scope server of the same name (what Install Config writes)"
  claude mcp add -s user tabularis -- "$TABULARIS_EXECUTABLE" --mcp 2>&1 | tail -1
  timeout 60 claude mcp list 2>&1 | tail -5
done
