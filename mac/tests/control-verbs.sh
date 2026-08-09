#!/bin/zsh
# M4 verification: drives every control-channel verb through command.txt and
# asserts on the command-result.txt acks. Headless-friendly — the only visual
# check is an optional win-shot of the scroll-to flash.
# Usage: control-verbs.sh [shot-dir]   (shot-dir defaults to /tmp)
set -u
export PATH="$HOME/.cargo/bin:$HOME/.local/node/bin:$PATH"

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
MAC="$REPO/mac"
APP="$HOME/Library/Application Support/ArtifactViewer"
WATCH="$HOME/Documents/claude_artifacts"
CMD="$APP/command.txt"
RES="$APP/command-result.txt"
SHOTDIR="${1:-/tmp}"
LOG="${TMPDIR:-/tmp}/control-verbs-dev.log"
PASS=0; FAIL=0

# ---------- helpers ----------

send() { # $1 = command text; prints the ack (or TIMEOUT) on stdout
  rm -f "$RES"
  printf '%s' "$1" > "$CMD"
  for i in $(seq 1 30); do
    if [ -f "$RES" ]; then sleep 0.1; cat "$RES"; return 0; fi
    sleep 0.1
  done
  echo '{"status": "TIMEOUT"}'
}

check() { # $1 name, $2 ack, $3 expected status, $4 detail pattern (grep -E)
  local name="$1" ack="$2" want="$3" pat="$4"  # zsh reserves $status
  if echo "$ack" | grep -q "\"status\": \"$want\"" && echo "$ack" | grep -Eq "$pat"; then
    echo "PASS: $name"; PASS=$((PASS+1))
  else
    echo "FAIL: $name (wanted status=$want detail~/$pat/)"; FAIL=$((FAIL+1))
  fi
  echo "$ack" | tr '\n' ' ' | sed 's/  */ /g'; echo
}

# ---------- launch ----------

pkill -f 'target/debug/artifact-viewer' 2>/dev/null
pkill -f 'npm run tauri dev' 2>/dev/null
pkill -f vite 2>/dev/null
sleep 1
lsof -ti :1420 2>/dev/null | xargs kill -9 2>/dev/null
sleep 1

# Line-mode fixture: a plain log renders through the code shell, whose single
# body > pre > code is what scroll-to's line tier requires.
seq -f 'line %g of the m4 scroll fixture' 1 300 > "$WATCH/m4-lines.log"

if [ -n "${TEAMDIR_GUARD:-}" ] || grep -q '"teamDir": *"[^"]' "$APP/settings.json" 2>/dev/null; then
  echo "ABORT: teamDir is set in settings.json — test 6 needs it unset"; exit 1
fi

T0=$(date +%s)
( cd "$MAC" && npm run tauri dev > "$LOG" 2>&1 & )

echo "waiting for app (build + launch)…"
READY=0
for i in $(seq 1 300); do
  if pgrep -f 'target/debug/artifact-viewer' >/dev/null 2>&1; then
    TJ=$(stat -f %m "$APP/tabs.json" 2>/dev/null || echo 0)
    if [ "$TJ" -ge "$T0" ]; then READY=1; break; fi
  fi
  sleep 1
done
if [ "$READY" -ne 1 ]; then
  echo "ABORT: app never became ready — tail of $LOG:"; tail -20 "$LOG"; exit 1
fi
sleep 2  # control watcher armed just after the first rescan

# ---------- verbs ----------

# 1. show by bare name; current.txt must follow
ACK=$(send 'show warehouse-procs.sql')
check "1 show warehouse-procs.sql" "$ACK" ok 'warehouse-procs\.sql'
sleep 0.3
if [ "$(cat "$APP/current.txt")" = "$WATCH/warehouse-procs.sql" ]; then
  echo "PASS: 1b current.txt -> warehouse-procs.sql"; PASS=$((PASS+1))
else
  echo "FAIL: 1b current.txt is $(cat "$APP/current.txt")"; FAIL=$((FAIL+1))
fi

# 2. show a file that doesn't exist
ACK=$(send 'show nope.md')
check "2 show nope.md" "$ACK" error 'not found: nope\.md'

