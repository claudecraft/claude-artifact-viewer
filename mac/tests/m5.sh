#!/bin/zsh
# M5 verification: capture (WKWebView snapshot → PNG), pdf (NSPrintOperation,
# paginated), clipboard image copy, zoom persistence + reapply-on-load.
# Headless-friendly; the only visual artifact is a win-shot beside the capture
# for eyeball comparison. Usage: m5.sh [shot-dir]   (defaults to /tmp)
set -u
export PATH="$HOME/.cargo/bin:$HOME/.local/node/bin:$PATH"

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
MAC="$REPO/mac"
APP="$HOME/Library/Application Support/ArtifactViewer"
WATCH="$HOME/Documents/claude_artifacts"
CMD="$APP/command.txt"
RES="$APP/command-result.txt"
SHOTDIR="${1:-/tmp}"
LOG="${TMPDIR:-/tmp}/m5-dev.log"
PASS=0; FAIL=0

# ---------- helpers ----------

send() { # $1 = command text; prints the ack (or TIMEOUT) on stdout
  rm -f "$RES"
  printf '%s' "$1" > "$CMD"
  for i in $(seq 1 150); do
    if [ -f "$RES" ]; then sleep 0.1; cat "$RES"; return 0; fi
    sleep 0.1
  done
  echo '{"status": "TIMEOUT"}'
}

check() { # $1 name, $2 ack, $3 expected status, $4 detail pattern (grep -E)
  local name="$1" ack="$2" want="$3" pat="$4"
  if echo "$ack" | grep -q "\"status\": \"$want\"" && echo "$ack" | grep -Eq "$pat"; then
    echo "PASS: $name"; PASS=$((PASS+1))
  else
    echo "FAIL: $name (wanted status=$want detail~/$pat/)"; FAIL=$((FAIL+1))
  fi
  echo "$ack" | tr '\n' ' ' | sed 's/  */ /g'; echo
}

assert() { # $1 name, $2 condition result (0 = pass)
  if [ "$2" -eq 0 ]; then echo "PASS: $1"; PASS=$((PASS+1));
  else echo "FAIL: $1"; FAIL=$((FAIL+1)); fi
}

# ---------- launch ----------

pkill -f 'target/debug/artifact-viewer' 2>/dev/null
pkill -f 'npm run tauri dev' 2>/dev/null
pkill -f vite 2>/dev/null
sleep 1
lsof -ti :1420 2>/dev/null | xargs kill -9 2>/dev/null
sleep 1

# Fixtures the assertions lean on
if [ ! -f "$WATCH/warehouse-procs.sql" ] && [ -f "$REPO/docs/examples/fixtures/warehouse-procs.sql" ]; then
  cp "$REPO/docs/examples/fixtures/warehouse-procs.sql" "$WATCH/"
fi
for f in warehouse-procs.sql m1-dot.png m1-clip.mp4; do
  if [ ! -f "$WATCH/$f" ]; then echo "ABORT: fixture $f missing from $WATCH"; exit 1; fi
done
rm -f "$WATCH/warehouse-procs.pdf" "$APP/capture.png"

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

# ---------- 1. capture (default path) ----------

ACK=$(send 'show warehouse-procs.sql')
check "1a show warehouse-procs.sql" "$ACK" ok 'warehouse-procs\.sql'

ACK=$(send 'capture')
check "1b capture (default path)" "$ACK" ok 'capture\.png'
PNG="$APP/capture.png"
[ -f "$PNG" ]; assert "1c capture.png exists" $?
MAGIC=$(head -c 8 "$PNG" 2>/dev/null | xxd -p)
[ "$MAGIC" = "89504e470d0a1a0a" ]; assert "1d PNG magic bytes" $?
SIZE=$(stat -f %z "$PNG" 2>/dev/null || echo 0)
[ "$SIZE" -gt 20000 ]; assert "1e capture non-trivial size ($SIZE bytes)" $?

