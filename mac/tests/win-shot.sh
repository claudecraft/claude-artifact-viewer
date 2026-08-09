#!/bin/zsh
# Capture the Artifact Viewer window by CGWindowID — works even when the window
# is occluded or on another Space, so verification never has to interrupt the
# user's foreground work. Usage: win-shot.sh <output.png>
set -e
OUT="$1"
WID=$(swift - <<'EOF'
import Foundation
import CoreGraphics
let opts: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
guard let list = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) as NSArray? as? [[String: Any]] else {
    exit(1)
}
for w in list {
    if let owner = w["kCGWindowOwnerName"] as? String,
       owner == "Artifact Viewer" || owner == "artifact-viewer",
       let id = w["kCGWindowNumber"] as? Int,
       let bounds = w["kCGWindowBounds"] as? [String: Any],
       let h = bounds["Height"] as? Double, h > 100 {
        print(id)
        break
    }
}
EOF
)
if [ -z "$WID" ]; then
  echo "window not found" >&2
  exit 1
fi
screencapture -o -x -l "$WID" "$OUT"
echo "captured window $WID -> $OUT"