# 3. scroll-to a proc name on the SQL view (text tier — SQL view has no headings)
ACK=$(send 'scroll-to spWAREHOUSE_RECONCILE_NIGHTLY')
check "3 scroll-to proc name" "$ACK" ok 'scrolled to (heading|first match)'
"$REPO/mac/tests/win-shot.sh" "$SHOTDIR/m4-scroll-flash.png" || echo "WARN: win-shot failed"

# 4. scroll-to 172 on the SQL view: its pre>code blocks sit inside <section>s,
# so the line tier (single body > pre > code) is unavailable — expect the
# C#-faithful fallthrough (text match on a "line 172" label, or not-found).
ACK=$(send 'scroll-to 172')
if echo "$ACK" | grep -q 'scrolled to line(s) 172'; then
  echo "NOTE: line tier unexpectedly ran on the SQL view"; check "4 scroll-to 172 (sql)" "$ACK" ok 'lines'
elif echo "$ACK" | grep -Eq 'scrolled to first match|nothing matching'; then
  echo "PASS: 4 scroll-to 172 (sql) — C#-faithful fallthrough"; PASS=$((PASS+1))
  echo "$ACK" | tr '\n' ' '; echo
else
  echo "FAIL: 4 scroll-to 172 (sql)"; echo "$ACK"; FAIL=$((FAIL+1))
fi

# 4b. line tier positively, on a code-shell artifact
ACK=$(send 'show m4-lines.log')
check "4b show m4-lines.log" "$ACK" ok 'm4-lines\.log'
sleep 1  # let the code shell render before injecting
ACK=$(send 'scroll-to 172')
check "4c scroll-to 172 (log)" "$ACK" ok 'scrolled to line\(s\) 172'
ACK=$(send 'scroll-to 100-120')
check "4d scroll-to 100-120 (log)" "$ACK" ok 'scrolled to line\(s\) 100-120'

# 5. copy a named text artifact, then prove the clipboard holds its source
ACK=$(send 'copy welcome.md')
check "5 copy welcome.md" "$ACK" ok 'copied [0-9,]+ lines'
FIRST=$(pbpaste | head -1)
if [ "$FIRST" = "$(head -1 "$WATCH/welcome.md")" ]; then
  echo "PASS: 5b pbpaste first line matches welcome.md"; PASS=$((PASS+1))
else
  echo "FAIL: 5b pbpaste first line: $FIRST"; FAIL=$((FAIL+1))
fi

# 6. share with no team folder — must fail with a message, never a dialog
ACK=$(send 'share --move')
check "6 share --move, no team dir" "$ACK" error 'no team folder'

# 7. focus
ACK=$(send 'focus')
check "7 focus" "$ACK" ok '"detail": "focused"'

# 8. two commands back to back — the contract is one command per write, so
# write, take the ack, immediately write the next (exercises the batch loop's
# sequential consumption)
ACK=$(send 'show warehouse-procs.sql')
check "8a show (sequential)" "$ACK" ok 'warehouse-procs\.sql'
ACK=$(send 'copy')
check "8b copy current (sequential)" "$ACK" ok 'copied [0-9,]+ lines'

# 9. pdf (M5): prints the current artifact beside its source
rm -f "$WATCH/warehouse-procs.pdf"
ACK=$(send 'pdf')
check "9 pdf current artifact" "$ACK" ok 'warehouse-procs\.pdf'
rm -f "$WATCH/warehouse-procs.pdf"

# 10. unknown verb lists the vocabulary
ACK=$(send 'frobnicate now')
check "10 unknown verb" "$ACK" error 'capture \| show \| scroll-to \| pdf \| copy \| share \| focus'

# ---------- teardown ----------

pkill -f 'target/debug/artifact-viewer' 2>/dev/null
pkill -f 'npm run tauri dev' 2>/dev/null
pkill -f vite 2>/dev/null
sleep 1
lsof -ti :1420 2>/dev/null | xargs kill -9 2>/dev/null

echo
echo "== control-verbs: $PASS passed, $FAIL failed =="
[ "$FAIL" -eq 0 ]
