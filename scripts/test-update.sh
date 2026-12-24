#!/usr/bin/env bash
# Updates the per-user install in ~/.local/opt/yarumi-photo through its own window, on a virtual display, from a package
# served on this computer (CI; needs Xvfb, xdotool, imagemagick and python3):
#   scripts/test-update.sh dist/yarumi-photo-<v>-linux-x86_64.tar.gz
set -euo pipefail

dir="$HOME/.local/opt/yarumi-photo"
log="$(mktemp)"
python3 "$(dirname "$0")/fake-release.py" 9.0.0 "$1" > "$log" 2>&1 & server=$!
export DISPLAY=:98 YARUMI_REPO_URL=http://127.0.0.1:8765
Xvfb :98 -screen 0 1440x900x24 & display=$!
trap 'import -window root update.png || true; pkill -f "^$dir/bin/yarumi-photo" || true; kill $server $display' EXIT
timeout 30 sh -c "until grep -q http '$log'; do sleep 1; done"
echo stale > "$dir/stale"

"$dir/bin/yarumi-photo" & app=$!
sleep 10
window="$(xdotool search --onlyvisible --name 'Yarumi Photo' | head -n1)"
xdotool windowfocus "$window" || true

# The command search runs the command, and Enter answers the questions that follow.
xdotool key ctrl+k
sleep 1
xdotool type --delay 40 "newer version"
sleep 1
xdotool key Return
sleep 5
grep -q releases/latest "$log" || { echo "it did not look for a version"; cat "$log"; exit 1; }
xdotool key Return
for _ in $(seq 60); do grep -q "SHA256SUMS" "$log" && grep -q "tar.gz" "$log" && break; sleep 1; done
sleep 10
xdotool key Return

for _ in $(seq 60); do
    if [ ! -e "$dir/stale" ] && ! kill -0 $app 2>/dev/null && pgrep -f "^$dir/bin/yarumi-photo" > /dev/null; then
        echo "Updated and opened again"
        exit 0
    fi
    sleep 1
done
cat "$log"
echo "the install was not replaced, or the program did not open again"
exit 1