# Visual spot-check pair: WKWebView snapshot vs the whole-window screenshot
cp "$PNG" "$SHOTDIR/m5-capture.png" 2>/dev/null
"$REPO/mac/tests/win-shot.sh" "$SHOTDIR/m5-window.png" || echo "WARN: win-shot failed"

# ---------- 2. capture (explicit path) ----------

ACK=$(send "capture $SHOTDIR/m5-explicit.png")
check "2a capture explicit path" "$ACK" ok 'm5-explicit\.png'
MAGIC=$(head -c 8 "$SHOTDIR/m5-explicit.png" 2>/dev/null | xxd -p)
[ "$MAGIC" = "89504e470d0a1a0a" ]; assert "2b explicit capture is a PNG" $?

# ---------- 3. pdf (default beside the source, must paginate) ----------

ACK=$(send 'pdf')
check "3a pdf warehouse-procs.sql" "$ACK" ok 'warehouse-procs\.pdf'
PDF="$WATCH/warehouse-procs.pdf"
[ -f "$PDF" ]; assert "3b pdf beside the source" $?
HEAD5=$(head -c 5 "$PDF" 2>/dev/null)
[ "$HEAD5" = "%PDF-" ]; assert "3c %PDF magic" $?
SIZE=$(stat -f %z "$PDF" 2>/dev/null || echo 0)
[ "$SIZE" -gt 20480 ]; assert "3d pdf > 20 KB ($SIZE bytes)" $?
PAGES=$(strings "$PDF" | grep -oE '/Type ?/Page[^s]' | wc -l | tr -d ' ')
COUNT=$(strings "$PDF" | grep -oE '/Count [0-9]+' | grep -oE '[0-9]+' | sort -n | tail -1)
echo "  (page objects: $PAGES, /Count: ${COUNT:-none})"
[ "${PAGES:-0}" -gt 1 ] || [ "${COUNT:-0}" -gt 1 ]; assert "3e multi-page (pagination)" $?

# ---------- 4. pdf refusal on non-printables ----------

ACK=$(send 'show m1-clip.mp4')
check "4a show m1-clip.mp4" "$ACK" ok 'm1-clip\.mp4'
ACK=$(send 'pdf')
check "4b pdf on mp4 refused" "$ACK" error "can't print \.mp4"

# ---------- 5. clipboard image copy ----------

ACK=$(send 'copy m1-dot.png')
check "5a copy m1-dot.png" "$ACK" ok 'copied image'
CLIP=$(osascript -e 'clipboard info' 2>/dev/null)
echo "  (clipboard info: ${CLIP:0:120})"
echo "$CLIP" | grep -qiE 'TIFF|PNG|picture'; assert "5b clipboard holds an image class" $?

# ---------- 6. zoom: persistence + reapply on navigation ----------

ACK=$(send 'zoom in')   # dev-only test hook driving the View-menu zoom fns
check "6a zoom in" "$ACK" ok 'zoom 110%'
grep -q '"zoom": "1.1"' "$APP/settings.json"; assert "6b settings.json zoom=1.1" $?

ACK=$(send 'show welcome.md')
check "6c show welcome.md (renavigate)" "$ACK" ok 'welcome\.md'
sleep 2
grep -q '\[zoom\] set_zoom(1.1)' "$LOG"; assert "6d set_zoom(1.1) reapplied on load" $?

ACK=$(send 'zoom reset')
check "6e zoom reset" "$ACK" ok 'zoom 100%'
grep -q '"zoom": "1"' "$APP/settings.json"; assert "6f settings.json zoom=1" $?

# ---------- teardown ----------

rm -f "$WATCH/warehouse-procs.pdf"
pkill -f 'target/debug/artifact-viewer' 2>/dev/null
pkill -f 'npm run tauri dev' 2>/dev/null
pkill -f vite 2>/dev/null
sleep 1
lsof -ti :1420 2>/dev/null | xargs kill -9 2>/dev/null

echo
echo "== m5: $PASS passed, $FAIL failed =="
[ "$FAIL" -eq 0 ]
