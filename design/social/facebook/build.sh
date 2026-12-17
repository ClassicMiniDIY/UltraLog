#!/usr/bin/env bash
# Renders the Facebook assets from src/*.html with headless Chrome.
# Usage: design/social/facebook/build.sh
set -euo pipefail
cd "$(dirname "$0")"
CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
floor=$(cat src/floor.svg.html)
sun=$(cat src/sun.svg.html)

render() { # name width height
  local page="src/.$1.build.html"
  python3 - "$1" "$floor" "$sun" > "$page" <<'PY'
import sys
name, floor, sun = sys.argv[1:4]
print(open(f"src/{name}.html").read().replace("{{FLOOR}}", floor).replace("{{SUN}}", sun))
PY
  "$CHROME" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 \
    --allow-file-access-from-files --virtual-time-budget=3000 \
    --window-size="$2,$3" --screenshot="$PWD/ultralog-facebook-$1.png" "file://$PWD/$page" >/dev/null 2>&1
  rm -f "$page"
  echo "ultralog-facebook-$1.png ($2x$3)"
}

render profile 1080 1080
render cover 1640 924
render share 1200 630
render post 1080 1080
